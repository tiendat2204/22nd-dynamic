//! Content rendering: text (DirectWrite) and artwork (WIC) drawn with Direct2D
//! into Composition drawing surfaces.
//!
//! ```text
//! D3D11 device (WARP) → D2D device → CompositionGraphicsDevice
//!                                     (ICompositorInterop::CreateGraphicsDevice)
//!   └─ CompositionDrawingSurface per text / image → surface brush → SpriteVisual
//! ```
//!
//! - **WARP**: the surfaces are tiny and drawn only when their content changes,
//!   so a software device costs nothing per frame, keeps the GPU driver's
//!   per-process memory out of the working set, and survives GPU switches
//!   (hybrid laptops) and driver resets.
//! - **Redraw only on change**: each surface remembers what it last drew
//!   (text, style, size, DPI scale) and skips identical updates.
//! - **DPI-correct**: a surface is allocated in physical pixels
//!   (`ceil(DIPs × scale)`) and drawn with the D2D DPI set to `96 × scale`;
//!   its sprite is sized `pixels / scale` DIPs and placed on a whole pixel, so
//!   after the root's DPI scale it maps 1:1 onto the screen.
//! - **Device lost**: a failed draw with a device-removed error recreates the
//!   D2D device and hands it to Composition (`SetRenderingDevice`). Composition
//!   then raises `RenderingDeviceReplaced` (also raised when it replaces the
//!   device itself); the handler posts [`crate::window::WM_DEVICE_REPLACED`]
//!   to the panel, and the app calls [`Renderer::redraw_all`], which redraws
//!   every live surface.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};

use windows::core::{w, Interface, Result, HRESULT, HSTRING, PCWSTR};
use windows::Foundation::{Size, TypedEventHandler};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::UI::Color;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionDrawingSurface, CompositionGraphicsDevice,
    CompositionLinearGradientBrush, CompositionMappingMode, CompositionMaskBrush,
    CompositionRoundedRectangleGeometry, CompositionSurfaceBrush, Compositor, RenderingDeviceReplacedEventArgs,
    SpriteVisual,
};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1PathGeometry, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_PROPERTIES1, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    IDWriteTextLayout1,
    DWRITE_CLUSTER_METRICS, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat32bppRGBA, IWICBitmap,
    IWICBitmapFrameDecode, IWICBitmapSource, IWICImagingFactory, IWICPalette, WICBitmapCacheOnLoad,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositionGraphicsDeviceInterop, ICompositorInterop,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows_numerics::{Matrix3x2, Vector2, Vector3};

use dyn_style::look::Label;
use dyn_style::text as tokens;

use crate::layout::{snap, Rect};
use crate::marquee::{self, Look, Plan};

/// sRGB + alpha, 0..1.
pub type Rgba = (f32, f32, f32, f32);

/// Which font a text uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Segoe UI Variable (Text optical size below 14.5 DIPs, Display above);
    /// Segoe UI when the variable font is missing.
    Text,
    /// Segoe Fluent Icons; Segoe MDL2 Assets when missing.
    Icons,
    /// Cascadia Mono; Consolas when missing (an agent's command on the ask card).
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// How a [`TextSurface`] draws its text. Always vertically centred in its
/// box, single-line with a tail ellipsis unless `lines > 1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub face: Face,
    pub size: f32,
    pub weight: Weight,
    pub color: Rgba,
    pub align: HAlign,
    /// Lines before the tail ellipsis.
    pub lines: u8,
    /// Tabular (monospaced) digits — the macOS `monospacedDigitSystemFont`.
    pub tabular: bool,
    /// Letter spacing in DIPs added after each character (`dyn_style::text::tracking`).
    pub tracking: f32,
    /// Drawn (and measured) in upper case.
    pub caps: bool,
}

impl TextStyle {
    /// White text at `alpha`, left-aligned, one line.
    pub const fn text(size: f32, weight: Weight, alpha: f32) -> TextStyle {
        TextStyle {
            face: Face::Text,
            size,
            weight,
            color: (1.0, 1.0, 1.0, alpha),
            align: HAlign::Left,
            lines: 1,
            tabular: false,
            tracking: 0.0,
            caps: false,
        }
    }

    /// Medium weight with tabular digits (clock, times).
    pub const fn mono(size: f32, alpha: f32) -> TextStyle {
        let mut s = TextStyle::text(size, Weight::Medium, alpha);
        s.tabular = true;
        s
    }

    /// An icon glyph, centred.
    pub const fn icon(size: f32, color: Rgba) -> TextStyle {
        TextStyle {
            face: Face::Icons,
            size,
            weight: Weight::Regular,
            color,
            align: HAlign::Center,
            lines: 1,
            tabular: false,
            tracking: 0.0,
            caps: false,
        }
    }

    pub const fn align(mut self, align: HAlign) -> TextStyle {
        self.align = align;
        self
    }
}

/// White at a [`Label`] ramp alpha (every text and glyph on the island).
pub const fn label(l: Label) -> Rgba {
    (1.0, 1.0, 1.0, l.alpha() as f32)
}

impl TextStyle {
    /// A shared `dyn_style::text` style as a DirectWrite style: size, weight,
    /// ramp alpha, tabular digits, tracking and caps.
    pub const fn from_token(s: tokens::TextStyle) -> TextStyle {
        let mut t = if s.mono_digits {
            TextStyle::mono(s.size as f32, s.alpha as f32)
        } else {
            let weight = match s.weight {
                tokens::Weight::Regular => Weight::Regular,
                tokens::Weight::Medium => Weight::Medium,
                tokens::Weight::Semibold => Weight::Semibold,
            };
            TextStyle::text(s.size as f32, weight, s.alpha as f32)
        };
        t.tracking = s.tracking as f32;
        t.caps = s.caps;
        t
    }
}

/// The text as drawn: upper-cased for a caps style.
pub fn display_text(text: &str, caps: bool) -> std::borrow::Cow<'_, str> {
    if caps {
        std::borrow::Cow::Owned(text.to_uppercase())
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// What a single-line [`TextSurface`] does when its text is wider than its
/// box (round 2, #4; see [`crate::marquee`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    /// Tail ellipsis (the default).
    Ellipsis,
    /// Trailing `MARQUEE.fade` fade, no ellipsis (compact text, lyric pill).
    Fade,
    /// Scrolls while allowed ([`TextSurface::set_scroll`]), else [`Overflow::Fade`].
    Marquee,
}

/// Widest surface (pixels) a marquee draws two copies into; wider titles fade.
const MAX_SURFACE_PX: f32 = 16_384.0;

/// A surface the renderer can redraw from its stored state.
trait Redraw {
    /// Draw again even if nothing changed (device replaced).
    fn invalidate(&self);
    /// Draw if the state (or DPI scale) differs from what was last drawn.
    fn sync(&self) -> Result<()>;
}

struct Fonts {
    text: PCWSTR,
    display: PCWSTR,
    icons: PCWSTR,
    mono: PCWSTR,
}

