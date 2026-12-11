//! File Drop Shelf: a small persisted list of files that can be dropped onto
//! the island, dragged back out to Finder / apps, opened, revealed or sent
//! via AirDrop.
//!
//! Pieces:
//! - [`Shelf`]: the pure model (dedup, cap, persistence, pruning). Unit tested.
//! - [`ShelfView`]: the expanded-island view (420 × 178).
//! - [`DropCatcherView`]: a transparent overlay the island places over itself.
//!   It never takes clicks (`hitTest:` → nil) but receives file drags, reports
//!   hover (so the island can expand to the shelf) and the dropped paths.

use std::cell::{Cell, OnceCell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::strings;
use crate::settings::language;

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly, Message, AllocAnyThread};
use objc2_app_kit::{
    NSButton, NSDragOperation, NSDraggingContext, NSDraggingInfo, NSDraggingItem,
    NSDraggingSession, NSDraggingSource, NSEvent, NSFontWeightMedium, NSFontWeightSemibold,
    NSImageScaling, NSImageView, NSLineBreakMode, NSMenu, NSMenuItem, NSPasteboardItem,
    NSPasteboardTypeFileURL, NSScrollElasticity, NSScrollView, NSSharingService,
    NSSharingServiceNameSendViaAirDrop, NSSharingServicePicker, NSTextAlignment, NSTextField, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    NSURL,
};
use objc2_quartz_core::CAShapeLayer;

use dyn_style::look::Label;

use super::{label, label_white, layer, layer_view, medium_font, rect, round, styled, symbol, top_rect, white};

// ================================================================ model

/// The shelf contents: newest first, unique, at most [`Shelf::MAX`] entries,
/// persisted as plain paths (no bookmarks) in a JSON array.
#[derive(Debug, Clone)]
pub struct Shelf {
    items: Vec<PathBuf>,
    store: PathBuf,
}

/// The shelf shared between the island and its views (main thread only).
pub type SharedShelf = Rc<RefCell<Shelf>>;

impl Shelf {
    pub const MAX: usize = 24;

    /// `~/Library/Application Support/22nd Dynamic/shelf.json` (via `dyn_core::paths`).
    pub fn default_store() -> PathBuf {
        dyn_core::paths::data_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp").join(dyn_core::paths::APP_DIR))
            .join("shelf.json")
    }

    /// Load from `store`; a missing or corrupt file gives an empty shelf.
    /// Entries whose files no longer exist are dropped.
    pub fn load(store: PathBuf) -> Shelf {
        let saved: Vec<String> = std::fs::read(&store)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut shelf = Shelf { items: Vec::new(), store };
        // `add` keeps the given order at the front, dedups and caps.
        shelf.add(saved.into_iter().map(PathBuf::from));
        shelf
    }

    pub fn store(&self) -> &Path {
        &self.store
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Add paths to the front (in the given order). Paths already on the shelf
    /// move to the front; paths that don't exist are ignored; the oldest
    /// entries fall off past [`Shelf::MAX`]. Returns whether anything changed.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> bool {
        let before = self.items.clone();
        let mut front: Vec<PathBuf> = Vec::new();
        for p in paths {
            if p.as_os_str().is_empty() || p.to_str().is_none() || !p.exists() {
                continue;
            }
            if !front.iter().any(|f| f == &p) {
                front.push(p);
            }
        }
        self.items.retain(|i| !front.contains(i) && i.exists());
        front.append(&mut self.items);
        front.truncate(Self::MAX);
        self.items = front;
        self.items != before
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        let n = self.items.len();
        self.items.retain(|i| i != path);
        self.items.len() != n
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Drop entries whose files vanished. Returns whether anything changed.
    pub fn prune(&mut self) -> bool {
        let n = self.items.len();
        self.items.retain(|i| i.exists());
        self.items.len() != n
    }

    /// Write atomically (temp file + rename), creating the directory.
    pub fn save(&self) -> io::Result<()> {
        if let Some(dir) = self.store.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let list: Vec<&str> = self.items.iter().filter_map(|p| p.to_str()).collect();
        let json = serde_json::to_vec_pretty(&list).map_err(io::Error::other)?;
        let tmp = self.store.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &self.store)
    }
}

thread_local! {
    static SHARED: RefCell<Option<SharedShelf>> = const { RefCell::new(None) };
    /// The share picker behind the last tile menu's "Share…" item (kept alive while the
    /// menu and the service it opens run).
    static PICKER: RefCell<Option<Retained<NSSharingServicePicker>>> = const { RefCell::new(None) };
}

/// The app-wide shelf, loaded from [`Shelf::default_store`] on first use.
pub fn shared() -> SharedShelf {
    SHARED.with(|s| {
        s.borrow_mut()
            .get_or_insert_with(|| Rc::new(RefCell::new(Shelf::load(Shelf::default_store()))))
            .clone()
    })
}

// ================================================================ layout

