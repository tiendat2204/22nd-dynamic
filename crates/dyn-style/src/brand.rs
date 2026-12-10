//! Brand marks of the AI tools the island shows (Claude Code, Gemini CLI,
//! Cursor, GitHub Copilot), as vector paths drawn in the brand colour —
//! monochrome under Increase Contrast. Path data from Simple Icons
//! (<https://github.com/simple-icons/simple-icons>, CC0-1.0); the marks are
//! trademarks of their owners, used only to name the tool. Codex's mark is
//! from LobeHub's lobe-icons (`@lobehub/icons-static-svg` 1.107.0, MIT;
//! Simple Icons dropped OpenAI's marks). Studio › Agents › "Show brand logos"
//! turns all marks off (plain glyphs).
//!
//! [`parse`] turns SVG path data into absolute [`Seg`]ments (arcs become
//! cubics) in the 24 × 24 view box; each app builds its own path from them
//! (`CGPath` on macOS, an `ID2D1PathGeometry` on Windows).

use dyn_core::agent::Source;

/// Side of the Simple Icons view box.
pub const VIEW_BOX: f64 = 24.0;

/// Simple Icons `claude` (CC0-1.0, simple-icons 16.40.0).
pub const CLAUDE_PATH: &str = "m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z";

/// Simple Icons `googlegemini` (CC0-1.0, simple-icons 16.40.0).
pub const GEMINI_PATH: &str = "M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81";

/// Simple Icons `cursor` (CC0-1.0, simple-icons 16.40.0).
pub const CURSOR_PATH: &str = "M11.503.131 1.891 5.678a.84.84 0 0 0-.42.726v11.188c0 .3.162.575.42.724l9.609 5.55a1 1 0 0 0 .998 0l9.61-5.55a.84.84 0 0 0 .42-.724V6.404a.84.84 0 0 0-.42-.726L12.497.131a1.01 1.01 0 0 0-.996 0M2.657 6.338h18.55c.263 0 .43.287.297.515L12.23 22.918c-.062.107-.229.064-.229-.06V12.335a.59.59 0 0 0-.295-.51l-9.11-5.257c-.109-.063-.064-.23.061-.23";

/// Simple Icons `githubcopilot` (CC0-1.0, simple-icons 16.40.0).
pub const COPILOT_PATH: &str = "M23.922 16.997C23.061 18.492 18.063 22.02 12 22.02 5.937 22.02.939 18.492.078 16.997A.641.641 0 0 1 0 16.741v-2.869a.883.883 0 0 1 .053-.22c.372-.935 1.347-2.292 2.605-2.656.167-.429.414-1.055.644-1.517a10.098 10.098 0 0 1-.052-1.086c0-1.331.282-2.499 1.132-3.368.397-.406.89-.717 1.474-.952C7.255 2.937 9.248 1.98 11.978 1.98c2.731 0 4.767.957 6.166 2.093.584.235 1.077.546 1.474.952.85.869 1.132 2.037 1.132 3.368 0 .368-.014.733-.052 1.086.23.462.477 1.088.644 1.517 1.258.364 2.233 1.721 2.605 2.656a.841.841 0 0 1 .053.22v2.869a.641.641 0 0 1-.078.256Zm-11.75-5.992h-.344a4.359 4.359 0 0 1-.355.508c-.77.947-1.918 1.492-3.508 1.492-1.725 0-2.989-.359-3.782-1.259a2.137 2.137 0 0 1-.085-.104L4 11.746v6.585c1.435.779 4.514 2.179 8 2.179 3.486 0 6.565-1.4 8-2.179v-6.585l-.098-.104s-.033.045-.085.104c-.793.9-2.057 1.259-3.782 1.259-1.59 0-2.738-.545-3.508-1.492a4.359 4.359 0 0 1-.355-.508Zm2.328 3.25c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm-5 0c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm3.313-6.185c.136 1.057.403 1.913.878 2.497.442.544 1.134.938 2.344.938 1.573 0 2.292-.337 2.657-.751.384-.435.558-1.15.558-2.361 0-1.14-.243-1.847-.705-2.319-.477-.488-1.319-.862-2.824-1.025-1.487-.161-2.192.138-2.533.529-.269.307-.437.808-.438 1.578v.021c0 .265.021.562.063.893Zm-1.626 0c.042-.331.063-.628.063-.894v-.02c-.001-.77-.169-1.271-.438-1.578-.341-.391-1.046-.69-2.533-.529-1.505.163-2.347.537-2.824 1.025-.462.472-.705 1.179-.705 2.319 0 1.211.175 1.926.558 2.361.365.414 1.084.751 2.657.751 1.21 0 1.902-.394 2.344-.938.475-.584.742-1.44.878-2.497Z";

