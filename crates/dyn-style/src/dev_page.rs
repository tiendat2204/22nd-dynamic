//! The island's Dev page: one glanceable list of what the developer
//! features already know, shared by both apps (model, wording, layout).
//!
//! Four sections, each shown only when it has rows:
//!
//! 1. **Agents**: Claude / Codex / … sessions the agent board reported
//!    (working, waiting for you, done), the project and how long it has been
//!    in that state. A waiting session takes the accent.
//! 2. **Running**: Rex blocks running a command, the program, its progress
//!    when the output peek found one, and the elapsed time.
//! 3. **Servers**: dev server ports opened in Rex blocks (`localhost:5173`
//!    over "vite · web") with an Open affordance; a remote host's port has none.
//! 4. **Recent**: the last few finished commands (memory only), a tick or a
//!    cross, the command, its duration, how long ago, and a failed one's
//!    first error when it was read.
//!
//! [`Board`] is fed from the events the apps already receive (nothing is
//! polled here); [`sections`] turns it into rows; [`layout`] places them on
//! the picker's row grid (26 pt round icon well, name over a secondary line,
//! a trailing value in monospaced digits) and fits the page to its rows up
//! to [`layout::MAX_H`], then scrolls.

use std::collections::VecDeque;

use dyn_core::agent::{AgentMsg, Phase, Source};
use dyn_core::dev::{format_duration, CommandEvent};
use dyn_core::peek::Progress;
use dyn_core::rex::RunningBlock;
use dyn_core::rex_ports::PortCard;

use crate::status::Status;

/// The Dev tab's glyph (Phosphor `code`, `phosphor::Icon::CodeBold`).
pub const TAB_ICON: &str = "chevron.left.forwardslash.chevron.right";

/// Sessions, blocks, ports and finished commands kept (oldest go first).
pub const MAX_AGENTS: usize = 6;
pub const MAX_RUNNING: usize = 6;
pub const MAX_PORTS: usize = 6;
pub const MAX_RECENT: usize = 5;
/// A finished command shorter than this is not listed (`ls`, `cd`…), when
/// its duration is known.
pub const RECENT_MIN_MS: u64 = 2_000;
/// Longest first-error line kept, characters.
pub const ERROR_MAX: usize = 120;

/// i18n keys.
pub const TAB_KEY: &str = "dev.page.tab";
pub const SECTION_KEYS: [&str; 4] = ["dev.page.agents", "dev.page.running", "dev.page.ports", "dev.page.recent"];
pub const EMPTY_KEY: &str = "dev.page.empty";
pub const HINT_KEY: &str = "dev.page.hint";
pub const NOW_KEY: &str = "dev.page.now";
pub const AGO_M_KEY: &str = "dev.page.ago_m";
pub const AGO_H_KEY: &str = "dev.page.ago_h";
pub const OPEN_KEY: &str = "dev.ports.open";
pub const WAITING_BADGE_KEY: &str = "dev.page.badge";

const DOT: &str = " \u{00B7} ";

/// Where an agent session stands on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Working,
    Waiting,
    Done,
    Failed,
}

impl AgentState {
    /// The state a message moves a session to; `None`: the session ends
    /// (or the message is not a session's: scripts, withdrawn asks).
    fn of(phase: Phase) -> Option<Option<AgentState>> {
        Some(match phase {
            Phase::Started | Phase::Working => Some(AgentState::Working),
            Phase::Waiting | Phase::Ask => Some(AgentState::Waiting),
            Phase::Done => Some(AgentState::Done),
            Phase::Error => Some(AgentState::Failed),
            Phase::Ended => None,
            // A withdrawn ask / a script's message says nothing new.
            Phase::Withdrawn | Phase::Info => return None,
        })
    }