// Laid out top-down (`top_rect`): the island shows the top
// `layout::page_height` of the page — the full tile row, or a shorter empty
// drop zone.
const W: CGFloat = 420.0;
const HEADER_TOP: CGFloat = 16.0;
const HEADER_H: CGFloat = 26.0;
/// The drop zone / tile row: below the header, `ZONE_BOTTOM` above the page's
/// bottom edge.
const ZONE_TOP: CGFloat = HEADER_TOP + HEADER_H + 10.0;
const ZONE_BOTTOM: CGFloat = 14.0;
/// The empty-state glyph + hint block is laid out centred in a box this high,
/// which is centred on the zone.
const EMPTY_BOX: CGFloat = 112.0;
/// The empty state's rows in its box (bottom-up, from..to): the glyph, the
/// hint, its second line — centred on the box (20..92 about 56).
const EMPTY_GLYPH: (CGFloat, CGFloat) = (58.0, 92.0);
const EMPTY_HINT: (CGFloat, CGFloat) = (36.0, 54.0);
const EMPTY_SUB: (CGFloat, CGFloat) = (20.0, 34.0);
const ROW: NSRect = NSRect { origin: NSPoint { x: 12.0, y: 14.0 }, size: NSSize { width: 396.0, height: 112.0 } };
const TILE: NSSize = NSSize { width: 80.0, height: 104.0 };
const TILE_GAP: CGFloat = 4.0;
const TILE_INSET: CGFloat = 6.0;
const ICON: CGFloat = 48.0;

/// The drop zone's corner: concentric with the island's (radius 42, inset 18).
const ZONE_RADIUS: CGFloat = 24.0;

/// The drop zone (page coordinates): the tile row's rect with items; the
/// empty shelf has no header, so its zone takes the whole (shorter,
/// `page_heights::SHELF_EMPTY`) page, `ZONE_BOTTOM` clear of every edge.
fn zone_rect(empty: bool) -> NSRect {
    use dyn_style::layout::page_heights;
    if empty {
        let page_h = CGFloat::from(page_heights::SHELF_EMPTY);
        return top_rect(18.0, ZONE_BOTTOM, W - 36.0, page_h - 2.0 * ZONE_BOTTOM);
    }
    let page_h = CGFloat::from(page_heights::SHELF);
    top_rect(18.0, ZONE_TOP, W - 36.0, page_h - ZONE_TOP - ZONE_BOTTOM)
}

/// The empty-state box, centred on `zone`.
fn empty_rect(zone: NSRect) -> NSRect {
    rect(zone.origin.x, zone.origin.y + (zone.size.height - EMPTY_BOX) / 2.0, zone.size.width, EMPTY_BOX)
}

// ================================================================ shelf view

pub struct ShelfIvars {
    model: OnceCell<SharedShelf>,
    scroll: OnceCell<Retained<HScrollView>>,
    strip: OnceCell<Retained<NSView>>,
    empty: OnceCell<Retained<NSView>>,
    zone: OnceCell<Retained<CAShapeLayer>>,
    zone_view: OnceCell<Retained<NSView>>,
    /// Emptiness the zone was last laid out for (`None` before the first).
    laid_out_empty: Cell<Option<bool>>,
    /// Called (deferred) when the shelf turns empty or gets its first item:
    /// the island's height follows (`layout::page_height`).
    on_empty_change: RefCell<Option<Box<dyn Fn()>>>,
    count: OnceCell<Retained<NSTextField>>,
    /// The header's tray glyph (the header hides on the empty shelf).
    glyph: OnceCell<Retained<NSImageView>>,
    /// The empty hint's second line, re-set by [`ShelfView::localize`].
    sub: OnceCell<Retained<NSTextField>>,
    /// Header title ("Shelf") and the empty hint, re-set by [`ShelfView::localize`].
    title: OnceCell<Retained<NSTextField>>,
    hint: OnceCell<Retained<NSTextField>>,
    airdrop: OnceCell<Retained<NSButton>>,
    clear: OnceCell<Retained<NSButton>>,
    highlighted: Cell<bool>,
}

define_class!(
    /// The shelf as shown in the expanded island (420 wide; the top
    /// `layout::page_height` of the 178 pt page coordinates).
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ShelfIvars]
    pub struct ShelfView;

    unsafe impl NSObjectProtocol for ShelfView {}

    impl ShelfView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            if self.window().is_some() {
                self.reload();
            }
        }

        #[unsafe(method(viewDidUnhide))]
        fn view_did_unhide(&self) {
            self.reload();
        }

        #[unsafe(method(airDrop:))]
        fn air_drop(&self, _s: Option<&AnyObject>) {
            let urls: Vec<Retained<AnyObject>> = self
                .model()
                .borrow()
                .items()
                .iter()
                .filter_map(NSURL::from_file_path)
                .map(|u| Retained::into_super(Retained::into_super(u)))
                .collect();
            if urls.is_empty() {
                return;
            }
            if let Some(service) = NSSharingService::sharingServiceNamed(unsafe { NSSharingServiceNameSendViaAirDrop }) {
                unsafe { service.performWithItems(&NSArray::from_retained_slice(&urls)) };
            }
        }

        #[unsafe(method(clearAll:))]
        fn clear_all(&self, _s: Option<&AnyObject>) {
            self.model().borrow_mut().clear();
            self.commit();
        }
    }
);