/// lobe-icons `codex` (MIT, `@lobehub/icons-static-svg` 1.107.0; even-odd fill).
pub const CODEX_PATH: &str = "M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z";

/// A brand mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    Claude,
    Gemini,
    Cursor,
    Copilot,
    Codex,
}

impl Brand {
    pub const ALL: [Brand; 5] = [Brand::Claude, Brand::Gemini, Brand::Cursor, Brand::Copilot, Brand::Codex];

    /// The tool's mark, if we have one.
    pub const fn of(source: Source) -> Option<Brand> {
        match source {
            Source::Claude => Some(Brand::Claude),
            Source::Gemini => Some(Brand::Gemini),
            Source::Cursor => Some(Brand::Cursor),
            Source::Copilot => Some(Brand::Copilot),
            Source::Codex => Some(Brand::Codex),
            Source::Script => None,
        }
    }

    pub const fn path(self) -> &'static str {
        match self {
            Brand::Claude => CLAUDE_PATH,
            Brand::Gemini => GEMINI_PATH,
            Brand::Cursor => CURSOR_PATH,
            Brand::Copilot => COPILOT_PATH,
            Brand::Codex => CODEX_PATH,
        }
    }

    /// The path fills even-odd (else nonzero, SVG's default).
    pub const fn even_odd(self) -> bool {
        matches!(self, Brand::Codex)
    }

    /// The brand colour (sRGB), or `None` for a black mark: drawn in the
    /// primary label colour (white on the dark island).
    pub const fn color(self) -> Option<(f64, f64, f64)> {
        match self {
            // #D97757
            Brand::Claude => Some((217.0 / 255.0, 119.0 / 255.0, 87.0 / 255.0)),
            // #8E75B2
            Brand::Gemini => Some((142.0 / 255.0, 117.0 / 255.0, 178.0 / 255.0)),
            Brand::Cursor | Brand::Copilot | Brand::Codex => None,
        }
    }

    /// The colour to draw with: the brand's, or white under Increase
    /// Contrast / for a black mark.
    pub fn tint(self, high_contrast: bool) -> (f64, f64, f64) {
        match self.color() {
            Some(c) if !high_contrast => c,
            _ => (1.0, 1.0, 1.0),
        }
    }

    /// The icon name standing for the mark (`Activity::icon`); each app's
    /// icon lookup draws [`Brand::from_token`] names as the vector mark.
    pub const fn token(self) -> &'static str {
        match self {
            Brand::Claude => "brand:claude",
            Brand::Gemini => "brand:gemini",
            Brand::Cursor => "brand:cursor",
            Brand::Copilot => "brand:copilot",
            Brand::Codex => "brand:codex",
        }
    }

    pub fn from_token(name: &str) -> Option<Brand> {
        Brand::ALL.into_iter().find(|b| b.token() == name)
    }

    /// The mark's segments in the 24 × 24 view box (y down).
    pub fn segments(self) -> Vec<Seg> {
        parse(self.path())
    }
}

/// One absolute path segment (view-box units, y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    /// Control 1, control 2, end.
    Cubic(f64, f64, f64, f64, f64, f64),
    /// Control, end.
    Quad(f64, f64, f64, f64),
    Close,
}