struct Shared {
    compositor: Compositor,
    graphics: CompositionGraphicsDevice,
    d2d_factory: ID2D1Factory1,
    /// Current rendering device (replaced on device loss).
    d2d: RefCell<ID2D1Device>,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    /// Images decoded once for every surface showing them.
    decoded: DecodeCache,
    fonts: Fonts,
    /// DIP → pixel factor surfaces are drawn for.
    scale: Cell<f32>,
    /// Windows High Contrast: text alphas move up the high-contrast ramp
    /// (`contrast::alpha`) when drawn.
    high_contrast: Cell<bool>,
    live: RefCell<Vec<Weak<dyn Redraw>>>,
    replaced_token: i64,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = self.graphics.RemoveRenderingDeviceReplaced(self.replaced_token);
    }
}

/// Owns the devices and factories; creates and redraws surfaces.
#[derive(Clone)]
pub struct Renderer(Rc<Shared>);

fn create_d2d_device(factory: &ID2D1Factory1) -> Result<ID2D1Device> {
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let dxgi: IDXGIDevice = device.ok_or_else(windows::core::Error::empty)?.cast()?;
        factory.CreateDevice(&dxgi)
    }
}

/// HRESULTs that mean "recreate the device": DXGI_ERROR_DEVICE_REMOVED,
/// DXGI_ERROR_DEVICE_RESET, D2DERR_RECREATE_TARGET.
fn is_device_lost(code: HRESULT) -> bool {
    matches!(code.0 as u32, 0x887A_0005 | 0x887A_0007 | 0x8899_000C)
}

fn family_exists(collection: &IDWriteFontCollection, name: PCWSTR) -> bool {
    let mut index = 0u32;
    let mut exists = windows::core::BOOL(0);
    unsafe { collection.FindFamilyName(name, &mut index, &mut exists).is_ok() && exists.as_bool() }
}

fn color_f(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 }
}