    pub const fn status(self) -> Status {
        match self {
            AgentState::Working => Status::Working,
            AgentState::Waiting => Status::Blocked,
            AgentState::Done => Status::Done,
            AgentState::Failed => Status::Error,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentSession {
    /// `agent::session_key`.
    pub key: u64,
    pub source: Source,
    pub project: String,
    pub state: AgentState,
    /// When it entered `state` (seconds, the app's clock).
    pub since: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunningRow {
    pub session_id: String,
    pub block_id: String,
    pub label: String,
    pub command: String,
    /// First seen running this command.
    pub since: f64,
    pub progress: Option<Progress>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortRow {
    pub card: PortCard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecentRow {
    /// Stable id ([`Board::command_done`]), to attach the first error later.
    pub id: u64,
    /// The short command (`cargo build`).
    pub command: String,
    pub exit: Option<i32>,
    pub duration_ms: Option<u64>,
    /// Where it ran (Rex block name, terminal name).
    pub place: Option<String>,
    /// When it finished.
    pub at: f64,
    pub error: Option<String>,
    /// The app's click action, as on its card.
    pub click: Option<String>,
}

/// What the Dev page lists. Every `on_…` / `set_…` returns whether
/// anything shown changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub agents: Vec<AgentSession>,
    pub running: Vec<RunningRow>,
    pub ports: Vec<PortRow>,
    /// Newest first.
    pub recent: VecDeque<RecentRow>,
    next_id: u64,
}

impl Board {
    /// An agent message (after the agent board took it).
    pub fn on_agent(&mut self, msg: &AgentMsg, now: f64) -> bool {
        if msg.source == Source::Script || msg.session.is_empty() {
            return false;
        }
        let Some(state) = AgentState::of(msg.phase) else { return false };
        let key = dyn_core::agent::session_key(msg.source, &msg.session);
        let at = self.agents.iter().position(|a| a.key == key);
        match (state, at) {
            (None, Some(i)) => {
                self.agents.remove(i);
                true
            }
            (None, None) => false,
            (Some(state), Some(i)) => {
                let a = &mut self.agents[i];
                let project = if msg.project.is_empty() { a.project.clone() } else { msg.project.clone() };
                if a.state == state && a.project == project {
                    return false;
                }
                if a.state != state {
                    a.since = now;
                }
                a.state = state;
                a.project = project;
                true
            }
            (Some(state), None) => {
                if self.agents.len() >= MAX_AGENTS {
                    // Room for the new one: a finished session goes first, else the oldest.
                    let drop = self.agents.iter().position(|a| matches!(a.state, AgentState::Done | AgentState::Failed)).unwrap_or(0);
                    self.agents.remove(drop);
                }
                self.agents.push(AgentSession { key, source: msg.source, project: msg.project.clone(), state, since: now });
                true
            }
        }
    }

    /// Session `key`'s request was answered on the island (and none of its
    /// requests still waits): it is working again.
    pub fn answered(&mut self, key: u64, now: f64) -> bool {
        match self.agents.iter_mut().find(|a| a.key == key && a.state == AgentState::Waiting) {
            Some(a) => {
                a.state = AgentState::Working;
                a.since = now;
                true
            }
            None => false,
        }
    }

    /// Agents turned off: every session goes.
    pub fn clear_agents(&mut self) -> bool {
        let had = !self.agents.is_empty();
        self.agents.clear();
        had
    }

    /// The Rex blocks running now (`DevEvent::RexRunning`, ignored commands
    /// left out by the caller). A block keeps its start time while it runs
    /// the same command.
    pub fn set_running(&mut self, blocks: &[RunningBlock], now: f64) -> bool {
        let next: Vec<RunningRow> = blocks
            .iter()
            .take(MAX_RUNNING)
            .map(|b| {
                let old = self.running.iter().find(|r| r.block_id == b.block_id && r.command == b.command);
                RunningRow {
                    session_id: b.session_id.clone(),
                    block_id: b.block_id.clone(),
                    label: b.label.clone(),
                    command: b.command.clone(),
                    since: old.map_or(now, |o| o.since),
                    progress: old.and_then(|o| o.progress.clone()),
                }
            })
            .collect();
        if next == self.running {
            return false;
        }
        self.running = next;
        true
    }

    /// The output peek's progress for a block (`None`: none found).
    pub fn set_progress(&mut self, block_id: &str, progress: Option<Progress>) -> bool {
        let Some(r) = self.running.iter_mut().find(|r| r.block_id == block_id) else { return false };
        if r.progress == progress {
            return false;
        }
        r.progress = progress;
        true
    }

    pub fn port_opened(&mut self, card: PortCard) -> bool {
        if self.ports.iter().any(|p| p.card.block_id == card.block_id && p.card.port == card.port && p.card.host == card.host) {
            return false;
        }
        if self.ports.len() >= MAX_PORTS {
            self.ports.remove(0);
        }
        self.ports.push(PortRow { card });
        true
    }

    pub fn port_closed(&mut self, block_id: &str, port: u16) -> bool {
        let before = self.ports.len();
        self.ports.retain(|p| !(p.card.block_id == block_id && p.card.port == port));
        self.ports.len() != before
    }

    pub fn clear_ports(&mut self) -> bool {
        let had = !self.ports.is_empty();
        self.ports.clear();
        had
    }

    /// Rex quit / turned off: its running blocks and ports go (finished
    /// commands stay: they happened).
    pub fn clear_rex(&mut self) -> bool {
        let had = !self.running.is_empty() || !self.ports.is_empty();
        self.running.clear();
        self.ports.clear();
        had
    }

    /// A finished command (admitted and merged, `ev.name` already short).
    /// Returns its row's id, or `None` when it is too short to list.
    pub fn command_done(&mut self, ev: &CommandEvent, click: Option<String>, now: f64) -> Option<u64> {
        if ev.duration_ms.is_some_and(|ms| ms < RECENT_MIN_MS) {
            return None;
        }
        self.next_id += 1;
        let id = self.next_id;
        let place = crate::dev::context_of(ev).filter(|p| !p.is_empty());
        // A Rex report and the shell's for the same block are merged before
        // this; drop an older row of the very same command and place.
        self.recent.retain(|r| !(r.command == ev.short_name() && r.place == place && now - r.at < 2.0));
        self.recent.push_front(RecentRow {
            id,
            command: ev.short_name(),
            exit: ev.exit,
            duration_ms: ev.duration_ms,
            place,
            at: now,
            error: None,
            click,
        });
        self.recent.truncate(MAX_RECENT);
        Some(id)
    }

    /// The first error read for a finished command (and the click that
    /// opens its file, if any).
    pub fn set_error(&mut self, id: u64, line: &str, click: Option<String>) -> bool {
        let Some(r) = self.recent.iter_mut().find(|r| r.id == id) else { return false };
        let line = dyn_core::dev::ellipsize(line.trim(), ERROR_MAX);
        if line.is_empty() {
            return false;
        }
        r.error = Some(line);
        if click.is_some() {
            r.click = click;
        }
        true
    }

    /// Some agent waits for the user: the tab's badge dot.
    pub fn waiting(&self) -> bool {
        self.agents.iter().any(|a| a.state == AgentState::Waiting)
    }

    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.running.is_empty() && self.ports.is_empty() && self.recent.is_empty()
    }

    /// Rows whose text depends on the clock (elapsed, time ago): the page
    /// re-reads it once a second, only while it is on screen.
    pub fn ticking(&self) -> bool {
        !self.agents.is_empty() || !self.running.is_empty() || !self.recent.is_empty()
    }

    /// Rows per section, in section order ([`layout::content_height`]).
    pub fn counts(&self) -> [usize; 4] {
        [self.agents.len(), self.running.len(), self.ports.len(), self.recent.len()]
    }
}

// ---------------------------------------------------------------- rows

/// What a row's click does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Click {
    /// Focus a Rex block (the app builds its own action, as for cards).
    Focus { session_id: String, block_id: String },
    /// An action string the app gave (a finished command's card click).
    Action(String),
}

/// The icon well's fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Well {
    /// The quiet grey well (`look::picker_tones().well`), glyph Primary.
    Plain,
    /// The accent (waiting for you), white glyph.
    Accent,
    /// The grey well with the glyph in this status's tint (✓ green, ✕ red).
    Status(Status),
    /// The tool's logo fills the well in its own colour.
    Logo,
}

/// One row: icon well, title over a secondary line, a trailing value.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// SF Symbol name or a mark token (`logo:vite`, `brand:claude`).
    pub glyph: String,
    pub well: Well,
    pub title: String,
    pub title_mono: bool,
    pub detail: String,
    pub detail_mono: bool,
    /// Right-aligned value in monospaced digits ("3:12", "1m 23s").
    pub trail: String,
    /// The trailing column is an "Open" capsule (a port on this machine).
    pub open: Option<u16>,
    /// Thin progress bar under the text (0..=1).
    pub progress: Option<f32>,
    /// Waiting for you: the row's soft accent background.
    pub highlight: bool,
    pub click: Option<Click>,
    /// What VoiceOver / Narrator reads for the row.
    pub speech: String,
}

/// A section: its caption key and rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub key: &'static str,
    pub rows: Vec<Row>,
}