impl ShelfView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, model: SharedShelf) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ShelfIvars {
            model: OnceCell::new(),
            scroll: OnceCell::new(),
            strip: OnceCell::new(),
            empty: OnceCell::new(),
            zone: OnceCell::new(),
            zone_view: OnceCell::new(),
            laid_out_empty: Cell::new(None),
            on_empty_change: RefCell::new(None),
            count: OnceCell::new(),
            glyph: OnceCell::new(),
            title: OnceCell::new(),
            hint: OnceCell::new(),
            sub: OnceCell::new(),
            airdrop: OnceCell::new(),
            clear: OnceCell::new(),
            highlighted: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setWantsLayer(true);
        let _ = this.ivars().model.set(model);
        this.build(mtm);
        this.reload();
        this
    }

    fn model(&self) -> &SharedShelf {
        self.ivars().model.get().expect("model set in new")
    }

    fn build(&self, mtm: MainThreadMarker) {
        let iv = self.ivars();

        // Header: tray glyph + count .................. [AirDrop] [Clear]
        // No "Shelf" title: the tab already says it (as Windows).
        let glyph = NSImageView::imageViewWithImage(&symbol("tray.full.fill", 13.0).expect("SF Symbol"), mtm);
        glyph.setContentTintColor(Some(&label_white(Label::Secondary)));
        glyph.setFrame(top_rect(22.0, HEADER_TOP + 4.0, 20.0, 18.0));
        self.addSubview(&glyph);

        // Kept (hidden) for `localize`; the tab names the page.
        let title = label(mtm, 14.0, unsafe { NSFontWeightSemibold }, Label::Primary.alpha());
        title.setStringValue(&NSString::from_str(strings::shelf_title(language())));
        title.setHidden(true);
        self.addSubview(&title);

        let count = label(mtm, 13.0, unsafe { NSFontWeightMedium }, Label::Secondary.alpha());
        count.setFrame(top_rect(46.0, HEADER_TOP + 4.0, 160.0, 18.0));
        self.addSubview(&count);

        let clear = pill_button(mtm, strings::clear(language()), "xmark", self, sel!(clearAll:));
        clear.setFrame(top_rect(W - 18.0 - 74.0, HEADER_TOP, 74.0, HEADER_H));
        self.addSubview(&clear);

        let airdrop_icon = if symbol("airdrop", 12.0).is_some() { "airdrop" } else { "square.and.arrow.up" };
        let airdrop = pill_button(mtm, strings::airdrop(language()), airdrop_icon, self, sel!(airDrop:));
        airdrop.setFrame(top_rect(W - 18.0 - 74.0 - 8.0 - 96.0, HEADER_TOP, 96.0, HEADER_H));
        self.addSubview(&airdrop);

        // Drop zone: dashed continuous-corner outline; visible when empty or
        // while a drag hovers. Sized for the item count in `layout_zone`.
        let zone_view = layer_view(mtm, zone_rect(false));
        let zone = CAShapeLayer::new();
        let zb = zone_view.bounds();
        zone.setFillColor(Some(&white(0.03).CGColor()));
        zone.setStrokeColor(Some(&white(0.22).CGColor()));
        zone.setLineWidth(1.5);
        {
            zone.setLineDashPattern(Some(&NSArray::from_retained_slice(&[NSNumber::new_f64(6.0), NSNumber::new_f64(5.0)])));
        }
        layer(&zone_view).addSublayer(&zone);
        self.addSubview(&zone_view);

        // Empty state, centred in the drop zone.
        let empty = layer_view(mtm, empty_rect(zone_view.frame()));
        // Glyph, "Drop files here" and what the shelf is for (muted), as a
        // system empty state: EMPTY_GLYPH / EMPTY_HINT / EMPTY_SUB.
        let tray = NSImageView::imageViewWithImage(&symbol("tray.and.arrow.down", 26.0).expect("SF Symbol"), mtm);
        tray.setContentTintColor(Some(&label_white(Label::Tertiary)));
        tray.setFrame(rect(0.0, EMPTY_GLYPH.0, zb.size.width, EMPTY_GLYPH.1 - EMPTY_GLYPH.0));
        empty.addSubview(&tray);
        let hint = label(mtm, 13.0, unsafe { NSFontWeightMedium }, Label::Primary.alpha());
        hint.setStringValue(&NSString::from_str(strings::drop_hint(language())));
        hint.setAlignment(NSTextAlignment::Center);
        hint.setFrame(rect(0.0, EMPTY_HINT.0, zb.size.width, EMPTY_HINT.1 - EMPTY_HINT.0));
        empty.addSubview(&hint);
        let sub = label(mtm, 11.0, unsafe { NSFontWeightMedium }, Label::Secondary.alpha());
        sub.setStringValue(&NSString::from_str(strings::shelf_hint(language())));
        sub.setAlignment(NSTextAlignment::Center);
        sub.setFrame(rect(0.0, EMPTY_SUB.0, zb.size.width, EMPTY_SUB.1 - EMPTY_SUB.0));
        empty.addSubview(&sub);
        self.addSubview(&empty);

        // Horizontal tile row.
        let scroll = HScrollView::new(mtm, ROW);
        scroll.setDrawsBackground(false);
        scroll.setHasHorizontalScroller(false);
        scroll.setHasVerticalScroller(false);
        scroll.setHorizontalScrollElasticity(NSScrollElasticity::Allowed);
        scroll.setVerticalScrollElasticity(NSScrollElasticity::None);
        let strip = layer_view(mtm, NSRect::new(NSPoint::ZERO, ROW.size));
        scroll.setDocumentView(Some(&strip));
        self.addSubview(&scroll);

        let _ = iv.scroll.set(scroll);
        let _ = iv.strip.set(strip);
        let _ = iv.empty.set(empty);
        let _ = iv.zone.set(zone);
        let _ = iv.zone_view.set(zone_view.clone());
        let _ = iv.count.set(count);
        let _ = iv.glyph.set(glyph);
        let _ = iv.title.set(title);
        let _ = iv.hint.set(hint);
        let _ = iv.sub.set(sub);
        let _ = iv.airdrop.set(airdrop);
        let _ = iv.clear.set(clear);
    }

    /// Items on the shelf (what `layout::page_height` sizes the page for).
    pub fn count(&self) -> usize {
        self.model().borrow().len()
    }

    /// `f` runs (on a later main-queue turn, never inside a layout pass) when
    /// the shelf turns empty or gets its first item.
    pub fn set_on_empty_change(&self, f: impl Fn() + 'static) {
        *self.ivars().on_empty_change.borrow_mut() = Some(Box::new(f));
    }

    /// Size the drop zone (and the empty state in it) for `empty`; tell the
    /// island when that changed so its height follows.
    fn layout_zone(&self, empty: bool) {
        let iv = self.ivars();
        let was = iv.laid_out_empty.replace(Some(empty));
        if was == Some(empty) {
            return;
        }
        let zr = zone_rect(empty);
        if let Some(v) = iv.zone_view.get() {
            v.setFrame(zr);
        }
        if let Some(e) = iv.empty.get() {
            e.setFrame(empty_rect(zr));
        }
        if let Some(zone) = iv.zone.get() {
            let path = unsafe {
                objc2_core_graphics::CGPath::with_rounded_rect(
                    CGRect::new(CGPoint::new(1.0, 1.0), CGSize::new(zr.size.width - 2.0, zr.size.height - 2.0)),
                    ZONE_RADIUS - 1.0,
                    ZONE_RADIUS - 1.0,
                    std::ptr::null(),
                )
            };
            crate::motion::no_actions(|| {
                zone.setFrame(CGRect::new(CGPoint::ZERO, zr.size));
                zone.setPath(Some(&path));
            });
        }
        if was.is_some() && iv.on_empty_change.borrow().is_some() {
            let this = Weak::from_retained(&self.retain());
            crate::island::dispatch_after(0.0, move || {
                if let Some(this) = this.load() {
                    if let Some(f) = this.ivars().on_empty_change.borrow().as_ref() {
                        f();
                    }
                }
            });
        }
    }

    /// Re-read the model (dropping vanished files) and rebuild the tiles.
    pub fn reload(&self) {
        if self.model().borrow_mut().prune() {
            let _ = self.model().borrow().save();
        }
        self.render();
    }

    /// Add dropped files, persist, and show them (newest first).
    pub fn add_paths(&self, paths: Vec<PathBuf>) {
        let changed = self.model().borrow_mut().add(paths);
        if changed {
            self.commit();
        }
        if let Some(scroll) = self.ivars().scroll.get() {
            scroll.contentView().scrollToPoint(NSPoint::ZERO);
            scroll.reflectScrolledClipView(&scroll.contentView());
            scroll.fade_edges();
        }
    }

    pub fn remove_path(&self, path: &Path) {
        if self.model().borrow_mut().remove(path) {
            self.commit();
        }
    }

    /// Highlight the drop zone while files are dragged over the island.
    pub fn set_drop_highlight(&self, on: bool) {
        self.ivars().highlighted.set(on);
        self.render_zone();
    }

    fn commit(&self) {
        if let Err(e) = self.model().borrow().save() {
            eprintln!("shelf: save failed: {e}");
        }
        self.render();
    }

    fn render(&self) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let iv = self.ivars();
        let items: Vec<PathBuf> = self.model().borrow().items().to_vec();
        let n = items.len();

        if let Some(count) = iv.count.get() {
            let text = strings::count_label(language(), n);
            count.setStringValue(&NSString::from_str(&text));
        }
        // The empty shelf has no header at all (the tab names the page; the
        // drop zone fills it).
        for b in [iv.airdrop.get(), iv.clear.get()].into_iter().flatten() {
            b.setEnabled(n > 0);
            b.setHidden(n == 0);
        }
        if let Some(g) = iv.glyph.get() {
            g.setHidden(n == 0);
        }
        if let Some(c) = iv.count.get() {
            c.setHidden(n == 0);
        }

        if let (Some(scroll), Some(strip)) = (iv.scroll.get(), iv.strip.get()) {
            for sub in strip.subviews().iter() {
                sub.removeFromSuperview();
            }
            let width = (TILE_INSET * 2.0 + n as CGFloat * (TILE.width + TILE_GAP) - TILE_GAP).max(ROW.size.width);
            strip.setFrameSize(NSSize::new(width, ROW.size.height));
            // Centre a short row; scroll a long one.
            let used = n as CGFloat * (TILE.width + TILE_GAP) - TILE_GAP;
            let x0 = if used < ROW.size.width - 2.0 * TILE_INSET { (ROW.size.width - used) / 2.0 } else { TILE_INSET };
            let weak = Weak::from_retained(&self.retain());
            for (i, path) in items.into_iter().enumerate() {
                let tile = TileView::new(mtm, path, weak.clone());
                tile.setFrameOrigin(NSPoint::new(x0 + i as CGFloat * (TILE.width + TILE_GAP), (ROW.size.height - TILE.height) / 2.0));
                strip.addSubview(&tile);
            }
            scroll.setHidden(n == 0);
            scroll.fade_edges();
        }
        self.layout_zone(n == 0);
        self.render_zone();
    }

    fn render_zone(&self) {
        let iv = self.ivars();
        let empty = self.model().borrow().is_empty();
        let hot = iv.highlighted.get();
        if let Some(e) = iv.empty.get() {
            e.setHidden(!empty);
        }
        if let Some(zone) = iv.zone.get() {
            zone.setHidden(!(empty || hot));
            zone.setStrokeColor(Some(&white(if hot { 0.75 } else { 0.22 }).CGColor()));
            zone.setFillColor(Some(&white(if hot { 0.10 } else { 0.03 }).CGColor()));
        }
        // While dragging over a full shelf, dim the tiles under the zone.
        if let Some(scroll) = iv.scroll.get() {
            scroll.setAlphaValue(if hot && !empty { 0.35 } else { 1.0 });
        }
    }
}

