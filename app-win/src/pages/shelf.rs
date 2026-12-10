//! The Shelf page of the expanded island (behaviour of
//! `app/src/widgets/shelf.rs`).
//!
//! * [`ShelfStore`]: `dyn_widgets::shelf::Shelf` bound to its JSON file (load
//!   and prune on open, save after every change).
//! * [`ShelfPage`]: the Composition visuals: a header with the item count
//!   and a "Clear" pill (no title: the tab says "Shelf"; no header at all on
//!   the empty shelf), a dashed drop zone (the whole empty page, or over the
//!   row while a drag hovers), and a clipped, horizontally scrolling row of
//!   tiles (file icon, name, hover highlight, a × to remove). Tiles the row's
//!   edge cuts are faded, and a "+N" pill counts the ones past the trailing
//!   edge (a click scrolls on to them).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dyn_settings::Language;
use dyn_widgets::shelf::{default_path, display_name, Shelf};
use windows::core::Result;
use windows::UI::Composition::{
    CompositionColorBrush, CompositionRoundedRectangleGeometry, CompositionSpriteShape, ContainerVisual, ShapeVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::layout::shelf as lay;
use super::vis::{add, color, container, fade, frame, white, Rounded};
use super::{files, glyph, strings};
use crate::layout::Rect;
use crate::motion::{self, Spring};
use crate::render::{label, HAlign, ImageSurface, Renderer, TextStyle, TextSurface, Weight};
use dyn_style::look::Label;

// ------------------------------------------------------------------ store

/// Icon PNGs by (path, pixel size); `None` = the shell had no icon.
type IconCache = HashMap<(PathBuf, u32), Option<Rc<[u8]>>>;

/// The shelf and where it lives. Every change is saved at once (the file is
/// tiny and changes are user actions, so there is nothing to debounce).
pub struct ShelfStore {
    shelf: Shelf,
    path: Option<PathBuf>,
}

impl ShelfStore {
    /// The app's shelf: `%APPDATA%\22nd Dynamic\shelf.json`.
    pub fn open_default() -> ShelfStore {
        ShelfStore::open(default_path())
    }

    /// Load from `path` (`None`: an in-memory shelf) and drop vanished files.
    pub fn open(path: Option<PathBuf>) -> ShelfStore {
        let shelf = path.as_deref().map(Shelf::load).unwrap_or_default();
        let mut store = ShelfStore { shelf, path };
        store.reload();
        store
    }

    pub fn items(&self) -> &[PathBuf] {
        self.shelf.items()
    }

    pub fn len(&self) -> usize {
        self.shelf.len()
    }

    #[cfg(test)]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Drop entries whose files vanished (page shown, app start). Returns
    /// whether anything changed.
    pub fn reload(&mut self) -> bool {
        let changed = self.shelf.prune_missing(Path::exists);
        if changed {
            self.save();
        }
        changed
    }

    /// Dropped files go to the front; ones that vanished already are skipped.
    pub fn add_dropped(&mut self, paths: Vec<PathBuf>) -> bool {
        let changed = self.shelf.add_existing(paths, Path::exists);
        if changed {
            self.save();
        }
        changed
    }

    pub fn remove_at(&mut self, index: usize) -> Option<PathBuf> {
        let removed = self.shelf.remove_at(index);
        if removed.is_some() {
            self.save();
        }
        removed
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.shelf.is_empty();
        self.shelf.clear();
        if had {
            self.save();
        }
        had
    }

    fn save(&self) {
        if let Some(path) = &self.path {
            if let Err(e) = self.shelf.save(path) {
                eprintln!("22nd Dynamic: shelf: save failed: {e}");
            }
        }
    }
}

// ------------------------------------------------------------------ visuals

const fn alpha(l: Label) -> f32 {
    l.alpha() as f32
}

const NAME: TextStyle = TextStyle::text(11.0, Weight::Medium, alpha(Label::Primary)).align(HAlign::Center);
/// The header's item count ("8 items").
const COUNT: TextStyle = TextStyle::text(13.0, Weight::Semibold, alpha(Label::Secondary));
/// The "+3" pill's label; also what its width is measured with.
const MORE: TextStyle = TextStyle::text(12.0, Weight::Semibold, alpha(Label::Primary)).align(HAlign::Center);

/// The "+N" pill's width for a label `text_w` wide.
fn more_width(text_w: f32) -> f32 {
    (text_w + 16.0).max(lay::MORE_H + 8.0).ceil()
}

/// The Clear pill's glyph / label: Primary, Tertiary with nothing to clear.
fn clear_color(live: bool) -> crate::render::Rgba {
    label(if live { Label::Primary } else { Label::Tertiary })
}

struct Tile {
    root: ContainerVisual,
    bg: Rounded,
    icon: ImageSurface,
    /// Shown when the shell gave no icon.
    fallback: TextSurface,
    name: TextSurface,
    remove: ContainerVisual,
    remove_bg: Rounded,
    _x: TextSurface,
    path: PathBuf,
    /// Pixel size the icon was fetched for.
    icon_px: u32,
}

#[derive(Default)]
struct ViewState {
    lang: Language,
    n: usize,
    hot: bool,
    hover: Option<lay::Hit>,
    scroll: f32,
}

pub struct ShelfPage {
    r: Renderer,
    /// Tray glyph, count and Clear: hidden on the empty shelf.
    header: ContainerVisual,
    count: TextSurface,
    /// The Clear pill (background, glyph, label): its opacity is the hover
    /// reveal (`crate::reveal`).
    clear: ContainerVisual,
    /// Reveal as last painted: (pointer in the header band, High Contrast).
    reveal: Cell<(bool, bool)>,
    clear_bg: Rounded,
    clear_glyph: TextSurface,
    clear_label: TextSurface,
    zone: ShapeVisual,
    zone_geo: CompositionRoundedRectangleGeometry,
    zone_fill: CompositionColorBrush,
    zone_stroke: CompositionColorBrush,
    _zone_shape: CompositionSpriteShape,
    empty: ContainerVisual,
    _empty_glyph: TextSurface,
    empty_hint: TextSurface,
    /// The empty state's second line: what the shelf is for.
    empty_sub: TextSurface,
    row: ContainerVisual,
    strip: ContainerVisual,
    /// The "+N" pill over the row's trailing edge, and its width.
    more: ContainerVisual,
    more_bg: Rounded,
    more_label: TextSurface,
    more_w: Cell<f32>,
    tiles: RefCell<Vec<Tile>>,
    state: RefCell<ViewState>,
    /// Icons by (path, pixel size): a hover or a reorder never asks the shell again.
    icons: RefCell<IconCache>,
    icons_scale: Cell<f32>,
}

impl ShelfPage {
    /// Build the page inside `parent` (the island's shelf page container).
    pub fn new(r: &Renderer, parent: &ContainerVisual) -> Result<ShelfPage> {
        let c = r.compositor();
        let k = r.scale();
        let root = container(c, parent)?;
        let text = |parent: &ContainerVisual, style: TextStyle, frame: Rect| -> Result<TextSurface> {
            let t = TextSurface::new(r, style)?;
            add(parent, t.visual())?;
            t.set_frame(frame)?;
            Ok(t)
        };

        // Drop zone: dashed rounded outline, behind everything else.
        let zone = c.CreateShapeVisual()?;
        let geo = c.CreateRoundedRectangleGeometry()?;
        place_zone(&zone, &geo, lay::zone(0), k)?;
        geo.SetCornerRadius(Vector2 { X: lay::ZONE_RADIUS, Y: lay::ZONE_RADIUS })?;
        let zone_fill = c.CreateColorBrushWithColor(color(white(0.03)))?;
        let zone_stroke = c.CreateColorBrushWithColor(color(white(0.22)))?;
        let shape = c.CreateSpriteShapeWithGeometry(&geo)?;
        shape.SetFillBrush(&zone_fill)?;
        shape.SetStrokeBrush(&zone_stroke)?;
        shape.SetStrokeThickness(1.5)?;
        // Dashes are measured in stroke widths: 6 and 5 DIPs.
        shape.StrokeDashArray()?.Append(6.0 / 1.5)?;
        shape.StrokeDashArray()?.Append(5.0 / 1.5)?;
        zone.Shapes()?.Append(&shape)?;
        add(&root, &zone)?;

        // Header: tray glyph, item count, Clear pill.
        let header = container(c, &root)?;
        let tray = text(&header, TextStyle::icon(13.0, label(Label::Secondary)), lay::HEADER_GLYPH)?;
        tray.set_text(&crate::icons::glyph_str("tray.full.fill"))?;
        let count = text(&header, COUNT, lay::COUNT)?;
        let clear = container(c, &header)?;
        clear.SetOpacity(crate::reveal::clear_opacity(false, false, false))?;
        let clear_bg = Rounded::new(c, &clear, lay::CLEAR, lay::CLEAR.h / 2.0, white(0.12), k)?;
        let clear_glyph = text(
            &clear,
            TextStyle::icon(10.0, clear_color(true)),
            Rect::new(lay::CLEAR.x + 8.0, lay::CLEAR.y, 14.0, lay::CLEAR.h),
        )?;
        clear_glyph.set_text(glyph::CLOSE)?;
        let clear_label = text(
            &clear,
            TextStyle::text(12.0, Weight::Medium, alpha(Label::Primary)).align(HAlign::Left),
            Rect::new(lay::CLEAR.x + 26.0, lay::CLEAR.y, lay::CLEAR.w - 30.0, lay::CLEAR.h),
        )?;

        // Empty state, centred in the zone.
        let empty = container(c, &root)?;
        let empty_glyph = text(&empty, TextStyle::icon(26.0, label(Label::Tertiary)), lay::EMPTY_GLYPH)?;
        empty_glyph.set_text(glyph::DROP)?;
        let empty_hint = text(&empty, TextStyle::text(13.0, Weight::Medium, alpha(Label::Primary)).align(HAlign::Center), lay::EMPTY_HINT)?;
        let empty_sub = text(&empty, TextStyle::text(11.0, Weight::Medium, alpha(Label::Secondary)).align(HAlign::Center), lay::EMPTY_SUB)?;

        // Tile row: clipped to its frame; the strip inside scrolls.
        let row = container(c, &root)?;
        frame(&row, lay::ROW, k)?;
        row.SetClip(&c.CreateInsetClip()?)?;
        let strip = container(c, &row)?;
        strip.SetSize(Vector2 { X: lay::ROW.w, Y: lay::ROW.h })?;

        // "+N" over the trailing edge (above the row).
        let more = container(c, &root)?;
        more.SetIsVisible(false)?;
        let more_bg = Rounded::new(c, &more, lay::more(40.0), lay::MORE_H / 2.0, white(0.22), k)?;
        let more_label = text(&more, MORE, lay::more(40.0))?;

        Ok(ShelfPage {
            r: r.clone(),
            header,
            count,
            clear,
            reveal: Cell::new((false, false)),
            clear_bg,
            clear_glyph,
            clear_label,
            zone,
            zone_geo: geo,
            zone_fill,
            zone_stroke,
            _zone_shape: shape,
            empty,
            _empty_glyph: empty_glyph,
            empty_hint,
            empty_sub,
            row,
            strip,
            more,
            more_bg,
            more_label,
            more_w: Cell::new(40.0),
            tiles: RefCell::new(Vec::new()),
            state: RefCell::new(ViewState::default()),
            icons: RefCell::new(HashMap::new()),
            icons_scale: Cell::new(k),
        })
    }

    /// Items shown (as of the last [`sync`](Self::sync)).
    pub fn count(&self) -> usize {
        self.state.borrow().n
    }

    pub fn scroll(&self) -> f32 {
        self.state.borrow().scroll
    }

    /// The "+N" pill's width as last laid out (`lay::hit`).
    pub fn more_w(&self) -> f32 {
        self.more_w.get()
    }

    /// Show `items` (rebuilds the tiles that changed) in `lang`.
    pub fn sync(&self, items: &[PathBuf], lang: Language) -> Result<()> {
        let n = items.len();
        {
            let mut st = self.state.borrow_mut();
            st.lang = lang;
            st.n = n;
            st.scroll = st.scroll.clamp(0.0, lay::max_scroll(n));
            if st.hover.is_some_and(|h| hit_index(h).is_some_and(|i| i >= n)) {
                st.hover = None;
            }
        }
        self.sync_header(n, lang)?;

        let k = self.r.scale();
        if self.icons_scale.replace(k) != k {
            self.icons.borrow_mut().clear();
        }
        let icon_px = (lay::ICON.w * k).round().max(16.0) as u32;
        let mut tiles = self.tiles.borrow_mut();
        // Drop tiles past the end, add missing ones.
        while tiles.len() > n {
            if let Some(t) = tiles.pop() {
                self.strip.Children()?.Remove(&t.root)?;
            }
        }
        while tiles.len() < n {
            tiles.push(self.new_tile()?);
        }
        self.strip.SetSize(Vector2 { X: lay::strip_width(n), Y: lay::ROW.h })?;
        for (i, (tile, path)) in tiles.iter_mut().zip(items).enumerate() {
            frame(&tile.root, lay::tile_in_strip(i, n), k)?;
            if tile.path != *path || tile.icon_px != icon_px {
                tile.path = path.clone();
                tile.icon_px = icon_px;
                tile.name.set_text(&display_name(path))?;
                let png = self.icon_bytes(path, icon_px);
                let shown = tile.icon.set(png)?;
                tile.fallback.visual().SetIsVisible(!shown)?;
            }
        }
        drop(tiles);
        self.sync_zone()?;
        self.apply_scroll(false)?;
        self.paint_hover()
    }

    fn sync_header(&self, n: usize, lang: Language) -> Result<()> {
        // The empty shelf is all drop zone: no count, nothing to clear.
        self.header.SetIsVisible(n > 0)?;
        self.count.set_text(&strings::count_label(lang, n))?;
        self.clear_label.set_text(strings::clear(lang))?;
        // "Clear" is dimmed with nothing to clear.
        self.clear_glyph.set_color(clear_color(n > 0))?;
        self.clear_label.set_color(clear_color(n > 0))?;
        self.paint_reveal(n, false)?;
        self.empty_hint.set_text(strings::drop_hint(lang))?;
        self.empty_sub.set_text(strings::shelf_hint(lang))
    }

    fn new_tile(&self) -> Result<Tile> {
        let c = self.r.compositor();
        let k = self.r.scale();
        let root = container(c, &self.strip)?;
        root.SetSize(Vector2 { X: lay::TILE_W, Y: lay::TILE_H })?;
        let local = Rect::new(0.0, 0.0, lay::TILE_W, lay::TILE_H);
        let bg = Rounded::new(c, &root, local, lay::TILE_RADIUS, white(0.0), k)?;

        let fallback = TextSurface::new(&self.r, TextStyle::icon(30.0, label(Label::Secondary)))?;
        add(&root, fallback.visual())?;
        fallback.set_frame(lay::ICON)?;
        fallback.set_text(glyph::FILE)?;
        let icon = ImageSurface::new(&self.r)?;
        add(&root, icon.visual())?;
        icon.set_frame(lay::ICON, 0.0)?;
        let name = TextSurface::new(&self.r, NAME)?;
        add(&root, name.visual())?;
        name.set_frame(lay::NAME)?;

        // The × (only shown over the hovered tile).
        let remove = container(c, &root)?;
        remove.SetIsVisible(false)?;
        let remove_bg = Rounded::new(c, &remove, lay::REMOVE, lay::REMOVE.w / 2.0, white(0.22), k)?;
        let x = TextSurface::new(&self.r, TextStyle::icon(10.0, label(Label::Primary)))?;
        add(&remove, x.visual())?;
        x.set_frame(lay::REMOVE)?;
        x.set_text(glyph::CLOSE)?;

        Ok(Tile { root, bg, icon, fallback, name, remove, remove_bg, _x: x, path: PathBuf::new(), icon_px: 0 })
    }

    fn icon_bytes(&self, path: &Path, px: u32) -> Option<Rc<[u8]>> {
        let key = (path.to_path_buf(), px);
        if let Some(hit) = self.icons.borrow().get(&key) {
            return hit.clone();
        }
        let bytes = files::icon_png(path, px).map(Rc::<[u8]>::from);
        self.icons.borrow_mut().insert(key, bytes.clone());
        bytes
    }

    /// Dashed zone: visible when empty or while a drag hovers.
    fn sync_zone(&self) -> Result<()> {
        let st = self.state.borrow();
        let empty = st.n == 0;
        // Short on the empty page, over the tile row on a full one.
        place_zone(&self.zone, &self.zone_geo, lay::zone(st.n), self.r.scale())?;
        self.zone.SetIsVisible(empty || st.hot)?;
        self.empty.SetIsVisible(empty)?;
        self.zone_stroke.SetColor(color(white(if st.hot { 0.75 } else { 0.22 })))?;
        self.zone_fill.SetColor(color(white(if st.hot { 0.10 } else { 0.03 })))?;
        // A drag over a full shelf dims the tiles under the zone.
        let dim = if st.hot && !empty { 0.35 } else { 1.0 };
        fade(self.r.compositor(), &self.row, dim, 0.0)
    }

    /// A file drag is over the island (macOS `set_drop_highlight`).
    pub fn set_hot(&self, hot: bool) -> Result<()> {
        if std::mem::replace(&mut self.state.borrow_mut().hot, hot) == hot {
            return Ok(());
        }
        self.sync_zone()
    }

    /// The pointer is over `hit` (or nothing).
    pub fn set_hover(&self, hit: Option<lay::Hit>) -> Result<()> {
        if std::mem::replace(&mut self.state.borrow_mut().hover, hit) == hit {
            return Ok(());
        }
        self.paint_hover()
    }

    /// Hover reveal of the Clear pill: `revealed` = the pointer is in the
    /// header band; under High Contrast it never dims. Fades over
    /// `REVEAL.fade` when `animate`.
    pub fn set_reveal(&self, revealed: bool, high_contrast: bool, animate: bool) -> Result<()> {
        if self.reveal.replace((revealed, high_contrast)) == (revealed, high_contrast) {
            return Ok(());
        }
        let n = self.state.borrow().n;
        self.paint_reveal(n, animate)
    }

    fn paint_reveal(&self, n: usize, animate: bool) -> Result<()> {
        let (revealed, hc) = self.reveal.get();
        let to = crate::reveal::clear_opacity(n > 0, revealed, hc);
        let secs = if animate { dyn_style::timing::REVEAL.fade } else { 0.0 };
        fade(self.r.compositor(), &self.clear, to, secs)
    }

    /// Tile highlight, the × and the Clear pill from the hover state.
    fn paint_hover(&self) -> Result<()> {
        let st = self.state.borrow();
        let tiles = self.tiles.borrow();
        let over_tile = st.hover.and_then(hit_index);
        for (i, t) in tiles.iter().enumerate() {
            let on = over_tile == Some(i);
            t.bg.set_fill(white(if on { 0.12 } else { 0.0 }))?;
            t.remove.SetIsVisible(on)?;
            t.remove_bg.set_fill(white(if st.hover == Some(lay::Hit::Remove(i)) { 0.38 } else { 0.22 }))?;
        }
        if lay::hidden_after(st.n, st.scroll) > 0 {
            self.more_bg.set_fill(white(if st.hover == Some(lay::Hit::More) { 0.34 } else { 0.22 }))?;
        }
        let clear_on = st.hover == Some(lay::Hit::Clear) && st.n > 0;
        let live = if st.n > 0 { 1.0 } else { 0.4 };
        self.clear_bg.set_fill(white((if clear_on { 0.20 } else { 0.12 }) * live))
    }

    /// Scroll the row by `delta` DIPs (wheel); returns whether it moved.
    pub fn scroll_by(&self, delta: f32) -> Result<bool> {
        let moved = {
            let mut st = self.state.borrow_mut();
            let next = lay::scrolled(st.scroll, delta, st.n);
            let moved = next != st.scroll;
            st.scroll = next;
            moved
        };
        if moved {
            self.apply_scroll(true)?;
        }
        Ok(moved)
    }

    /// Scroll so tile `i` is in view (a file was added or removed).
    pub fn reveal(&self, i: usize) -> Result<()> {
        {
            let mut st = self.state.borrow_mut();
            st.scroll = lay::scroll_to_show(i, st.n, st.scroll);
        }
        self.apply_scroll(true)
    }

    fn apply_scroll(&self, animate: bool) -> Result<()> {
        self.paint_edges(animate)?;
        let k = self.r.scale();
        let x = -crate::layout::snap(self.state.borrow().scroll, k);
        if animate {
            let a = motion::natural_motion(self.r.compositor(), Spring { duration: 0.3, bounce: 0.0 })?;
            motion::spring_to(&self.strip, "Offset.X", x, &a)
        } else {
            motion::rest(&self.strip, "Offset.X", x)?;
            self.strip.SetOffset(Vector3 { X: x, Y: 0.0, Z: 0.0 })
        }
    }

    /// Fade the tiles the row's edges cut, and count the ones past the
    /// trailing edge on the "+N" pill (instant when not `animate`).
    fn paint_edges(&self, animate: bool) -> Result<()> {
        let (n, scroll, hover) = {
            let st = self.state.borrow();
            (st.n, st.scroll, st.hover)
        };
        let secs = if animate { dyn_style::timing::REVEAL.fade } else { 0.0 };
        let c = self.r.compositor();
        for (i, t) in self.tiles.borrow().iter().enumerate() {
            let to = if lay::is_cut(i, n, scroll) { lay::CUT_OPACITY } else { 1.0 };
            fade(c, &t.root, to, secs)?;
        }
        let hidden = lay::hidden_after(n, scroll);
        self.more.SetIsVisible(hidden > 0)?;
        if hidden > 0 {
            let text = format!("+{hidden}");
            let w = more_width(self.r.measure(&text, &MORE)?);
            self.more_w.set(w);
            let r = lay::more(w);
            self.more_label.set_text(&text)?;
            self.more_label.set_frame(r)?;
            self.more_bg.set_frame(r, lay::MORE_H / 2.0, self.r.scale())?;
            self.more_bg.set_fill(white(if hover == Some(lay::Hit::More) { 0.34 } else { 0.22 }))?;
        }
        Ok(())
    }

    /// Scroll on by a rowful (the "+N" pill).
    pub fn scroll_page(&self) -> Result<bool> {
        self.scroll_by(lay::ROW.w - 2.0 * lay::TILE_W)
    }

    /// Page left the screen: nothing hovered, no drag highlight.
    pub fn leave(&self) -> Result<()> {
        self.set_hover(None)?;
        self.set_hot(false)
    }
}

/// The drop zone's visual and its dashed outline (inset 1 for the stroke) at `r`.
fn place_zone(zone: &ShapeVisual, geo: &CompositionRoundedRectangleGeometry, r: Rect, k: f32) -> Result<()> {
    frame(zone, r, k)?;
    geo.SetOffset(Vector2 { X: 1.0, Y: 1.0 })?;
    geo.SetSize(Vector2 { X: r.w - 2.0, Y: r.h - 2.0 })
}

fn hit_index(h: lay::Hit) -> Option<usize> {
    match h {
        lay::Hit::Tile(i) | lay::Hit::Remove(i) => Some(i),
        lay::Hit::Clear | lay::Hit::More => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_dims_to_tertiary_when_empty() {
        assert_eq!(clear_color(true), label(Label::Primary));
        assert_eq!(clear_color(false), label(Label::Tertiary));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("22nd-pages-shelf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn dropped_files_are_stored_newest_first_and_persist() {
        let d = tmp("drop");
        let store_path = d.join("shelf.json");
        let (a, b, c) = (touch(&d, "a.txt"), touch(&d, "b.txt"), touch(&d, "c.txt"));
        let mut s = ShelfStore::open(Some(store_path.clone()));
        assert_eq!(s.len(), 0);
        assert!(s.add_dropped(vec![a.clone(), b.clone()]));
        assert!(s.add_dropped(vec![c.clone()]));
        assert_eq!(s.items(), [c.clone(), a.clone(), b.clone()]);
        // A duplicate drop of the front item changes nothing.
        assert!(!s.add_dropped(vec![c.clone()]));
        // Reopen: same list from disk.
        let s2 = ShelfStore::open(Some(store_path.clone()));
        assert_eq!(s2.items(), [c, a, b]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn files_that_do_not_exist_are_not_added() {
        let d = tmp("missing");
        let mut s = ShelfStore::open(Some(d.join("shelf.json")));
        assert!(!s.add_dropped(vec![d.join("nope.txt")]));
        assert_eq!(s.len(), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn vanished_files_are_pruned_on_open_and_reload() {
        let d = tmp("prune");
        let store_path = d.join("shelf.json");
        let (a, b) = (touch(&d, "a.txt"), touch(&d, "b.txt"));
        let mut s = ShelfStore::open(Some(store_path.clone()));
        s.add_dropped(vec![a.clone(), b.clone()]);
        std::fs::remove_file(&a).unwrap();
        assert!(s.reload());
        assert_eq!(s.items(), std::slice::from_ref(&b));
        assert!(!s.reload());
        // The pruned list was saved.
        std::fs::remove_file(&b).unwrap();
        assert_eq!(ShelfStore::open(Some(store_path)).len(), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn remove_and_clear_save() {
        let d = tmp("remove");
        let store_path = d.join("shelf.json");
        let (a, b) = (touch(&d, "a.txt"), touch(&d, "b.txt"));
        let mut s = ShelfStore::open(Some(store_path.clone()));
        s.add_dropped(vec![a.clone(), b.clone()]);
        assert_eq!(s.remove_at(0), Some(a));
        assert_eq!(s.remove_at(5), None);
        assert_eq!(ShelfStore::open(Some(store_path.clone())).items(), [b]);
        assert!(s.clear());
        assert!(!s.clear());
        assert_eq!(ShelfStore::open(Some(store_path)).len(), 0);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_in_memory_store_works_without_a_file() {
        let d = tmp("memory");
        let a = touch(&d, "a.txt");
        let mut s = ShelfStore::open(None);
        assert!(s.add_dropped(vec![a.clone()]));
        assert_eq!(s.path(), None);
        assert!(s.remove_at(0).is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn hit_index_names_the_tile() {
        assert_eq!(hit_index(lay::Hit::Tile(3)), Some(3));
        assert_eq!(hit_index(lay::Hit::Remove(2)), Some(2));
        assert_eq!(hit_index(lay::Hit::Clear), None);
        assert_eq!(hit_index(lay::Hit::More), None);
    }

    #[test]
    fn the_more_pill_fits_its_label() {
        assert_eq!(more_width(10.0), lay::MORE_H + 8.0, "a short label still makes a pill");
        assert_eq!(more_width(30.0), 46.0);
    }
}