impl Renderer {
    /// Devices, factories and the Composition graphics device. `hwnd` gets
    /// [`crate::window::WM_DEVICE_REPLACED`] when the rendering device is replaced.
    pub fn new(compositor: &Compositor, hwnd: HWND) -> Result<Renderer> {
        unsafe {
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = create_d2d_device(&d2d_factory)?;
            let interop: ICompositorInterop = compositor.cast()?;
            let graphics = interop.CreateGraphicsDevice(&d2d)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            let mut collection: Option<IDWriteFontCollection> = None;
            dwrite.GetSystemFontCollection(&mut collection, false)?;
            let collection = collection.ok_or_else(windows::core::Error::empty)?;
            let variable = family_exists(&collection, w!("Segoe UI Variable Text"));
            let fluent = family_exists(&collection, w!("Segoe Fluent Icons"));
            let cascadia = family_exists(&collection, w!("Cascadia Mono"));
            let fonts = Fonts {
                text: if variable { w!("Segoe UI Variable Text") } else { w!("Segoe UI") },
                display: if variable { w!("Segoe UI Variable Display") } else { w!("Segoe UI") },
                icons: if fluent { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") },
                mono: if cascadia { w!("Cascadia Mono") } else { w!("Consolas") },
            };

            // The event comes on the UI thread, but the handler type must be
            // Send: post to the panel instead of touching the surfaces here.
            let target = hwnd.0 as isize;
            let replaced_token = graphics.RenderingDeviceReplaced(&TypedEventHandler::<
                CompositionGraphicsDevice,
                RenderingDeviceReplacedEventArgs,
            >::new(move |_, _| {
                let _ = PostMessageW(
                    Some(HWND(target as *mut _)),
                    crate::window::WM_DEVICE_REPLACED,
                    WPARAM(0),
                    LPARAM(0),
                );
                Ok(())
            }))?;

            Ok(Renderer(Rc::new(Shared {
                compositor: compositor.clone(),
                graphics,
                d2d_factory,
                d2d: RefCell::new(d2d),
                dwrite,
                wic,
                decoded: DecodeCache::default(),
                fonts,
                scale: Cell::new(1.0),
                high_contrast: Cell::new(false),
                live: RefCell::new(Vec::new()),
                replaced_token,
            })))
        }
    }

    pub fn compositor(&self) -> &Compositor {
        &self.0.compositor
    }

    pub fn scale(&self) -> f32 {
        self.0.scale.get()
    }

    /// New DPI scale: every live surface is redrawn at the new pixel size.
    pub fn set_scale(&self, scale: f32) -> Result<()> {
        if self.0.scale.replace(scale) != scale {
            self.each_live(|s| s.sync())?;
        }
        Ok(())
    }

    /// Windows High Contrast on / off: every text is drawn again with the
    /// matching alpha ramp.
    pub fn set_high_contrast(&self, on: bool) -> Result<()> {
        if self.0.high_contrast.replace(on) != on {
            self.redraw_all()?;
        }
        Ok(())
    }

    pub fn high_contrast(&self) -> bool {
        self.0.high_contrast.get()
    }

    /// The rendering device was replaced (device lost, GPU switch): redraw
    /// every live surface.
    pub fn redraw_all(&self) -> Result<()> {
        self.each_live(|s| {
            s.invalidate();
            s.sync()
        })
    }

    /// Recreate the D2D device and hand it to Composition, which raises
    /// `RenderingDeviceReplaced` (→ [`Renderer::redraw_all`]). Also usable to
    /// exercise the device-lost path (`--simulate-device-lost`).
    pub fn recover(&self) -> Result<()> {
        let device = create_d2d_device(&self.0.d2d_factory)?;
        let interop: ICompositionGraphicsDeviceInterop = self.0.graphics.cast()?;
        unsafe { interop.SetRenderingDevice(&device)? };
        *self.0.d2d.borrow_mut() = device;
        Ok(())
    }

    fn each_live(&self, mut f: impl FnMut(&dyn Redraw) -> Result<()>) -> Result<()> {
        let live: Vec<Rc<dyn Redraw>> = {
            let mut list = self.0.live.borrow_mut();
            list.retain(|w| w.strong_count() > 0);
            list.iter().filter_map(Weak::upgrade).collect()
        };
        let mut first_err = Ok(());
        for s in live {
            if let Err(e) = f(&*s) {
                if first_err.is_ok() {
                    first_err = Err(e);
                }
            }
        }
        first_err
    }

    /// A vector mark's path (`dyn_style::mark`: a Phosphor UI icon, an AI
    /// tool's brand mark, a dev tool's logo) in its view box (nonzero fill,
    /// as SVG; even-odd where the mark says).
    fn mark_geometry(&self, mark: dyn_style::mark::Mark) -> Result<ID2D1PathGeometry> {
        use dyn_style::brand::Seg;
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING,
        };
        use windows::Win32::Graphics::Direct2D::D2D1_QUADRATIC_BEZIER_SEGMENT;
        let pt = |x: f64, y: f64| Vector2 { X: x as f32, Y: y as f32 };
        unsafe {
            let g = self.0.d2d_factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.SetFillMode(if mark.even_odd() { D2D1_FILL_MODE_ALTERNATE } else { D2D1_FILL_MODE_WINDING });
            let mut open = false;
            for seg in mark.segments() {
                match seg {
                    Seg::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                    }
                    Seg::Line(x, y) if open => sink.AddLine(pt(x, y)),
                    Seg::Cubic(a, b, c, d, e, f) if open => {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(c, d), point3: pt(e, f) })
                    }
                    Seg::Quad(a, b, e, f) if open => sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(e, f) }),
                    Seg::Close if open => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    _ => {}
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            g.cast()
        }
    }

    fn register(&self, s: Weak<dyn Redraw>) {
        self.0.live.borrow_mut().push(s);
    }

    fn new_surface(&self) -> Result<(SpriteVisual, CompositionDrawingSurface, ICompositionDrawingSurfaceInterop)> {
        let surface = self.0.graphics.CreateDrawingSurface(
            Size { Width: 1.0, Height: 1.0 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let sprite = self.0.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&self.0.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        Ok((sprite, surface, interop))
    }

    /// Run `paint` on the surface's D2D context, set up for drawing in DIPs
    /// at the current scale, starting from a transparent clear.
    fn draw(
        &self,
        interop: &ICompositionDrawingSurfaceInterop,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        let s = self.scale();
        unsafe {
            let mut offset = POINT::default();
            let ctx: ID2D1DeviceContext = match interop.BeginDraw(None, &mut offset) {
                Ok(ctx) => ctx,
                Err(e) if is_device_lost(e.code()) => return self.recover(),
                Err(e) => return Err(e),
            };
            ctx.SetDpi(96.0 * s, 96.0 * s);
            ctx.SetTransform(&Matrix3x2::translation(offset.x as f32 / s, offset.y as f32 / s));
            ctx.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let painted = paint(&ctx);
            let ended = interop.EndDraw();
            match ended {
                Err(e) if is_device_lost(e.code()) => return self.recover(),
                other => other?,
            }
            painted
        }
    }

    /// `trim`: tail ellipsis on overflow (off for fading / scrolling text).
    fn format(&self, style: &TextStyle, trim: bool) -> Result<IDWriteTextFormat> {
        let f = &self.0.fonts;
        let family = match style.face {
            Face::Icons => f.icons,
            Face::Mono => f.mono,
            Face::Text if style.size >= 14.5 => f.display,
            Face::Text => f.text,
        };
        let weight: DWRITE_FONT_WEIGHT = match style.weight {
            Weight::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            Weight::Medium => DWRITE_FONT_WEIGHT_MEDIUM,
            Weight::Semibold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
        };
        unsafe {
            let format = self.0.dwrite.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size,
                w!("en-us"),
            )?;
            format.SetTextAlignment(match style.align {
                HAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                HAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                HAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(if style.lines > 1 { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            if !trim {
                return Ok(format);
            }
            let sign = self.0.dwrite.CreateEllipsisTrimmingSign(&format)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            format.SetTrimming(&trimming, &sign)?;
            Ok(format)
        }
    }

    /// The one text layout both drawing and [`Renderer::measure`] use, so a
    /// box sized from a measurement fits what is drawn (caps, tracking,
    /// tabular digits included).
    fn layout(&self, text: &str, style: &TextStyle, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        self.layout_with(text, style, w, h, true)
    }

    fn layout_with(&self, text: &str, style: &TextStyle, w: f32, h: f32, trim: bool) -> Result<IDWriteTextLayout> {
        let wide: Vec<u16> = display_text(text, style.caps).encode_utf16().collect();
        let format = self.format(style, trim)?;
        unsafe {
            let layout = self.0.dwrite.CreateTextLayout(&wide, &format, w.max(0.0), h.max(0.0))?;
            if style.tracking != 0.0 {
                let l1: IDWriteTextLayout1 = layout.cast()?;
                l1.SetCharacterSpacing(
                    0.0,
                    style.tracking,
                    0.0,
                    DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 },
                )?;
            }
            if style.face == Face::Text {
                for range in symbol_runs(text_chars(&wide)) {
                    layout.SetFontFamilyName(w!("Segoe UI Symbol"), range)?;
                }
            }
            if style.tabular {
                let typography = self.0.dwrite.CreateTypography()?;
                typography.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(&typography, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 })?;
            }
            Ok(layout)
        }
    }

    /// Decode `bytes` (PNG, JPEG, …) and scale the whole image to
    /// `side × side` straight-alpha RGBA8 pixels (no aspect crop, like
    /// drawing into a small bitmap context) — for the album-art accent.
    /// The decode is kept for the surfaces that draw the same bytes next.
    /// Fails for bytes WIC can't decode.
    pub fn thumbnail_rgba(&self, bytes: &Rc<[u8]>, side: u32) -> Result<Vec<u8>> {
        let (decoded, _) = self.0.decoded.get(&self.0.wic, bytes, side)?;
        scaled_rgba(&self.0.wic, &decoded.cast()?, side)
    }

    /// Width of `text` in DIPs on one line per `\n`-separated line (the
    /// widest), as drawn with `style` — the macOS `fittingSize().width`.
    pub fn measure(&self, text: &str, style: &TextStyle) -> Result<f32> {
        Ok(self.advance(text, style)?.ceil())
    }

    /// [`Renderer::measure`] unrounded: the pen advance of `text` drawn alone
    /// (left-aligned, one glyph's surface starts its pen here).
    pub fn advance(&self, text: &str, style: &TextStyle) -> Result<f32> {
        if text.is_empty() {
            return Ok(0.0);
        }
        let mut one_line = *style;
        one_line.lines = 1;
        let layout = self.layout(text, &one_line, 100_000.0, 10_000.0)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut m)? };
        Ok(m.widthIncludingTrailingWhitespace)
    }

    /// Pen advance of each character of `text` as laid out in one piece with
    /// `style` (kerning, tracking, tabular figures included: the layout's
    /// cluster widths, `dyn_style::roll::cluster_advances`), so glyphs
    /// drawn one per surface at these steps space like the whole string.
    /// `None` when the clusters don't map onto `text`'s characters (caps
    /// changed the character count).
    pub fn advances(&self, text: &str, style: &TextStyle) -> Result<Option<Vec<f32>>> {
        let shown = display_text(text, style.caps);
        if shown.chars().count() != text.chars().count() {
            return Ok(None);
        }
        if text.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let mut one_line = *style;
        one_line.lines = 1;
        let layout = self.layout_with(text, &one_line, 100_000.0, 10_000.0, false)?;
        // At most one cluster per UTF-16 unit.
        let mut clusters = vec![DWRITE_CLUSTER_METRICS::default(); shown.encode_utf16().count()];
        let mut count = 0u32;
        unsafe { layout.GetClusterMetrics(Some(&mut clusters), &mut count)? };
        let pairs: Vec<(u16, f32)> = clusters.iter().take(count as usize).map(|c| (c.length, c.width)).collect();
        Ok(dyn_style::roll::cluster_advances(&shown, &pairs))
    }
}