impl ShelfView {
    /// The header pills' area (AirDrop … Clear) in this view's coordinates,
    /// for the island's hover-reveal band.
    pub fn header_rect(&self) -> Option<NSRect> {
        let iv = self.ivars();
        // No header on the empty shelf: no reveal band over its drop zone.
        if self.model().borrow().is_empty() {
            return None;
        }
        let (a, c) = (iv.airdrop.get()?.frame(), iv.clear.get()?.frame());
        let x0 = a.origin.x.min(c.origin.x);
        let y0 = a.origin.y.min(c.origin.y);
        let x1 = (a.origin.x + a.size.width).max(c.origin.x + c.size.width);
        let y1 = (a.origin.y + a.size.height).max(c.origin.y + c.size.height);
        Some(NSRect::new(NSPoint::new(x0, y0), NSSize::new(x1 - x0, y1 - y0)))
    }

    /// VoiceOver: name the header pills by purpose (their glyphs would read
    /// "Share" / "Close") and hide the decorative glyphs.
    pub fn label_controls(&self) {
        use crate::accessibility::{hide_images, label as ax, set_label};
        let iv = self.ivars();
        if let (Some(a), Some(c)) = (iv.airdrop.get(), iv.clear.get()) {
            set_label(a, ax::t(ax::AIRDROP));
            set_label(c, ax::t(ax::SHELF_CLEAR));
        }
        hide_images(self);
    }