/// `0:42`, `12:04`, `1:02:03`: a running clock in tabular digits.
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "just now", "4m ago", "2h ago" (`{n}` filled).
pub fn ago<'a>(secs: f64, t: &impl Fn(&'static str) -> &'a str) -> String {
    let s = secs.max(0.0) as u64;
    if s < 60 {
        t(NOW_KEY).to_string()
    } else if s < 3600 {
        t(AGO_M_KEY).replace("{n}", &(s / 60).to_string())
    } else {
        t(AGO_H_KEY).replace("{n}", &(s / 3600).to_string())
    }
}

fn join(parts: &[&str]) -> String {
    parts.iter().copied().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(DOT)
}

/// The page's sections at `now`, empty ones left out. `logos`: Studio's
/// "Show brand logos" (marks in the wells, else glyphs); `t` translates.
pub fn sections<'a>(b: &Board, now: f64, logos: bool, t: impl Fn(&'static str) -> &'a str) -> Vec<Section> {
    let mut out = Vec::new();
    // Agents: waiting first (what needs you), then working, then finished.
    let mut agents: Vec<&AgentSession> = b.agents.iter().collect();
    agents.sort_by_key(|a| (a.state.status().priority(), -(a.since * 1000.0) as i64));
    let rows: Vec<Row> = agents
        .iter()
        .map(|a| {
            let msg = AgentMsg { source: a.source, phase: match a.state {
                AgentState::Working => Phase::Working,
                AgentState::Waiting => Phase::Waiting,
                AgentState::Done => Phase::Done,
                AgentState::Failed => Phase::Error,
            }, ..Default::default() };
            let waiting = a.state == AgentState::Waiting;
            // Mark (or the agent's glyph) while working / waiting; the
            // status glyph once finished.
            let glyph = match a.state {
                AgentState::Working | AgentState::Waiting => crate::brand::Brand::of(a.source)
                    .filter(|_| logos && !waiting)
                    .map_or_else(|| crate::agent::icon(a.source).to_string(), |m| m.token().to_string()),
                _ => crate::agent::glyph(&msg, logos).to_string(),
            };
            let well = match a.state {
                AgentState::Waiting => Well::Accent,
                AgentState::Working if glyph.starts_with("brand:") => Well::Logo,
                AgentState::Working => Well::Plain,
                s => Well::Status(s.status()),
            };
            let project = crate::agent::project_label(&a.project);
            let title = if project.is_empty() { a.source.name().to_string() } else { project };
            let state = match a.state {
                AgentState::Waiting => t(crate::agent::WAITING_KEY),
                s => t(s.status().key()),
            };
            let detail = join(&[a.source.name(), state]);
            let (trail, speech_time) = match a.state {
                AgentState::Working | AgentState::Waiting => (clock(now - a.since), clock(now - a.since)),
                _ => (String::new(), ago(now - a.since, &t)),
            };
            let detail = if trail.is_empty() { join(&[&detail, &speech_time]) } else { detail };
            let speech = join(&[&title, &detail, &trail]).replace(DOT, ", ");
            Row { glyph, well, title, title_mono: false, detail, detail_mono: false, trail, open: None, progress: None, highlight: waiting, click: None, speech }
        })
        .collect();
    if !rows.is_empty() {
        out.push(Section { key: SECTION_KEYS[0], rows });
    }

    let rows: Vec<Row> = b
        .running
        .iter()
        .map(|r| {
            let title = match r.command.trim() {
                "" => t(crate::dev::COMMAND_KEY).to_string(),
                c => dyn_core::dev::ellipsize(c, dyn_core::dev::NAME_MAX),
            };
            let logo = crate::logo::for_program(&r.command).filter(|_| logos);
            let progress = r.progress.as_ref();
            let detail = join(&[&r.label, progress.map_or("", |p| p.label.as_str())]);
            let trail = clock(now - r.since);
            let speech = join(&[&title, t(Status::Working.key()), &detail, &trail]).replace(DOT, ", ");
            Row {
                glyph: logo.map_or_else(|| crate::dev::FINISHED_ICON.to_string(), |l| l.token()),
                well: if logo.is_some() { Well::Logo } else { Well::Plain },
                title,
                title_mono: true,
                detail: if detail.is_empty() { t(Status::Working.key()).to_string() } else { detail },
                detail_mono: false,
                trail,
                open: None,
                progress: progress.map(|p| p.fraction.clamp(0.0, 1.0)),
                highlight: false,
                click: Some(Click::Focus { session_id: r.session_id.clone(), block_id: r.block_id.clone() }),
                speech,
            }
        })
        .collect();
    if !rows.is_empty() {
        out.push(Section { key: SECTION_KEYS[1], rows });
    }

    let rows: Vec<Row> = b
        .ports
        .iter()
        .map(|p| {
            let c = &p.card;
            let logo = crate::logo::for_program(&c.program).filter(|_| logos);
            let title = c.title();
            let detail = c.subtitle();
            let open = c.openable().then_some(c.port);
            let speech = join(&[&title, &detail]).replace(DOT, ", ");
            Row {
                glyph: logo.map_or_else(|| "globe".to_string(), |l| l.token()),
                well: if logo.is_some() { Well::Logo } else { Well::Plain },
                title,
                title_mono: true,
                detail,
                detail_mono: false,
                trail: String::new(),
                open,
                progress: None,
                highlight: false,
                click: (!c.session_id.is_empty() && !c.block_id.is_empty())
                    .then(|| Click::Focus { session_id: c.session_id.clone(), block_id: c.block_id.clone() }),
                speech,
            }
        })
        .collect();
    if !rows.is_empty() {
        out.push(Section { key: SECTION_KEYS[2], rows });
    }

    let units = crate::dev::units(&t);
    let rows: Vec<Row> = b
        .recent
        .iter()
        .map(|r| {
            let status = match r.exit {
                Some(0) | None => Status::Done,
                Some(_) => Status::Error,
            };
            let glyph = match r.exit {
                Some(0) => "checkmark",
                Some(_) => "xmark",
                None => crate::dev::FINISHED_ICON,
            };
            let title = if r.command.is_empty() { t(crate::dev::COMMAND_KEY).to_string() } else { r.command.clone() };
            let when = ago(now - r.at, &t);
            let trail = r.duration_ms.map(|ms| format_duration(ms, units)).unwrap_or_default();
            let (detail, mono) = match &r.error {
                Some(e) => (e.clone(), true),
                None => {
                    let state = match r.exit {
                        Some(0) | None => t(crate::dev::FINISHED_KEY).to_string(),
                        Some(code) => t(crate::dev::FAILED_KEY).replace("{n}", &code.to_string()),
                    };
                    (join(&[&state, &when, r.place.as_deref().unwrap_or("")]), false)
                }
            };
            let speech = join(&[&title, &detail, &trail, if mono { &when } else { "" }]).replace(DOT, ", ");
            Row {
                glyph: glyph.to_string(),
                well: if r.exit.is_some() { Well::Status(status) } else { Well::Plain },
                title,
                title_mono: true,
                detail,
                detail_mono: mono,
                trail,
                open: None,
                progress: None,
                highlight: false,
                click: r.click.clone().map(Click::Action),
                speech,
            }
        })
        .collect();
    if !rows.is_empty() {
        out.push(Section { key: SECTION_KEYS[3], rows });
    }
    out
}