/// Size the surface for `w × h` DIPs at `scale` and the sprite to match.
fn fit_surface(
    surface: &CompositionDrawingSurface,
    sprite: &SpriteVisual,
    w: f32,
    h: f32,
    scale: f32,
    current: &Cell<(i32, i32)>,
) -> Result<(i32, i32)> {
    let px = ((w * scale).ceil().max(1.0) as i32, (h * scale).ceil().max(1.0) as i32);
    if current.get() != px {
        surface.Resize(SizeInt32 { Width: px.0, Height: px.1 })?;
        current.set(px);
    }
    sprite.SetSize(Vector2 { X: px.0 as f32 / scale, Y: px.1 as f32 / scale })?;
    Ok(px)
}

fn place(sprite: &SpriteVisual, x: f32, y: f32, scale: f32) -> Result<()> {
    sprite.SetOffset(Vector3 { X: snap(x, scale), Y: snap(y, scale), Z: 0.0 })
}

// ---------------------------------------------------------------- text

#[derive(Clone, Debug, PartialEq)]
struct TextState {
    text: String,
    style: TextStyle,
    frame: Rect,
    overflow: Overflow,
    /// A [`Overflow::Marquee`] may scroll (on screen, animation effects on).
    scroll: bool,
}

impl TextState {
    /// Same text, box, style (colour aside) and fade / scroll settings: a
    /// running marquee keeps going across a redraw (e.g. a recolour).
    fn same_motion(&self, other: &TextState) -> bool {
        let mut style = other.style;
        style.color = self.style.color;
        self.text == other.text
            && self.frame == other.frame
            && self.style == style
            && self.overflow == other.overflow
            && self.scroll == other.scroll
    }
}

/// Fade mask over the text: the surface brush seen through a gradient.
struct Mask {
    brush: CompositionMaskBrush,
    gradient: CompositionLinearGradientBrush,
}

struct TextInner {
    renderer: Renderer,
    sprite: SpriteVisual,
    surface: CompositionDrawingSurface,
    interop: ICompositionDrawingSurfaceInterop,
    /// The sprite's own brush (the mask's source while fading).
    brush: CompositionSurfaceBrush,
    /// Created on the first overflow.
    mask: RefCell<Option<Mask>>,
    pixels: Cell<(i32, i32)>,
    state: RefCell<TextState>,
    /// What is on the surface: state + scale (`None` = must draw).
    drawn: RefCell<Option<(TextState, f32)>>,
}

impl Redraw for TextInner {
    fn invalidate(&self) {
        *self.drawn.borrow_mut() = None;
    }

    fn sync(&self) -> Result<()> {
        let state = self.state.borrow().clone();
        let scale = self.renderer.scale();
        if self.drawn.borrow().as_ref().is_some_and(|(s, k)| *s == state && *k == scale) {
            return Ok(());
        }
        place(&self.sprite, state.frame.x, state.frame.y, scale)?;
        let visible = !state.text.is_empty() && state.frame.w > 0.0 && state.frame.h > 0.0;
        self.sprite.SetIsVisible(visible)?;
        let look = if visible { self.look(&state, scale)? } else { Look::Plain };
        // Only a change of text, box, style, scale or scrolling restarts the
        // brush (and a running marquee's dwell); a recolour just redraws.
        let restart = !self.drawn.borrow().as_ref().is_some_and(|(s, k)| *k == scale && s.same_motion(&state));
        if visible {
            let (w, h) = (state.frame.w, state.frame.h);
            let surface_w = match look {
                Look::Scroll(p) => p.surface_w() as f32,
                Look::Plain | Look::Fade => w,
            };
            fit_surface(&self.surface, &self.sprite, surface_w, h, scale, &self.pixels)?;
            // A vector mark's token (`dyn_style::mark`, `icons::glyph_str`):
            // a UI icon in the text's colour, a brand mark / logo in its own
            // (the text's colour under high contrast), drawn as a path.
            if let Some(mark) = dyn_style::mark::Mark::from_token(&state.text) {
                let hc = self.renderer.high_contrast();
                let (sr, sg, sb, sa) = state.style.color;
                let (r, g, b, a) = match mark.color(false) {
                    Some((r, g, b)) if !hc => (r as f32, g as f32, b as f32, 1.0),
                    Some(_) => (sr, sg, sb, 1.0),
                    None => (sr, sg, sb, crate::contrast::alpha(sa, hc)),
                };
                let geometry = self.renderer.mark_geometry(mark)?;
                let side = (mark.side(f64::from(state.style.size)) as f32).min(w).min(h);
                let k = side / mark.view_box() as f32;
                let (dx, dy) = ((w - side) / 2.0, (h - side) / 2.0);
                let color = color_f((r, g, b, a));
                self.renderer.draw(&self.interop, |ctx| unsafe {
                    let mut base = Matrix3x2::default();
                    ctx.GetTransform(&mut base);
                    ctx.SetTransform(&(Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: dx, M32: dy } * base));
                    let brush = ctx.CreateSolidColorBrush(&color, None)?;
                    ctx.FillGeometry(&geometry, &brush, None);
                    ctx.SetTransform(&base);
                    Ok(())
                })?;
                *self.drawn.borrow_mut() = Some((state, scale));
                return Ok(());
            }
            let runs = self.runs(&state, look)?;
            let (r, g, b, a) = state.style.color;
            let color = color_f((r, g, b, crate::contrast::alpha(a, self.renderer.high_contrast())));
            self.renderer.draw(&self.interop, |ctx| unsafe {
                ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let brush = ctx.CreateSolidColorBrush(&color, None)?;
                for (layout, x, y) in &runs {
                    ctx.DrawTextLayout(Vector2 { X: *x, Y: *y }, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                }
                Ok(())
            })?;
        }
        if restart {
            self.apply_look(look, state.frame.w)?;
        }
        *self.drawn.borrow_mut() = Some((state, scale));
        Ok(())
    }
}

impl TextInner {
    /// The text layouts to draw and where (surface DIPs). Plain: the label
    /// as styled. Fade / scroll: untrimmed, one row per line; a scroll draws
    /// two copies `gap` apart. A faded multi-line text keeps its alignment
    /// on the lines that fit; only overflowing lines start at the leading
    /// edge.
    fn runs(&self, state: &TextState, look: Look) -> Result<Vec<(IDWriteTextLayout, f32, f32)>> {
        let (w, h) = (state.frame.w, state.frame.h);
        let r = &self.renderer;
        let mut style = state.style;
        if look == Look::Plain {
            return Ok(vec![(r.layout(&state.text, &style, w, h)?, 0.0, 0.0)]);
        }
        style.lines = 1;
        let aligned = style;
        style.align = HAlign::Left;
        if let Look::Scroll(p) = look {
            let distance = p.distance as f32;
            let layout = r.layout_with(&state.text, &style, p.surface_w() as f32 - distance, h, false)?;
            return Ok(vec![(layout.clone(), 0.0, 0.0), (layout, distance, 0.0)]);
        }
        let lines: Vec<&str> = state.text.split('\n').collect();
        let all = r.layout_with(&state.text, &style, w, h, false)?;
        if lines.len() < 2 || aligned.align == HAlign::Left {
            return Ok(vec![(all, 0.0, 0.0)]);
        }
        // Row positions from the whole block (vertically centred in the box).
        let mut m = DWRITE_TEXT_METRICS::default();
        let mut rows = vec![DWRITE_LINE_METRICS::default(); lines.len()];
        let mut count = 0u32;
        unsafe {
            all.GetMetrics(&mut m)?;
            all.GetLineMetrics(Some(&mut rows), &mut count)?;
        }
        if count as usize != lines.len() {
            return Ok(vec![(all, 0.0, 0.0)]);
        }
        let mut y = m.top;
        let mut runs = Vec::with_capacity(lines.len());
        for (line, row) in lines.iter().zip(&rows) {
            let fits = marquee::keeps_alignment(r.measure(line, &aligned)?, w);
            let s = if fits { aligned } else { style };
            runs.push((r.layout_with(line, &s, w, row.height, false)?, 0.0, y));
            y += row.height;
        }
        Ok(runs)
    }