    /// Re-set the page's text in the current language (Studio changed it).
    pub fn localize(&self) {
        let iv = self.ivars();
        let lang = language();
        if let Some(t) = iv.title.get() {
            t.setStringValue(&NSString::from_str(strings::shelf_title(lang)));
        }
        if let Some(h) = iv.hint.get() {
            h.setStringValue(&NSString::from_str(strings::drop_hint(lang)));
        }
        if let Some(s) = iv.sub.get() {
            s.setStringValue(&NSString::from_str(strings::shelf_hint(lang)));
        }
        self.label_controls();
        for (b, text) in [(iv.airdrop.get(), strings::airdrop(lang)), (iv.clear.get(), strings::clear(lang))] {
            if let Some(b) = b {
                let fg = b.contentTintColor().unwrap_or_else(|| label_white(Label::Primary));
                b.setAttributedTitle(&styled(&format!(" {text}"), &medium_font(12.0), &fg));
            }
        }
        self.render();
    }

    /// Tint the header pills' glyph and title white at `alpha` (hover reveal /
    /// contrast); a change cross-fades over `fade` (the empty shelf hides
    /// them). `force` restyles an unchanged tint too
    /// (the contrast walk moves the tint, not the attributed title).
    pub fn style_header(&self, alpha: f64, fade: f64, force: bool) {
        let iv = self.ivars();
        for b in [iv.airdrop.get(), iv.clear.get()].into_iter().flatten() {
            let was = b.contentTintColor().map(|c| c.alphaComponent());
            if !force && was.is_some_and(|a| (a - alpha).abs() < 1e-3) {
                continue;
            }
            if fade > 0.0 {
                crate::island::cross_fade(b, fade);
            }
            let fg = white(alpha);
            b.setAttributedTitle(&styled(&b.title().to_string(), &medium_font(12.0), &fg));
            b.setContentTintColor(Some(&fg));
        }
    }
}

fn pill_button(mtm: MainThreadMarker, title: &str, icon: &str, target: &NSView, action: objc2::runtime::Sel) -> Retained<NSButton> {
    let img = symbol(icon, 11.0).expect("SF Symbol");
    let b = unsafe { NSButton::buttonWithTitle_image_target_action(&NSString::from_str(title), &img, Some(target), Some(action), mtm) };
    b.setBordered(false);
    b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
    b.setImageHugsTitle(true);
    b.setAttributedTitle(&styled(&format!(" {title}"), &medium_font(12.0), &label_white(Label::Primary)));
    b.setContentTintColor(Some(&label_white(Label::Primary)));
    round(&b, HEADER_H / 2.0, Some(&white(0.12)));
    b
}

// ================================================================ horizontal scroll view

define_class!(
    /// NSScrollView that also maps a plain mouse wheel (vertical) to
    /// horizontal scrolling; trackpad gestures pass through untouched.
    #[unsafe(super = NSScrollView)]
    #[thread_kind = MainThreadOnly]
    struct HScrollView;

    unsafe impl NSObjectProtocol for HScrollView {}

    impl HScrollView {
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let (dx, dy) = (e.scrollingDeltaX(), e.scrollingDeltaY());
            if e.hasPreciseScrollingDeltas() || dx.abs() >= dy.abs() {
                let _: () = unsafe { msg_send![super(self), scrollWheel: e] };
                self.fade_edges();
                return;
            }
            let clip = self.contentView();
            let Some(doc) = self.documentView() else { return };
            let max_x = (doc.frame().size.width - clip.bounds().size.width).max(0.0);
            let x = (clip.bounds().origin.x - dy * 12.0).clamp(0.0, max_x);
            clip.scrollToPoint(NSPoint::new(x, 0.0));
            self.reflectScrolledClipView(&clip);
            self.fade_edges();
        }
    }
);

/// Width of the fade at a scrolled-off edge of the shelf row.
const EDGE_FADE: CGFloat = 18.0;