/// Tokenizer over compact SVG path data ("-.079-.1275", "1.5.5", flags "01").
struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n' | b'\t' | b'\r') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }

    fn at_number(&mut self) -> bool {
        self.skip();
        self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && self.i > start {
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }

    /// An arc flag: a single `0` / `1`.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Parse SVG path data into absolute segments. Unknown input ends the path
/// (what was parsed so far is kept).
pub fn parse(d: &str) -> Vec<Seg> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut out = Vec::new();
    let (mut x, mut y) = (0.0, 0.0);
    let (mut sx, mut sy) = (0.0, 0.0);
    // Last control point of a cubic / quad, for S / T.
    let mut last_c: Option<(f64, f64)> = None;
    let mut last_q: Option<(f64, f64)> = None;
    let mut cmd = 0u8;
    loop {
        if let Some(c) = lx.command() {
            cmd = c;
        } else if !lx.at_number() || cmd == 0 {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let step = match cmd.to_ascii_uppercase() {
            b'M' => (|| {
                let (px, py) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Move(px, py));
                (x, y, sx, sy) = (px, py, px, py);
                // Further pairs are line-tos.
                cmd = if rel { b'l' } else { b'L' };
                Some(())
            })(),
            b'L' => (|| {
                let (px, py) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Line(px, py));
                (x, y) = (px, py);
                Some(())
            })(),
            b'H' => (|| {
                x = lx.number()? + ox;
                out.push(Seg::Line(x, y));
                Some(())
            })(),
            b'V' => (|| {
                y = lx.number()? + oy;
                out.push(Seg::Line(x, y));
                Some(())
            })(),
            b'C' => (|| {
                let v = [lx.number()? + ox, lx.number()? + oy, lx.number()? + ox, lx.number()? + oy, lx.number()? + ox, lx.number()? + oy];
                out.push(Seg::Cubic(v[0], v[1], v[2], v[3], v[4], v[5]));
                last_c = Some((v[2], v[3]));
                (x, y) = (v[4], v[5]);
                Some(())
            })(),
            b'S' => (|| {
                let (c1x, c1y) = last_c.map_or((x, y), |(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                let v = [lx.number()? + ox, lx.number()? + oy, lx.number()? + ox, lx.number()? + oy];
                out.push(Seg::Cubic(c1x, c1y, v[0], v[1], v[2], v[3]));
                last_c = Some((v[0], v[1]));
                (x, y) = (v[2], v[3]);
                Some(())
            })(),
            b'Q' => (|| {
                let v = [lx.number()? + ox, lx.number()? + oy, lx.number()? + ox, lx.number()? + oy];
                out.push(Seg::Quad(v[0], v[1], v[2], v[3]));
                last_q = Some((v[0], v[1]));
                (x, y) = (v[2], v[3]);
                Some(())
            })(),
            b'T' => (|| {
                let (cx, cy) = last_q.map_or((x, y), |(qx, qy)| (2.0 * x - qx, 2.0 * y - qy));
                let (px, py) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Quad(cx, cy, px, py));
                last_q = Some((cx, cy));
                (x, y) = (px, py);
                Some(())
            })(),
            b'A' => (|| {
                let (rx, ry, rot) = (lx.number()?, lx.number()?, lx.number()?);
                let (large, sweep) = (lx.flag()?, lx.flag()?);
                let (px, py) = (lx.number()? + ox, lx.number()? + oy);
                arc(&mut out, (x, y), (rx, ry), rot, large, sweep, (px, py));
                (x, y) = (px, py);
                Some(())
            })(),
            b'Z' => {
                out.push(Seg::Close);
                (x, y) = (sx, sy);
                Some(())
            }
            _ => None,
        };
        if step.is_none() {
            break;
        }
        let up = cmd.to_ascii_uppercase();
        if !matches!(up, b'C' | b'S') {
            last_c = None;
        }
        if !matches!(up, b'Q' | b'T') {
            last_q = None;
        }
    }
    out
}