    /// How `state` is drawn: plain, faded or scrolling (measures only text
    /// that may overflow).
    fn look(&self, state: &TextState, scale: f32) -> Result<Look> {
        if state.overflow == Overflow::Ellipsis {
            return Ok(Look::Plain);
        }
        let text_w = self.renderer.measure(&state.text, &state.style)?;
        let scroll = state.overflow == Overflow::Marquee && state.scroll;
        Ok(marquee::look(text_w, state.frame.w, scroll, MAX_SURFACE_PX / scale.max(0.01)))
    }

    /// Brush and animation for `look` over a `box_w` box: the plain surface
    /// brush, or the surface seen through a fade mask; a scroll is one
    /// repeating keyframe animation of the surface brush's `Offset.X`.
    fn apply_look(&self, look: Look, box_w: f32) -> Result<()> {
        let offset_x = HSTRING::from("Offset.X");
        self.brush.StopAnimation(&offset_x)?;
        self.brush.SetOffset(Vector2 { X: 0.0, Y: 0.0 })?;
        let leading = match look {
            Look::Plain => {
                if self.mask.borrow().is_some() {
                    self.sprite.SetBrush(&self.brush)?;
                }
                return Ok(());
            }
            Look::Fade => false,
            Look::Scroll(_) => true,
        };
        let c = self.renderer.compositor();
        if self.mask.borrow().is_none() {
            let gradient = c.CreateLinearGradientBrush()?;
            gradient.SetMappingMode(CompositionMappingMode::Absolute)?;
            let brush = c.CreateMaskBrush()?;
            brush.SetSource(&self.brush)?;
            brush.SetMask(&gradient)?;
            *self.mask.borrow_mut() = Some(Mask { brush, gradient });
        }
        let mask = self.mask.borrow();
        let Some(m) = mask.as_ref() else { return Ok(()) };
        // In the sprite's DIPs: the box, whatever the (wider) surface.
        m.gradient.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        m.gradient.SetEndPoint(Vector2 { X: box_w.max(1.0), Y: 0.0 })?;
        let stops = m.gradient.ColorStops()?;
        stops.Clear()?;
        let mut edge = None;
        for (i, (offset, alpha)) in marquee::mask_stops(box_w, leading).into_iter().enumerate() {
            let color = Color { A: (alpha * 255.0).round() as u8, R: 255, G: 255, B: 255 };
            let stop = c.CreateColorGradientStopWithOffsetAndColor(offset, color)?;
            stops.Append(&stop)?;
            if leading && i == 1 {
                // The leading fade's inner edge: at 0 (no fade) while resting.
                stop.SetOffset(0.0)?;
                edge = Some((stop, offset));
            }
        }
        self.sprite.SetBrush(&m.brush)?;
        if let Look::Scroll(p) = look {
            // Started together: one loop clock for the scroll and its fade.
            self.brush.StartAnimation(&offset_x, &scroll_animation(c, &p)?)?;
            if let Some((stop, width)) = edge {
                stop.StartAnimation(&HSTRING::from("Offset"), &leading_animation(c, &p, width)?)?;
            }
        }
        Ok(())
    }
}

/// The marquee loop: rest `dwell` (`DelayTime`), scroll one copy left, rest
/// at the end frame (identical to the start), repeat forever.
fn scroll_animation(c: &Compositor, p: &Plan) -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
    let linear = c.CreateLinearEasingFunction()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrameWithEasingFunction(0.0, 0.0, &linear)?;
    let distance = p.distance as f32;
    a.InsertKeyFrameWithEasingFunction(marquee::scroll_end(p), -distance, &linear)?;
    a.InsertKeyFrameWithEasingFunction(1.0, -distance, &linear)?;
    a.SetDuration(crate::motion::secs(p.period()))?;
    a.SetDelayTime(crate::motion::secs(p.dwell))?;
    a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    Ok(a)
}

/// The leading fade's inner edge over the marquee loop (`marquee::leading_keys`
/// × `width`, the fade as a gradient offset), with the scroll's timing.
fn leading_animation(c: &Compositor, p: &Plan, width: f32) -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
    let linear = c.CreateLinearEasingFunction()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    for (progress, share) in marquee::leading_keys(p) {
        a.InsertKeyFrameWithEasingFunction(progress, share * width, &linear)?;
    }
    a.SetDuration(crate::motion::secs(p.period()))?;
    a.SetDelayTime(crate::motion::secs(p.dwell))?;
    a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    Ok(a)
}

/// A text label: a sprite showing a DirectWrite-rendered surface.
pub struct TextSurface(Rc<TextInner>);

impl TextSurface {
    pub fn new(renderer: &Renderer, style: TextStyle) -> Result<TextSurface> {
        let (sprite, surface, interop) = renderer.new_surface()?;
        sprite.SetIsVisible(false)?;
        let brush: CompositionSurfaceBrush = sprite.Brush()?.cast()?;
        let inner = Rc::new(TextInner {
            renderer: renderer.clone(),
            sprite,
            surface,
            interop,
            brush,
            mask: RefCell::new(None),
            pixels: Cell::new((1, 1)),
            state: RefCell::new(TextState {
                text: String::new(),
                style,
                frame: Rect::default(),
                overflow: Overflow::Ellipsis,
                scroll: false,
            }),
            drawn: RefCell::new(None),
        });
        let weak: Weak<dyn Redraw> = Rc::downgrade(&inner) as Weak<dyn Redraw>;
        renderer.register(weak);
        Ok(TextSurface(inner))
    }

    pub fn visual(&self) -> &SpriteVisual {
        &self.0.sprite
    }

    /// The text currently set.
    pub fn text(&self) -> String {
        self.0.state.borrow().text.clone()
    }

    pub fn set_text(&self, text: &str) -> Result<()> {
        if self.0.state.borrow().text != text {
            self.0.state.borrow_mut().text = text.to_string();
        }
        self.0.sync()
    }

    /// Text, style and frame at once (one draw at most).
    pub fn set_content(&self, text: &str, style: TextStyle, frame: Rect) -> Result<()> {
        {
            let mut s = self.0.state.borrow_mut();
            if s.text != text {
                s.text = text.to_string();
            }
            s.style = style;
            s.frame = frame;
        }
        self.0.sync()
    }

    pub fn style(&self) -> TextStyle {
        self.0.state.borrow().style
    }