impl HScrollView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] }
    }

    /// Tiles past an edge fade out there instead of being cut hard by the
    /// island's edge (Rex): the cue that the row scrolls. No mask when all
    /// tiles fit. Per scroll / content change only.
    fn fade_edges(&self) {
        use objc2_quartz_core::CAGradientLayer;
        self.setWantsLayer(true);
        let Some(l) = self.layer() else { return };
        let clip = self.contentView();
        let w = clip.bounds().size.width.max(1.0);
        let max_x = self.documentView().map_or(0.0, |d| (d.frame().size.width - w).max(0.0));
        let x = clip.bounds().origin.x;
        let (lead, trail) = (x > 0.5, x < max_x - 0.5);
        crate::motion::no_actions(|| {
            if !lead && !trail {
                unsafe { l.setMask(None) };
                return;
            }
            let share = (EDGE_FADE / w).min(0.3);
            let c = |a: f64| unsafe { Retained::cast_unchecked::<AnyObject>(objc2_app_kit::NSColor::colorWithWhite_alpha(0.0, a).CGColor()) };
            let m = CAGradientLayer::new();
            m.setFrame(l.bounds());
            m.setStartPoint(CGPoint::new(0.0, 0.5));
            m.setEndPoint(CGPoint::new(1.0, 0.5));
            unsafe {
                m.setColors(Some(&objc2_foundation::NSArray::from_retained_slice(&[
                    c(if lead { 0.0 } else { 1.0 }),
                    c(1.0),
                    c(1.0),
                    c(if trail { 0.0 } else { 1.0 }),
                ])))
            };
            let n = |v: f64| objc2_foundation::NSNumber::new_f64(v);
            m.setLocations(Some(&objc2_foundation::NSArray::from_retained_slice(&[n(0.0), n(share), n(1.0 - share), n(1.0)])));
            unsafe { l.setMask(Some(&m)) };
        });
    }
}

// ================================================================ tile

pub struct TileIvars {
    path: PathBuf,
    shelf: Weak<ShelfView>,
    highlight: OnceCell<Retained<NSView>>,
    icon: OnceCell<Retained<NSImageView>>,
    down_at: Cell<Option<NSPoint>>,
    dragged: Cell<bool>,
}

define_class!(
    /// One file on the shelf: icon + name, hover highlight, click to open,
    /// drag out to copy, right-click menu.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = TileIvars]
    struct TileView;

    unsafe impl NSObjectProtocol for TileView {}

    unsafe impl NSDraggingSource for TileView {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation_mask(&self, _session: &NSDraggingSession, _ctx: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }
    }

    impl TileView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            self.set_hover(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.set_hover(false);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.ivars().down_at.set(Some(e.locationInWindow()));
            self.ivars().dragged.set(false);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let iv = self.ivars();
            let Some(start) = iv.down_at.get() else { return };
            let p = e.locationInWindow();
            if iv.dragged.get() || (p.x - start.x).hypot(p.y - start.y) < 4.0 {
                return;
            }
            iv.dragged.set(true);
            self.begin_drag(e);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            let iv = self.ivars();
            if iv.down_at.take().is_some() && !iv.dragged.get() {
                self.open();
            }
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, _e: &NSEvent) -> Option<Retained<NSMenu>> {
            let mtm = self.mtm();
            let menu = NSMenu::new(mtm);
            let [open, reveal, remove] = strings::tile_menu(language());
            for (title, action) in [(open, sel!(menuOpen:)), (reveal, sel!(menuReveal:)), (remove, sel!(menuRemove:))] {
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(title),
                        Some(action),
                        &NSString::from_str(""),
                    )
                };
                unsafe { item.setTarget(Some(self)) };
                menu.addItem(&item);
                if action == sel!(menuOpen:) {
                    // "Share…" with the system's services (AirDrop, Mail, Messages…).
                    if let Some(share) = self.share_item() {
                        menu.addItem(&share);
                    }
                }
            }
            Some(menu)
        }

        #[unsafe(method(menuOpen:))]
        fn menu_open(&self, _s: Option<&AnyObject>) {
            self.open();
        }

        #[unsafe(method(menuReveal:))]
        fn menu_reveal(&self, _s: Option<&AnyObject>) {
            if let Some(url) = NSURL::from_file_path(&self.ivars().path) {
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
            }
        }

        #[unsafe(method(menuRemove:))]
        fn menu_remove(&self, _s: Option<&AnyObject>) {
            let path = self.ivars().path.clone();
            if let Some(shelf) = self.ivars().shelf.load() {
                // Rebuilding removes this tile; defer so we're off its stack.
                super::dispatch_after(0.0, move || shelf.remove_path(&path));
            }
        }
    }
);