// ---------------------------------------------------------------- layout

/// The page's geometry, in page coordinates (top-left origin, 0 = just under
/// the tab row), on the output picker's row grid (`layout::picker`).
pub mod layout {
    use crate::layout::{picker, Rect, CONTENT_INSET, EXPANDED};

    /// Room above the first caption.
    pub const TOP: f32 = 4.0;
    /// A section caption (11 pt caps, `text::CAPS`) and its line box.
    pub const CAPTION_H: f32 = 22.0;
    /// Caption baseline box inside its band.
    const CAPTION_TEXT_H: f32 = 14.0;
    /// Rows: the picker's.
    pub const ROW_H: f32 = picker::ROW_H;
    pub const ROW_PAD: f32 = picker::ROW_PAD;
    const ROW_X: f32 = CONTENT_INSET - ROW_PAD;
    /// Between sections.
    pub const SECTION_GAP: f32 = 4.0;
    /// Under the last row.
    pub const BOTTOM: f32 = 8.0;
    /// Shortest page (the empty state; clear of the island's bottom corners).
    pub const MIN_H: f32 = crate::layout::page_heights::NOT_PLAYING;
    /// Tallest page; more rows scroll (the picker's tallest page).
    pub const MAX_H: f32 = 272.0;
    /// Trailing column (duration, clock) and the Open capsule.
    pub const TRAIL_W: f32 = 56.0;
    pub const OPEN_W: f32 = 52.0;
    pub const OPEN_H: f32 = 22.0;
    /// The short progress bar under a running row's clock.
    pub const BAR_H: f32 = 3.0;