    pub fn set_style(&self, style: TextStyle) -> Result<()> {
        self.0.state.borrow_mut().style = style;
        self.0.sync()
    }

    pub fn set_color(&self, color: Rgba) -> Result<()> {
        self.0.state.borrow_mut().style.color = color;
        self.0.sync()
    }

    /// Position (DIPs, in the parent; snapped to whole pixels) and box size.
    pub fn set_frame(&self, frame: Rect) -> Result<()> {
        self.0.state.borrow_mut().frame = frame;
        self.0.sync()
    }

    /// What an overflowing text does (default [`Overflow::Ellipsis`]).
    pub fn set_overflow(&self, overflow: Overflow) -> Result<()> {
        self.0.state.borrow_mut().overflow = overflow;
        self.0.sync()
    }

    /// Let a [`Overflow::Marquee`] scroll: on screen with animation effects
    /// on. Off stops it (the trailing fade stays); on (re)starts it after
    /// the dwell. A text change restarts it too.
    pub fn set_scroll(&self, on: bool) -> Result<()> {
        self.0.state.borrow_mut().scroll = on;
        self.0.sync()
    }
}

// ---------------------------------------------------------------- image

struct ImageState {
    /// Encoded PNG / JPEG / … bytes; `None` = no image.
    bytes: Option<Rc<[u8]>>,
    /// Bumped whenever `bytes` changes.
    generation: u64,
    frame: Rect,
    radius: f32,
}

struct ImageInner {
    renderer: Renderer,
    sprite: SpriteVisual,
    surface: CompositionDrawingSurface,
    interop: ICompositionDrawingSurfaceInterop,
    clip: CompositionRoundedRectangleGeometry,
    pixels: Cell<(i32, i32)>,
    state: RefCell<ImageState>,
    /// (generation, frame, scale) on the surface.
    drawn: Cell<Option<(u64, Rect, f32)>>,
    /// The bytes decoded and drew.
    ok: Cell<bool>,
    /// The owner hides the image (e.g. timer-only compact). The sprite shows
    /// only while `ok && !hidden`; every redraw applies both.
    hidden: Cell<bool>,
}

/// Aspect-fill crop: the part of a `src_w × src_h` image (already scaled by
/// `k = max(dst_w / src_w, dst_h / src_h)`) that fills `dst_w × dst_h`,
/// centred. Returns `(scaled_w, scaled_h, crop_x, crop_y)` in pixels.
pub fn fill_crop(src: (u32, u32), dst: (i32, i32)) -> (u32, u32, f32, f32) {
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let (dw, dh) = (dst.0.max(1) as f32, dst.1.max(1) as f32);
    let k = (dw / sw).max(dh / sh);
    let (w, h) = ((sw * k).round().max(dw), (sh * k).round().max(dh));
    (w as u32, h as u32, ((w - dw) / 2.0).floor(), ((h - dh) / 2.0).floor())
}

/// See [`Renderer::thumbnail_rgba`].
#[cfg(test)]
fn thumbnail_rgba(wic: &IWICImagingFactory, bytes: &[u8], side: u32) -> Result<Vec<u8>> {
    let (frame, _) = decode(wic, bytes)?;
    scaled_rgba(wic, &frame.cast()?, side)
}

/// `source` scaled whole to `side × side` straight-alpha RGBA8 pixels.
fn scaled_rgba(wic: &IWICImagingFactory, source: &IWICBitmapSource, side: u32) -> Result<Vec<u8>> {
    let side = side.max(1);
    unsafe {
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(source, side, side, WICBitmapInterpolationModeFant)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )?;
        let mut buf = vec![0u8; (side * side * 4) as usize];
        converter.CopyPixels(std::ptr::null(), side * 4, &mut buf)?;
        Ok(buf)
    }
}

/// First frame of encoded image bytes (PNG, JPEG, BMP, GIF, …) and its size.
/// `bytes` must outlive the returned frame's use (WIC reads it lazily).
fn decode(wic: &IWICImagingFactory, bytes: &[u8]) -> Result<(IWICBitmapFrameDecode, (u32, u32))> {
    unsafe {
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        Ok((frame, (w, h)))
    }
}

/// The short side a decoded image is kept at (or its own, if smaller):
/// the expanded art (64 DIPs) up to 400 % scale, so every tile scales
/// down from it.
const DECODED_SIDE: u32 = 256;
/// Decoded images kept at once (artwork, and a few banner / shelf icons).
const DECODED_KEEP: usize = 4;

/// One image decoded, kept for every surface that shows the same bytes.
struct Decoded {
    bytes: Rc<[u8]>,
    bitmap: IWICBitmap,
    size: (u32, u32),
    /// `bitmap` is the source's own size (nothing finer to decode).
    full: bool,
}

/// Images decoded once and shared: a track change decodes its cover once
/// for the compact tile, the expanded art, the bubble, the trailing side
/// and the accent sample, instead of once each. Keyed by the bytes' `Rc`;
/// an entry nobody else holds any more is dropped on the next lookup.
#[derive(Default)]
struct DecodeCache(RefCell<Vec<Decoded>>);

impl DecodeCache {
    /// `bytes` decoded to premultiplied BGRA, with a short side of at least
    /// `need` pixels (or the source's own size) and its size; decoded only
    /// on a miss. Fails for bytes WIC can't decode.
    fn get(&self, wic: &IWICImagingFactory, bytes: &Rc<[u8]>, need: u32) -> Result<(IWICBitmap, (u32, u32))> {
        let mut entries = self.0.borrow_mut();
        // Gone everywhere else: nothing will ask for it again.
        entries.retain(|e| Rc::strong_count(&e.bytes) > 1 || Rc::ptr_eq(&e.bytes, bytes));
        if let Some(e) = entries.iter().find(|e| Rc::ptr_eq(&e.bytes, bytes) && (e.full || e.size.0.min(e.size.1) >= need)) {
            return Ok((e.bitmap.clone(), e.size));
        }
        let (bitmap, size, full) = decode_scaled(wic, bytes, need.max(DECODED_SIDE))?;
        entries.retain(|e| !Rc::ptr_eq(&e.bytes, bytes));
        entries.insert(0, Decoded { bytes: bytes.clone(), bitmap: bitmap.clone(), size, full });
        entries.truncate(DECODED_KEEP);
        Ok((bitmap, size))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// `bytes` decoded into memory as premultiplied BGRA, scaled down (Fant) so
/// its short side is `side` when the source is larger. Returns the bitmap,
/// its size and whether it is the source's own size.
fn decode_scaled(wic: &IWICImagingFactory, bytes: &[u8], side: u32) -> Result<(IWICBitmap, (u32, u32), bool)> {
    unsafe {
        let (frame, (iw, ih)) = decode(wic, bytes)?;
        let short = iw.min(ih).max(1);
        let (w, h, full) = if short > side {
            let k = side as f64 / short as f64;
            (((iw as f64 * k).round() as u32).max(1), ((ih as f64 * k).round() as u32).max(1), false)
        } else {
            (iw.max(1), ih.max(1), true)
        };
        let source: IWICBitmapSource = if full {
            frame.cast()?
        } else {
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
            scaler.cast()?
        };
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )?;
        // Cached on load: the decode happens here, once; the stream and
        // decoder are released with this scope.
        let bitmap = wic.CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)?;
        Ok((bitmap, (w, h), full))
    }
}