impl TileView {
    fn new(mtm: MainThreadMarker, path: PathBuf, shelf: Weak<ShelfView>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TileIvars {
            path,
            shelf,
            highlight: OnceCell::new(),
            icon: OnceCell::new(),
            down_at: Cell::new(None),
            dragged: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::new(NSPoint::ZERO, TILE)] };
        this.setWantsLayer(true);
        this.build(mtm);
        this
    }

    fn build(&self, mtm: MainThreadMarker) {
        let iv = self.ivars();
        let path = &iv.path;

        let highlight = layer_view(mtm, NSRect::new(NSPoint::ZERO, TILE));
        round(&highlight, 16.0, Some(&white(0.0)));
        self.addSubview(&highlight);

        let img = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&path.to_string_lossy()));
        img.setSize(NSSize::new(ICON * 2.0, ICON * 2.0));
        let icon = NSImageView::imageViewWithImage(&img, mtm);
        icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        icon.setFrame(rect((TILE.width - ICON) / 2.0, 40.0, ICON, ICON));
        self.addSubview(&icon);

        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        let shown = display_name(&name);
        let text = label(mtm, 11.0, unsafe { NSFontWeightMedium }, Label::Primary.alpha_for(crate::accessibility::increase_contrast()));
        text.setStringValue(&NSString::from_str(&shown));
        text.setAlignment(NSTextAlignment::Center);
        text.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        text.setFrame(rect(4.0, 14.0, TILE.width - 8.0, 16.0));
        self.addSubview(&text);
        self.setToolTip(Some(&NSString::from_str(&path.to_string_lossy())));

        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(self),
                None,
            )
        };
        self.addTrackingArea(&area);

        let _ = iv.highlight.set(highlight);
        let _ = iv.icon.set(icon);
    }

    fn set_hover(&self, on: bool) {
        if let Some(h) = self.ivars().highlight.get() {
            layer(h).setBackgroundColor(Some(&white(if on { 0.12 } else { 0.0 }).CGColor()));
        }
    }

    /// The standard "Share…" menu item for this file (`NSSharingServicePicker`).
    fn share_item(&self) -> Option<Retained<NSMenuItem>> {
        let url = NSURL::from_file_path(&self.ivars().path)?;
        let obj: &AnyObject = &url;
        let items = NSArray::from_slice(&[obj]);
        let picker = unsafe { NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items) };
        let item = picker.standardShareMenuItem(self.mtm());
        PICKER.with(|p| *p.borrow_mut() = Some(picker));
        Some(item)
    }

    fn open(&self) {
        if let Some(url) = NSURL::from_file_path(&self.ivars().path) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    fn begin_drag(&self, event: &NSEvent) {
        let iv = self.ivars();
        let Some(url) = NSURL::from_file_path(&iv.path) else { return };
        let Some(abs) = url.absoluteString() else { return };
        let item = NSPasteboardItem::new();
        item.setString_forType(&abs, unsafe { NSPasteboardTypeFileURL });
        let drag = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*item));
        if let Some(icon) = iv.icon.get() {
            let image = icon.image();
            let obj: Option<&AnyObject> = image.as_deref().map(|i| i as &AnyObject);
            unsafe { drag.setDraggingFrame_contents(icon.frame(), obj) };
        }
        self.set_hover(false);
        let _ = self.beginDraggingSessionWithItems_event_source(
            &NSArray::from_retained_slice(&[drag]),
            event,
            ProtocolObject::from_ref(self),
        );
    }
}

/// Finder-style name: hide the `.app` extension.
fn display_name(name: &str) -> String {
    name.strip_suffix(".app").unwrap_or(name).to_string()
}

// ================================================================ drop catcher

type HoverCb = Box<dyn Fn(bool)>;
type DropCb = Box<dyn Fn(Vec<PathBuf>)>;

#[derive(Default)]
pub struct CatcherIvars {
    on_drag_hover: RefCell<Option<HoverCb>>,
    on_drop: RefCell<Option<DropCb>>,
    dragging: Cell<bool>,
}

define_class!(
    /// Transparent overlay that accepts file drags for the island.
    ///
    /// It is invisible to clicks (`hitTest:` returns nil unless a drag is in
    /// progress), so it can sit on top of the island's whole view tree.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = CatcherIvars]
    pub struct DropCatcherView;

    unsafe impl NSObjectProtocol for DropCatcherView {}

    impl DropCatcherView {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            if self.ivars().dragging.get() {
                unsafe { msg_send![super(self), hitTest: point] }
            } else {
                None
            }
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if !accepts(info) {
                return NSDragOperation::None;
            }
            self.ivars().dragging.set(true);
            self.hover(true);
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if accepts(info) { NSDragOperation::Copy } else { NSDragOperation::None }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.ivars().dragging.set(false);
            self.hover(false);
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            accepts(info)
        }

        #[unsafe(method(performDragOperation:))]
        fn perform(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.deliver(dragged_paths(info))
        }

        #[unsafe(method(draggingEnded:))]
        fn dragging_ended(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.ivars().dragging.set(false);
        }
    }
);

impl DropCatcherView {
    /// Create the overlay and register it for file URL drags.
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CatcherIvars::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        register_drop_target(&this);
        this
    }

    /// `true` when a file drag enters the view, `false` when it leaves
    /// without dropping. Not called on drop — `on_drop` is.
    pub fn set_on_drag_hover(&self, f: impl Fn(bool) + 'static) {
        *self.ivars().on_drag_hover.borrow_mut() = Some(Box::new(f));
    }

    /// Dropped file paths (called on the main queue right after the drop).
    pub fn set_on_drop(&self, f: impl Fn(Vec<PathBuf>) + 'static) {
        *self.ivars().on_drop.borrow_mut() = Some(Box::new(f));
    }

    /// Hand dropped paths to `on_drop` after AppKit finishes the drop (the
    /// callback may rebuild views or animate the island).
    fn deliver(&self, paths: Vec<PathBuf>) -> bool {
        if paths.is_empty() {
            return false;
        }
        let this = Weak::from_retained(&self.retain());
        super::dispatch_after(0.0, move || {
            if let Some(this) = this.load() {
                if let Some(cb) = this.ivars().on_drop.borrow().as_ref() {
                    cb(paths);
                }
            }
        });
        true
    }

    fn hover(&self, on: bool) {
        if let Some(cb) = self.ivars().on_drag_hover.borrow().as_ref() {
            cb(on);
        }
    }
}

/// Register any view for file URL drags (what `DropCatcherView` does itself).
pub fn register_drop_target(view: &NSView) {
    let types = NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]);
    view.registerForDraggedTypes(&types);
}