    /// One placed thing, in content coordinates (before scrolling).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Item {
        /// Section `s`'s caption.
        Caption { s: usize, rect: Rect },
        /// Row `r` of section `s`.
        Row { s: usize, r: usize, rect: Rect },
    }

    impl Item {
        pub fn rect(&self) -> Rect {
            match *self {
                Item::Caption { rect, .. } | Item::Row { rect, .. } => rect,
            }
        }
    }

    /// Everything placed top-down for sections with `counts` rows (empty
    /// sections take no room).
    pub fn items(counts: &[usize]) -> Vec<Item> {
        let mut y = TOP;
        let mut out = Vec::new();
        let mut first = true;
        for (s, &n) in counts.iter().enumerate() {
            if n == 0 {
                continue;
            }
            if !first {
                y += SECTION_GAP;
            }
            first = false;
            out.push(Item::Caption { s, rect: Rect::new(CONTENT_INSET, y + CAPTION_H - CAPTION_TEXT_H - 2.0, EXPANDED.0 - 2.0 * CONTENT_INSET, CAPTION_TEXT_H) });
            y += CAPTION_H;
            for r in 0..n {
                out.push(Item::Row { s, r, rect: Rect::new(ROW_X, y, EXPANDED.0 - 2.0 * ROW_X, ROW_H) });
                y += ROW_H;
            }
        }
        out
    }

    /// The content's full height (all rows).
    pub fn full_height(counts: &[usize]) -> f32 {
        match items(counts).last() {
            Some(i) => i.rect().bottom() + BOTTOM,
            None => 0.0,
        }
    }

    /// The page's height under the tab row: the content, at least
    /// [`MIN_H`], at most [`MAX_H`].
    pub fn content_height(counts: &[usize]) -> f32 {
        full_height(counts).clamp(MIN_H, MAX_H)
    }

    /// Furthest the content scrolls (points).
    pub fn max_scroll(counts: &[usize]) -> f32 {
        (full_height(counts) - content_height(counts)).max(0.0)
    }

    /// The scroll after `steps` wheel steps (+ = down), a row each, clamped.
    pub fn scrolled(offset: f32, steps: i32, counts: &[usize]) -> f32 {
        (offset + steps as f32 * ROW_H).clamp(0.0, max_scroll(counts))
    }

    /// The parts of a row in `r`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RowParts {
        pub well: Rect,
        pub title: Rect,
        pub detail: Rect,
        pub trail: Rect,
        pub open: Rect,
        /// With a progress bar: the trailing value on the title's line …
        pub trail_top: Rect,
        /// … and the bar under it, on the secondary line (Rex's compact
        /// running row: clock over a short bar).
        pub bar: Rect,
    }

    /// The parts of row `r`: the well on the content inset, the text after
    /// it up to the trailing column (`trail`: there is a trailing value or
    /// an Open capsule), the bar in the trailing column.
    pub fn row_parts(r: Rect, trail: bool) -> RowParts {
        let well = picker::well(r);
        let x = picker::text_x(r);
        let right = r.right() - ROW_PAD;
        let text_right = if trail { right - TRAIL_W - 8.0 } else { right };
        let parts = picker::device_parts(Rect::new(r.x, r.y, text_right + ROW_PAD - r.x, r.h), true);
        let title = Rect::new(x, parts.name.y, text_right - x, parts.name.h);
        let detail = Rect::new(x, parts.detail.y, text_right - x, parts.detail.h);
        let trail_r = Rect::new(right - TRAIL_W, r.y + (r.h - 16.0) / 2.0, TRAIL_W, 16.0);
        let open = Rect::new(right - OPEN_W, r.y + (r.h - OPEN_H) / 2.0, OPEN_W, OPEN_H);
        let trail_top = Rect::new(trail_r.x, title.y, TRAIL_W, title.h);
        let bar = Rect::new(trail_r.x + 12.0, detail.y + (detail.h - BAR_H) / 2.0, TRAIL_W - 12.0, BAR_H);
        RowParts { well, title, detail, trail: trail_r, open, trail_top, bar }
    }

    /// The empty state: a line and a hint, centred in the page.
    pub fn empty(page_h: f32) -> (Rect, Rect) {
        let w = EXPANDED.0 - 2.0 * CONTENT_INSET;
        let block = 18.0 + 4.0 + 16.0;
        let top = ((page_h - block) / 2.0).max(TOP);
        (Rect::new(CONTENT_INSET, top, w, 18.0), Rect::new(CONTENT_INSET, top + 22.0, w, 16.0))
    }

    /// The item under a page point `p` (top-left page coordinates) with the
    /// content scrolled by `offset` in a page `page_h` tall.
    pub fn hit(counts: &[usize], offset: f32, page_h: f32, p: (f32, f32)) -> Option<(usize, usize)> {
        if p.1 < 0.0 || p.1 >= page_h {
            return None;
        }
        let y = p.1 + offset;
        items(counts).into_iter().find_map(|i| match i {
            Item::Row { s, r, rect } if p.0 >= rect.x && p.0 < rect.right() && y >= rect.y && y < rect.bottom() => Some((s, r)),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_core::dev::CommandSource;

    fn t(k: &'static str) -> &'static str {
        dyn_settings::i18n::t_in(dyn_settings::Language::En, k)
    }

    fn msg(session: &str, phase: Phase, project: &str) -> AgentMsg {
        AgentMsg { source: Source::Claude, session: session.into(), phase, project: project.into(), ..Default::default() }
    }

    fn rex_done(name: &str, exit: Option<i32>, ms: u64) -> CommandEvent {
        CommandEvent {
            name: name.into(),
            exit,
            duration_ms: Some(ms),
            source: CommandSource::Rex { session_id: "s".into(), block_id: "b".into(), label: "api".into() },
        }
    }

    #[test]
    fn agent_sessions_follow_their_phases() {
        let mut b = Board::default();
        assert!(b.on_agent(&msg("1", Phase::Working, "web"), 0.0));
        assert!(!b.on_agent(&msg("1", Phase::Working, "web"), 5.0), "same state: no change");
        assert_eq!(b.agents[0].since, 0.0);
        assert!(b.on_agent(&msg("1", Phase::Ask, ""), 10.0));
        assert_eq!(b.agents[0].state, AgentState::Waiting);
        assert_eq!(b.agents[0].project, "web", "an empty project keeps the known one");
        assert_eq!(b.agents[0].since, 10.0);
        assert!(b.waiting());
        assert!(!b.on_agent(&msg("1", Phase::Withdrawn, ""), 11.0));
        assert!(b.on_agent(&msg("1", Phase::Done, ""), 12.0));
        assert!(!b.waiting());
        assert!(b.on_agent(&msg("1", Phase::Ended, ""), 13.0));
        assert!(b.agents.is_empty());
        let script = AgentMsg { source: Source::Script, session: "x".into(), phase: Phase::Info, ..Default::default() };
        assert!(!b.on_agent(&script, 0.0));
    }

    #[test]
    fn an_answer_on_the_island_ends_waiting() {
        let mut b = Board::default();
        b.on_agent(&msg("1", Phase::Ask, "web"), 0.0);
        assert!(b.waiting());
        let key = b.agents[0].key;
        assert!(b.answered(key, 3.0));
        assert_eq!(b.agents[0].state, AgentState::Working);
        assert!(!b.waiting());
        assert!(!b.answered(key, 4.0), "not waiting: no change");
    }

    #[test]
    fn a_full_agent_list_drops_a_finished_session_first() {
        let mut b = Board::default();
        for i in 0..MAX_AGENTS {
            b.on_agent(&msg(&i.to_string(), if i == 3 { Phase::Done } else { Phase::Working }, "p"), i as f64);
        }
        b.on_agent(&msg("new", Phase::Working, "p"), 99.0);
        assert_eq!(b.agents.len(), MAX_AGENTS);
        assert!(b.agents.iter().all(|a| a.state == AgentState::Working));
    }

    #[test]
    fn running_blocks_keep_their_start_and_progress() {
        let mut b = Board::default();
        let blk = |cmd: &str| RunningBlock { session_id: "s".into(), block_id: "b".into(), label: "api".into(), command: cmd.into() };
        assert!(b.set_running(&[blk("cargo")], 1.0));
        assert!(b.set_progress("b", Some(Progress { fraction: 0.5, label: "1/2".into() })));
        assert!(!b.set_running(&[blk("cargo")], 9.0));
        assert_eq!(b.running[0].since, 1.0);
        assert!(b.running[0].progress.is_some());
        assert!(b.set_running(&[blk("npm")], 10.0), "a new command restarts the clock");
        assert_eq!(b.running[0].since, 10.0);
        assert!(b.running[0].progress.is_none());
        assert!(b.set_running(&[], 11.0));
        assert!(!b.set_progress("b", None));
    }

    #[test]
    fn ports_open_once_and_close() {
        let mut b = Board::default();
        let card = PortCard { session_id: "s".into(), block_id: "b".into(), port: 5173, program: "vite".into(), label: "web".into(), host: None };
        assert!(b.port_opened(card.clone()));
        assert!(!b.port_opened(card));
        assert!(b.port_closed("b", 5173));
        assert!(!b.port_closed("b", 5173));
    }

    #[test]
    fn recent_commands_keep_the_newest_few_and_skip_short_ones() {
        let mut b = Board::default();
        assert_eq!(b.command_done(&rex_done("ls", Some(0), 40), None, 0.0), None);
        for i in 0..7 {
            b.command_done(&rex_done(&format!("cmd{i}"), Some(0), 5_000), None, f64::from(i) * 10.0);
        }
        assert_eq!(b.recent.len(), MAX_RECENT);
        assert_eq!(b.recent[0].command, "cmd6");
        let id = b.command_done(&rex_done("cargo build", Some(101), 48_000), Some("dev-open:1".into()), 100.0).unwrap();
        assert!(b.set_error(id, "error[E0308]: mismatched types", None));
        assert_eq!(b.recent[0].error.as_deref(), Some("error[E0308]: mismatched types"));
        assert_eq!(b.recent[0].click.as_deref(), Some("dev-open:1"));
        assert!(!b.set_error(9999, "x", None));
    }

    #[test]
    fn clocks_and_ages_read_short() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(42.9), "0:42");
        assert_eq!(clock(724.0), "12:04");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(ago(5.0, &t), "just now");
        assert_eq!(ago(250.0, &t), "4m ago");
        assert_eq!(ago(7300.0, &t), "2h ago");
    }

    #[test]
    fn sections_leave_out_empty_ones_and_put_waiting_agents_first() {
        let mut b = Board::default();
        assert!(sections(&b, 0.0, true, t).is_empty());
        b.on_agent(&msg("1", Phase::Working, "site"), 0.0);
        b.on_agent(&AgentMsg { source: Source::Codex, ..msg("2", Phase::Waiting, "api") }, 30.0);
        b.command_done(&rex_done("cargo test", Some(101), 83_000), None, 40.0);
        let s = sections(&b, 100.0, true, t);
        assert_eq!(s.iter().map(|s| s.key).collect::<Vec<_>>(), [SECTION_KEYS[0], SECTION_KEYS[3]]);
        let a = &s[0].rows;
        assert_eq!(a[0].title, "api");
        assert!(a[0].highlight);
        assert_eq!(a[0].well, Well::Accent);
        assert_eq!(a[0].trail, "1:10");
        assert_eq!(a[0].detail, "Codex · Waiting for you");
        assert_eq!(a[1].well, Well::Logo, "Claude's mark fills the well");
        let r = &s[1].rows[0];
        assert_eq!(r.glyph, "xmark");
        assert_eq!(r.well, Well::Status(Status::Error));
        assert_eq!(r.trail, "1m 23s");
        assert!(r.detail.contains("1m ago") && r.detail.contains("api"), "{}", r.detail);
        assert!(r.speech.contains("cargo test"));
    }

    #[test]
    fn port_rows_open_only_on_this_machine() {
        let mut b = Board::default();
        let card = |host: Option<&str>, port| PortCard { session_id: "s".into(), block_id: "b".into(), port, program: "vite".into(), label: "web".into(), host: host.map(Into::into) };
        b.port_opened(card(None, 5173));
        b.port_opened(card(Some("studio"), 3000));
        let s = sections(&b, 0.0, true, t);
        assert_eq!(s[0].rows[0].title, "localhost:5173");
        assert_eq!(s[0].rows[0].open, Some(5173));
        assert_eq!(s[0].rows[1].title, "studio:3000");
        assert_eq!(s[0].rows[1].open, None);
        assert!(s[0].rows[0].glyph.starts_with("logo:"));
    }

    #[test]
    fn layout_fits_the_rows_then_scrolls() {
        assert_eq!(layout::content_height(&[0, 0, 0, 0]), layout::MIN_H);
        let one = layout::content_height(&[1, 0, 0, 0]);
        assert_eq!(one, layout::MIN_H, "one row is shorter than the shortest page");
        let some = [2, 1, 1, 0];
        let h = layout::full_height(&some);
        assert_eq!(h, layout::TOP + 3.0 * layout::CAPTION_H + 4.0 * layout::ROW_H + 2.0 * layout::SECTION_GAP + layout::BOTTOM);
        assert_eq!(layout::content_height(&some), h.clamp(layout::MIN_H, layout::MAX_H));
        let many = [6, 6, 6, 5];
        assert_eq!(layout::content_height(&many), layout::MAX_H);
        let max = layout::max_scroll(&many);
        assert!(max > 0.0);
        assert_eq!(layout::scrolled(0.0, -3, &many), 0.0);
        assert_eq!(layout::scrolled(0.0, 1000, &many), max);
        // Hits follow the scroll.
        let items = layout::items(&many);
        let Some(layout::Item::Row { rect, .. }) = items.iter().find(|i| matches!(i, layout::Item::Row { s: 1, r: 0, .. })) else { panic!() };
        let p = (rect.x + 10.0, rect.y + 5.0 - 30.0);
        assert_eq!(layout::hit(&many, 30.0, layout::MAX_H, p), Some((1, 0)));
        assert_eq!(layout::hit(&many, 30.0, layout::MAX_H, (p.0, -1.0)), None);
    }

    #[test]
    fn row_parts_sit_on_the_picker_grid() {
        let r = crate::layout::Rect::new(14.0, 30.0, 392.0, layout::ROW_H);
        let p = layout::row_parts(r, true);
        assert_eq!(p.well.w, crate::layout::picker::WELL);
        assert_eq!(p.well.x, crate::layout::CONTENT_INSET);
        assert!(p.title.right() < p.trail.x);
        assert_eq!(p.trail.right(), r.right() - layout::ROW_PAD);
        assert!(p.title.y < p.detail.y);
        assert!(p.bar.bottom() <= r.bottom() && p.bar.y > p.trail_top.bottom());
        assert_eq!(p.bar.right(), p.trail.right());
        assert_eq!(layout::row_parts(r, false).title.right(), r.right() - layout::ROW_PAD);
    }
}