impl ImageInner {
    fn paint(&self, bytes: &Rc<[u8]>, px: (i32, i32)) -> Result<()> {
        let wic = &self.renderer.0.wic;
        let need = px.0.max(px.1).max(1) as u32;
        unsafe {
            let (decoded, (iw, ih)) = self.renderer.0.decoded.get(wic, bytes, need)?;
            let (sw, sh, cx, cy) = fill_crop((iw, ih), px);
            let scaler = wic.CreateBitmapScaler()?;
            let mode = if sw < iw { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeHighQualityCubic };
            scaler.Initialize(&decoded, sw, sh, mode)?;
            let converter = wic.CreateFormatConverter()?;
            converter.Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            let source: IWICBitmapSource = converter.cast()?;
            let scale = self.renderer.scale();
            self.renderer.draw(&self.interop, |ctx| {
                // 96 DPI bitmap: one bitmap pixel = one unit of the source rect.
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    colorContext: ManuallyDrop::new(None),
                };
                let bitmap = ctx.CreateBitmapFromWicBitmap(&source, Some(&props))?;
                let dest = D2D_RECT_F { left: 0.0, top: 0.0, right: px.0 as f32 / scale, bottom: px.1 as f32 / scale };
                let src = D2D_RECT_F { left: cx, top: cy, right: cx + px.0 as f32, bottom: cy + px.1 as f32 };
                ctx.DrawBitmap(&bitmap, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&src), None);
                Ok(())
            })
        }
    }
}

impl Redraw for ImageInner {
    fn invalidate(&self) {
        self.drawn.set(None);
    }

    fn sync(&self) -> Result<()> {
        let (bytes, generation, frame, radius) = {
            let s = self.state.borrow();
            (s.bytes.clone(), s.generation, s.frame, s.radius)
        };
        let scale = self.renderer.scale();
        if self.drawn.get() == Some((generation, frame, scale)) {
            return Ok(());
        }
        place(&self.sprite, frame.x, frame.y, scale)?;
        let mut ok = false;
        if let Some(bytes) = bytes.filter(|_| frame.w > 0.0 && frame.h > 0.0) {
            let px = fit_surface(&self.surface, &self.sprite, frame.w, frame.h, scale, &self.pixels)?;
            let size = Vector2 { X: px.0 as f32 / scale, Y: px.1 as f32 / scale };
            self.clip.SetSize(size)?;
            let r = radius.min(size.X / 2.0).min(size.Y / 2.0).max(0.0);
            self.clip.SetCornerRadius(Vector2 { X: r, Y: r })?;
            // Undecodable bytes are not an app error: the caller shows its placeholder.
            ok = self.paint(&bytes, px).is_ok();
        }
        self.ok.set(ok);
        self.sprite.SetIsVisible(ok && !self.hidden.get())?;
        self.drawn.set(Some((generation, frame, scale)));
        Ok(())
    }
}

/// Artwork: WIC-decoded image bytes drawn aspect-fill into a sprite clipped
/// to a rounded rect.
pub struct ImageSurface(Rc<ImageInner>);

impl ImageSurface {
    pub fn new(renderer: &Renderer) -> Result<ImageSurface> {
        let (sprite, surface, interop) = renderer.new_surface()?;
        sprite.SetIsVisible(false)?;
        let c = renderer.compositor();
        let clip = c.CreateRoundedRectangleGeometry()?;
        sprite.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let inner = Rc::new(ImageInner {
            renderer: renderer.clone(),
            sprite,
            surface,
            interop,
            clip,
            pixels: Cell::new((1, 1)),
            state: RefCell::new(ImageState { bytes: None, generation: 0, frame: Rect::default(), radius: 0.0 }),
            drawn: Cell::new(None),
            ok: Cell::new(false),
            hidden: Cell::new(false),
        });
        let weak: Weak<dyn Redraw> = Rc::downgrade(&inner) as Weak<dyn Redraw>;
        renderer.register(weak);
        Ok(ImageSurface(inner))
    }

    pub fn visual(&self) -> &SpriteVisual {
        &self.0.sprite
    }

    /// New image bytes (`None` clears), shared without a copy. Returns
    /// whether an image now shows (false for no bytes or bytes WIC can't decode).
    pub fn set(&self, bytes: Option<Rc<[u8]>>) -> Result<bool> {
        let same = {
            let s = self.0.state.borrow();
            match (&s.bytes, &bytes) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || **a == **b,
                (None, None) => true,
                _ => false,
            }
        };
        if !same {
            let mut s = self.0.state.borrow_mut();
            s.bytes = bytes;
            s.generation += 1;
        }
        self.0.sync()?;
        Ok(self.0.ok.get())
    }

    /// Hide the image even when it decodes (the owner shows a placeholder).
    pub fn set_hidden(&self, hidden: bool) -> Result<()> {
        if self.0.hidden.replace(hidden) != hidden {
            self.0.sprite.SetIsVisible(self.0.ok.get() && !hidden)?;
        }
        Ok(())
    }

    /// Whether an image shows (decoded and not hidden).
    pub fn shown(&self) -> bool {
        self.0.ok.get() && !self.0.hidden.get()
    }

    /// Position, size (DIPs) and corner radius.
    pub fn set_frame(&self, frame: Rect, radius: f32) -> Result<()> {
        {
            let mut s = self.0.state.borrow_mut();
            if s.radius != radius {
                s.radius = radius;
                s.generation += 1;
            }
            s.frame = frame;
        }
        self.0.sync()
    }
}


/// Each character of UTF-16 `wide` with its position and length in code units.
fn text_chars(wide: &[u16]) -> impl Iterator<Item = (u32, u32, char)> + '_ {
    let mut at = 0u32;
    char::decode_utf16(wide.iter().copied()).map(move |c| {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        let item = (at, c.len_utf16() as u32, c);
        at += item.1;
        item
    })
}

/// Pictographs in a text line (the Keep Awake cup, weather symbols) drawn
/// in Segoe UI Symbol: one tint like the text around them, where the
/// system fallback would pick the colour emoji font.
fn is_symbol(c: char) -> bool {
    matches!(c as u32, 0x2600..=0x27BF | 0x1F300..=0x1F5FF)
}