/// Only external file drags: tiles dragged out of our own shelf have a
/// source in this process and are ignored.
fn accepts(info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    info.draggingSource().is_none() && !dragged_paths(info).is_empty()
}

/// File paths on a drag pasteboard.
pub fn dragged_paths(info: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<PathBuf> {
    let pb = info.draggingPasteboard();
    let Some(items) = pb.pasteboardItems() else { return Vec::new() };
    items
        .iter()
        .filter_map(|item| item.stringForType(unsafe { NSPasteboardTypeFileURL }))
        .filter_map(|s| NSURL::URLWithString(&s))
        .filter_map(|u| u.filePathURL().and_then(|u| u.to_file_path()))
        .collect()
}

// ================================================================ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_fills_the_shelf_page_height_under_the_header() {
        use dyn_style::layout::page_heights;
        let page = super::super::EXPANDED.height;
        for (empty, page_h) in [(true, page_heights::SHELF_EMPTY), (false, page_heights::SHELF)] {
            let z = zone_rect(empty);
            let top = page - z.origin.y - z.size.height;
            // Empty: the drop zone fills the page (no header); else it starts under the header.
            assert_eq!(top, if empty { ZONE_BOTTOM } else { ZONE_TOP }, "zone top");
            assert_eq!(top + z.size.height + ZONE_BOTTOM, CGFloat::from(page_h), "zone ends ZONE_BOTTOM above the page bottom");
            // The empty-state block (second line, hint, glyph) is centred on the zone.
            let e = empty_rect(z);
            let (lo, hi) = (EMPTY_SUB.0, EMPTY_GLYPH.1);
            assert_eq!(e.origin.y + (lo + hi) / 2.0, z.origin.y + z.size.height / 2.0);
            assert!(EMPTY_SUB.1 < EMPTY_HINT.0 && EMPTY_HINT.1 < EMPTY_GLYPH.0, "rows don't overlap");
            if empty {
                // 10 pt clear of the dashed edge.
                assert!(e.origin.y + lo - z.origin.y >= 10.0 && z.origin.y + z.size.height - (e.origin.y + hi) >= 10.0);
            }
        }
        // With items the zone is exactly the tile row (it highlights over it).
        assert_eq!((zone_rect(false).origin.y, zone_rect(false).size.height), (ROW.origin.y, ROW.size.height));
        // The header's top band is the same in both states.
        assert!(page - HEADER_TOP - HEADER_H > zone_rect(false).origin.y + zone_rect(false).size.height);
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("22nd-shelf-test-{tag}-{}", std::process::id()));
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
    fn add_dedups_and_moves_to_front() {
        let d = tmp_dir("dedup");
        let (a, b, c) = (touch(&d, "a"), touch(&d, "b"), touch(&d, "c"));
        let mut s = Shelf::load(d.join("shelf.json"));
        assert!(s.add([a.clone(), b.clone()]));
        assert_eq!(s.items(), [a.clone(), b.clone()]);
        // Duplicate inside one batch and against existing entries.
        assert!(s.add([c.clone(), a.clone(), c.clone()]));
        assert_eq!(s.items(), [c.clone(), a.clone(), b.clone()]);
        // Re-adding the same front order changes nothing.
        assert!(!s.add([c.clone()]));
        // Trailing slash is the same path.
        assert!(!s.add([PathBuf::from(format!("{}/", c.display()))]));
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn add_ignores_missing_and_caps() {
        let d = tmp_dir("cap");
        let mut s = Shelf::load(d.join("shelf.json"));
        assert!(!s.add([d.join("nope")]));
        let files: Vec<PathBuf> = (0..30).map(|i| touch(&d, &format!("f{i}"))).collect();
        for f in &files {
            s.add([f.clone()]);
        }
        assert_eq!(s.len(), Shelf::MAX);
        // Newest first; the 6 oldest fell off.
        assert_eq!(s.items()[0], files[29]);
        assert_eq!(s.items()[Shelf::MAX - 1], files[6]);
    }

    #[test]
    fn persists_round_trip_and_prunes_vanished() {
        let d = tmp_dir("persist");
        let store = d.join("nested/dir/shelf.json");
        let (a, b) = (touch(&d, "a.txt"), touch(&d, "b.txt"));
        let mut s = Shelf::load(store.clone());
        s.add([a.clone(), b.clone()]);
        s.save().unwrap();

        let raw: Vec<String> = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
        assert_eq!(raw, [a.to_str().unwrap(), b.to_str().unwrap()]);

        let s2 = Shelf::load(store.clone());
        assert_eq!(s2.items(), [a.clone(), b.clone()]);

        std::fs::remove_file(&a).unwrap();
        let mut s3 = Shelf::load(store.clone());
        assert_eq!(s3.items(), std::slice::from_ref(&b));

        std::fs::remove_file(&b).unwrap();
        assert!(s3.prune());
        assert!(s3.is_empty());
        assert!(!s3.prune());
    }

    #[test]
    fn corrupt_store_is_empty_and_remove_clear_work() {
        let d = tmp_dir("corrupt");
        let store = d.join("shelf.json");
        std::fs::write(&store, b"{not json").unwrap();
        let mut s = Shelf::load(store);
        assert!(s.is_empty());
        let (a, b) = (touch(&d, "a"), touch(&d, "b"));
        s.add([a.clone(), b.clone()]);
        assert!(s.remove(&a));
        assert!(!s.remove(&a));
        assert_eq!(s.items(), [b]);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn app_names_hide_extension() {
        assert_eq!(display_name("Notes.app"), "Notes");
        assert_eq!(display_name("report.pdf"), "report.pdf");
    }
}