/// An SVG elliptical arc as cubics (endpoint → centre parameterisation, SVG 1.1 F.6.5).
fn arc(out: &mut Vec<Seg>, p0: (f64, f64), r: (f64, f64), rot_deg: f64, large: bool, sweep: bool, p1: (f64, f64)) {
    let (mut rx, mut ry) = (r.0.abs(), r.1.abs());
    if rx == 0.0 || ry == 0.0 || p0 == p1 {
        out.push(Seg::Line(p1.0, p1.1));
        return;
    }
    let phi = rot_deg.to_radians();
    let (sin, cos) = phi.sin_cos();
    let dx = (p0.0 - p1.0) / 2.0;
    let dy = (p0.1 - p1.1) / 2.0;
    let x1 = cos * dx + sin * dy;
    let y1 = -sin * dx + cos * dy;
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut co = (num / den).max(0.0).sqrt();
    if large == sweep {
        co = -co;
    }
    let cx1 = co * rx * y1 / ry;
    let cy1 = -co * ry * x1 / rx;
    let cx = cos * cx1 - sin * cy1 + (p0.0 + p1.0) / 2.0;
    let cy = sin * cx1 + cos * cy1 + (p0.1 + p1.1) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = angle(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut dt = angle((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    let n = (dt.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dt / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |t: f64| {
        let (s, c) = t.sin_cos();
        (cx + rx * c * cos - ry * s * sin, cy + rx * c * sin + ry * s * cos)
    };
    let deriv = |t: f64| {
        let (s, c) = t.sin_cos();
        (-rx * s * cos - ry * c * sin, -rx * s * sin + ry * c * cos)
    };
    let mut t = t1;
    for i in 0..n {
        let t2 = t + step;
        let (a, b) = (point(t), point(t2));
        let (da, db) = (deriv(t), deriv(t2));
        let end = if i + 1 == n { p1 } else { b };
        out.push(Seg::Cubic(a.0 + k * da.0, a.1 + k * da.1, b.0 - k * db.0, b.1 - k * db.1, end.0, end.1));
        t = t2;
    }
}

/// Bounds of the segments' points (controls included): (min x, min y, max x, max y).
pub fn bounds(segs: &[Seg]) -> (f64, f64, f64, f64) {
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut add = |x: f64, y: f64| b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    for s in segs {
        match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => add(x, y),
            Seg::Cubic(a, b2, c, d, e, f) => {
                add(a, b2);
                add(c, d);
                add(e, f);
            }
            Seg::Quad(a, b2, c, d) => {
                add(a, b2);
                add(c, d);
            }
            Seg::Close => {}
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_numbers_and_relative_commands() {
        assert_eq!(parse("M1 2l3-4h.5v-.25z"), vec![Seg::Move(1.0, 2.0), Seg::Line(4.0, -2.0), Seg::Line(4.5, -2.0), Seg::Line(4.5, -2.25), Seg::Close]);
        // Repeated pairs after a move are line-tos; ".5.5" is two numbers.
        assert_eq!(parse("m1 1 .5.5"), vec![Seg::Move(1.0, 1.0), Seg::Line(1.5, 1.5)]);
        assert_eq!(parse("M0 0Q1 1 2 0t2 0"), vec![Seg::Move(0.0, 0.0), Seg::Quad(1.0, 1.0, 2.0, 0.0), Seg::Quad(3.0, -1.0, 4.0, 0.0)]);
        assert_eq!(parse("M0 0C0 1 1 1 1 0s2-1 2 0").len(), 3);
        assert_eq!(parse("garbage"), vec![]);
    }

    #[test]
    fn a_half_circle_arc_ends_on_its_point() {
        let s = parse("M0 0A1 1 0 0 1 2 0");
        let last = *s.last().unwrap();
        let Seg::Cubic(_, _, _, _, x, y) = last else { panic!("{s:?}") };
        assert!((x - 2.0).abs() < 1e-9 && y.abs() < 1e-9);
        assert_eq!(s.len(), 3, "two quarter cubics after the move");
        let (_, miny, _, maxy) = bounds(&s);
        // Sweep 1 from (0,0) to (2,0) in y-down space bulges upward (negative y).
        assert!(miny < -0.9 && maxy <= 1e-9, "{miny} {maxy}");
        // Compact flags "01".
        assert_eq!(parse("M0 0a1 1 0 012 0").len(), 3);
    }

    #[test]
    fn every_mark_parses_inside_its_view_box() {
        for b in Brand::ALL {
            let s = b.segments();
            assert!(s.len() > 4, "{b:?}");
            assert!(matches!(s[0], Seg::Move(..)), "{b:?}");
            let (x0, y0, x1, y1) = bounds(&s);
            let m = 0.5; // arc controls may poke out a little
            assert!(x0 >= -m && y0 >= -m && x1 <= VIEW_BOX + m && y1 <= VIEW_BOX + m, "{b:?}: {x0} {y0} {x1} {y1}");
            assert!(x1 - x0 > 12.0 && y1 - y0 > 12.0, "{b:?} fills the box");
        }
    }

    #[test]
    fn brands_and_colours() {
        assert_eq!(Brand::of(Source::Claude), Some(Brand::Claude));
        assert_eq!(Brand::of(Source::Codex), Some(Brand::Codex));
        assert!(Brand::Codex.even_odd() && !Brand::Claude.even_odd());
        assert_eq!(Brand::of(Source::Script), None);
        assert_eq!(Brand::Claude.tint(false), (217.0 / 255.0, 119.0 / 255.0, 87.0 / 255.0));
        assert_eq!(Brand::Claude.tint(true), (1.0, 1.0, 1.0), "monochrome under Increase Contrast");
        assert_eq!(Brand::Cursor.tint(false), (1.0, 1.0, 1.0), "a black mark reads white on the island");
        for b in Brand::ALL {
            assert_eq!(Brand::from_token(b.token()), Some(b));
        }
        assert_eq!(Brand::from_token("sparkle"), None);
    }
}