/// The ranges of [`is_symbol`] characters, adjacent ones merged.
fn symbol_runs(chars: impl Iterator<Item = (u32, u32, char)>) -> Vec<DWRITE_TEXT_RANGE> {
    let mut runs: Vec<DWRITE_TEXT_RANGE> = Vec::new();
    for (at, len, _) in chars.filter(|&(_, _, c)| is_symbol(c)) {
        match runs.last_mut() {
            Some(r) if r.startPosition + r.length == at => r.length += len,
            _ => runs.push(DWRITE_TEXT_RANGE { startPosition: at, length: len }),
        }
    }
    runs
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictographs_get_the_symbol_font_runs() {
        let wide: Vec<u16> = "04:05 \u{2615}  \u{1F327}\u{26C5} 24° 100%".encode_utf16().collect();
        let runs: Vec<(u32, u32)> = symbol_runs(text_chars(&wide)).iter().map(|r| (r.startPosition, r.length)).collect();
        // The cup at 6; the rain (a surrogate pair) and the sun-behind-cloud
        // after it merge into one run of three code units.
        assert_eq!(runs, [(6, 1), (9, 3)]);
        let plain: Vec<u16> = "Quarterly report.pdf 45%".encode_utf16().collect();
        assert!(symbol_runs(text_chars(&plain)).is_empty());
    }

    #[test]
    fn token_styles_carry_tracking_and_caps() {
        let caps = TextStyle::from_token(tokens::CAPS);
        assert!(caps.caps);
        assert_eq!(caps.tracking, 0.5);
        assert_eq!(caps.color.3, Label::Tertiary.alpha() as f32);
        assert_eq!(caps.weight, Weight::Semibold);
        let times = TextStyle::from_token(tokens::style(tokens::TextRole::Times));
        assert!(times.tabular && !times.caps);
        assert_eq!(times.tracking, 0.0);
    }

    #[test]
    fn caps_upper_case_only_when_asked() {
        assert_eq!(display_text("Spotify", true), "SPOTIFY");
        assert_eq!(display_text("Spotify", false), "Spotify");
    }

    #[test]
    fn device_lost_codes() {
        assert!(is_device_lost(HRESULT(0x887A_0005_u32 as i32)));
        assert!(is_device_lost(HRESULT(0x887A_0007_u32 as i32)));
        assert!(is_device_lost(HRESULT(0x8899_000C_u32 as i32)));
        assert!(!is_device_lost(HRESULT(0x8007_000E_u32 as i32))); // E_OUTOFMEMORY
    }

    #[test]
    fn fill_crop_square_into_square() {
        assert_eq!(fill_crop((600, 600), (96, 96)), (96, 96, 0.0, 0.0));
    }

    #[test]
    fn fill_crop_wide_image_crops_the_sides() {
        // 16:9 thumbnail into a 64 px square: scaled to 114×64, 25 px cut each side.
        let (w, h, x, y) = fill_crop((1280, 720), (64, 64));
        assert_eq!((w, h), (114, 64));
        assert_eq!((x, y), (25.0, 0.0));
    }

    #[test]
    fn fill_crop_tall_image_crops_top_and_bottom() {
        let (w, h, x, y) = fill_crop((100, 200), (50, 50));
        assert_eq!((w, h), (50, 100));
        assert_eq!((x, y), (0.0, 25.0));
    }

    fn wic() -> IWICImagingFactory {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        }
    }

    #[test]
    fn decodes_png_artwork() {
        let (_, size) = decode(&wic(), include_bytes!("../assets/demo-art.png")).unwrap();
        assert_eq!(size, (160, 160));
    }

    #[test]
    fn rejects_garbage_bytes() {
        assert!(decode(&wic(), b"not an image at all").is_err());
        assert!(decode(&wic(), &[]).is_err());
    }

    #[test]
    fn thumbnail_is_side_squared_rgba() {
        let px = thumbnail_rgba(&wic(), include_bytes!("../assets/demo-art.png"), 24).unwrap();
        assert_eq!(px.len(), 24 * 24 * 4);
        // The centre of the cover is opaque.
        assert_eq!(px[(12 * 24 + 12) * 4 + 3], 255);
        assert!(thumbnail_rgba(&wic(), b"nope", 24).is_err());
    }

    #[test]
    fn the_same_bytes_decode_once() {
        let wic = wic();
        let cache = DecodeCache::default();
        let art: Rc<[u8]> = Rc::from(&include_bytes!("../assets/demo-art.png")[..]);
        let (a, size) = cache.get(&wic, &art, 24).unwrap();
        // 160 px is below the kept side: the source's own size.
        assert_eq!(size, (160, 160));
        // Any tile size, and the accent sample, reuse that bitmap.
        for need in [24, 64, 128, 320] {
            let (b, _) = cache.get(&wic, &art, need).unwrap();
            assert_eq!(a.as_raw(), b.as_raw(), "need {need}");
        }
        // The same bytes in another `Rc` (another track) decode anew.
        let other: Rc<[u8]> = Rc::from(&include_bytes!("../assets/demo-art.png")[..]);
        let (c, _) = cache.get(&wic, &other, 24).unwrap();
        assert_ne!(a.as_raw(), c.as_raw());
        assert_eq!(cache.len(), 2);
        // Once nobody holds the old cover, the next lookup drops it.
        drop(art);
        cache.get(&wic, &other, 24).unwrap();
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&wic, &Rc::from(&b"nope"[..]), 24).is_err());
    }

    #[test]
    fn a_large_cover_is_kept_at_the_kept_side() {
        let wic = wic();
        // A 600 × 400 cover: kept with its short side at DECODED_SIDE.
        let (bitmap, size, full) = unsafe {
            let b = wic.CreateBitmap(600, 400, &GUID_WICPixelFormat32bppPBGRA, windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad).unwrap();
            let src: IWICBitmapSource = b.cast().unwrap();
            let enc = encode_png(&wic, &src);
            decode_scaled(&wic, &enc, DECODED_SIDE).unwrap()
        };
        assert_eq!(size, (384, 256));
        assert!(!full);
        let (mut w, mut h) = (0, 0);
        unsafe { bitmap.GetSize(&mut w, &mut h).unwrap() };
        assert_eq!((w, h), size);
    }

    /// `src` as PNG bytes.
    fn encode_png(wic: &IWICImagingFactory, src: &IWICBitmapSource) -> Vec<u8> {
        use windows::Win32::Graphics::Imaging::{GUID_ContainerFormatPng, WICBitmapEncoderNoCache};
        use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
        use windows::Win32::System::Com::{STATFLAG_NONAME, STREAM_SEEK_SET};
        unsafe {
            let stream = CreateStreamOnHGlobal(Default::default(), true).unwrap();
            let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).unwrap();
            enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut()).unwrap();
            let frame = frame.unwrap();
            frame.Initialize(None).unwrap();
            frame.WriteSource(src, std::ptr::null()).unwrap();
            frame.Commit().unwrap();
            enc.Commit().unwrap();
            let mut stat = Default::default();
            stream.Stat(&mut stat, STATFLAG_NONAME).unwrap();
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            let mut buf = vec![0u8; stat.cbSize as usize];
            let mut read = 0u32;
            stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)).ok().unwrap();
            buf.truncate(read as usize);
            buf
        }
    }

    #[test]
    fn demo_art_has_an_accent() {
        let px = thumbnail_rgba(&wic(), include_bytes!("../assets/demo-art.png"), crate::tint::SIDE).unwrap();
        assert!(crate::tint::dominant(&px).is_some());
    }

    #[test]
    fn fill_crop_upscales_small_images() {
        assert_eq!(fill_crop((32, 32), (96, 96)), (96, 96, 0.0, 0.0));
    }
}
