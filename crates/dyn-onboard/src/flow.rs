//! The first-run setup: four steps, each skippable.
//!
//! ```text
//! Welcome ─next─▶ Permissions ─next─▶ Layout ─next─▶ Done ─next─▶ (finished)
//!         ◀─back─             ◀─back─        ◀─back─
//! any step ─skip─▶ (finished)
//! ```
//!
//! Permissions are explained before anything asks: on the first run the
//! settings whose switch makes the system ask ([`defer`]) start off, and only
//! a permission row's button turns its setting on ([`grant`]).

use dyn_settings::{Config, GlassPreset};

/// Which app the setup runs in (the permissions differ).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
}

impl Platform {
    pub const fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Mac
        }
    }
}

/// One step of the setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Welcome,
    Permissions,
    Layout,
    Done,
}

impl Step {
    pub const ALL: [Step; 4] = [Self::Welcome, Self::Permissions, Self::Layout, Self::Done];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Step {
        Self::ALL[i.min(Self::ALL.len() - 1)]
    }

    /// i18n key of the step's title.
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Welcome => "onboard.title.welcome",
            Self::Permissions => "onboard.title.permissions",
            Self::Layout => "onboard.title.layout",
            Self::Done => "onboard.title.done",
        }
    }

    /// i18n key of the step's explanation.
    pub fn body_key(self) -> &'static str {
        match self {
            Self::Welcome => "onboard.body.welcome",
            Self::Permissions => "onboard.body.permissions",
            Self::Layout => "onboard.body.layout",
            Self::Done => "onboard.body.done",
        }
    }

    /// i18n key of "Step n of 4".
    pub fn progress_key(self) -> &'static str {
        match self {
            Self::Welcome => "onboard.step.1",
            Self::Permissions => "onboard.step.2",
            Self::Layout => "onboard.step.3",
            Self::Done => "onboard.step.4",
        }
    }

    /// i18n key of the forward button ("Continue", "Done" on the last step).
    pub fn next_key(self) -> &'static str {
        if self == Self::Done {
            "onboard.finish"
        } else {
            "onboard.next"
        }
    }
}

/// Where the setup is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    step: Step,
    finished: bool,
}

impl Flow {
    pub fn new() -> Flow {
        Flow::default()
    }

    pub fn step(&self) -> Step {
        self.step
    }

    /// Finished or skipped: the window closes, `welcome.onboarded` is set.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// The step has a Back button.
    pub fn can_back(&self) -> bool {
        self.step != Step::Welcome
    }

    /// Continue (on the last step: finish).
    pub fn next(&mut self) {
        match self.step {
            Step::Done => self.finished = true,
            s => self.step = Step::from_index(s.index() + 1),
        }
    }

    pub fn back(&mut self) {
        self.step = Step::from_index(self.step.index().saturating_sub(1));
    }

    /// Skip the rest: nothing more is asked.
    pub fn skip(&mut self) {
        self.finished = true;
    }

    /// Start over (Studio › About › Welcome tour).
    pub fn restart(&mut self) {
        *self = Flow::new();
    }

    /// Named actions (`onboard-next`, `onboard-back`, `onboard-skip`);
    /// `false` for any other name.
    pub fn act(&mut self, name: &str) -> bool {
        match name {
            "onboard-next" => self.next(),
            "onboard-back" => self.back(),
            "onboard-skip" => self.skip(),
            _ => return false,
        }
        true
    }
}

/// A permission the setup explains before it is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// macOS: replacing the volume / brightness HUD needs Accessibility.
    Accessibility,
    /// macOS: switching to the playing browser tab sends Apple Events.
    Automation,
    /// The next meeting (EventKit / Windows appointments).
    Calendar,
    /// Windows: notification access for the island's banners.
    Notifications,
}

impl Permission {
    /// The permissions the setup lists on `p`.
    pub fn list(p: Platform) -> &'static [Permission] {
        match p {
            Platform::Mac => &[Self::Accessibility, Self::Automation, Self::Calendar],
            Platform::Windows => &[Self::Notifications, Self::Calendar],
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Accessibility => "onboard.perm.accessibility",
            Self::Automation => "onboard.perm.automation",
            Self::Calendar => "onboard.perm.calendar",
            Self::Notifications => "onboard.perm.notifications",
        }
    }

    /// Why it is needed (the line under the title).
    pub fn why_key(self) -> &'static str {
        match self {
            Self::Accessibility => "onboard.perm.accessibility.why",
            Self::Automation => "onboard.perm.automation.why",
            Self::Calendar => "onboard.perm.calendar.why",
            Self::Notifications => "onboard.perm.notifications.why",
        }
    }

    /// The row's button.
    pub fn button_key(self) -> &'static str {
        match self {
            Self::Accessibility | Self::Notifications => "onboard.perm.allow",
            Self::Automation => "onboard.perm.open_settings",
            Self::Calendar => "onboard.perm.turn_on",
        }
    }

    /// The host action the button sends.
    pub fn action(self) -> &'static str {
        match self {
            Self::Accessibility => "onboard-grant:accessibility",
            Self::Automation => "onboard-grant:automation",
            Self::Calendar => "onboard-grant:calendar",
            Self::Notifications => "onboard-grant:notifications",
        }
    }

    /// The permission an `onboard-grant:<name>` action names.
    pub fn from_action(name: &str) -> Option<Permission> {
        [Self::Accessibility, Self::Automation, Self::Calendar, Self::Notifications].into_iter().find(|p| p.action() == name)
    }

    /// The setting whose switch makes the system ask is on (`None`: no
    /// setting; the system asks on first use).
    pub fn setting_on(self, c: &Config) -> Option<bool> {
        match self {
            Self::Accessibility => Some(c.system.replace_system_hud),
            Self::Automation => None,
            Self::Calendar => Some(c.calendar.enabled),
            Self::Notifications => Some(c.notifications.enabled),
        }
    }
}

/// The permission's button: turn its setting on (the app then asks).
pub fn grant(c: &mut Config, p: Permission) {
    match p {
        Permission::Accessibility => c.system.replace_system_hud = true,
        Permission::Automation => {}
        Permission::Calendar => c.calendar.enabled = true,
        Permission::Notifications => c.notifications.enabled = true,
    }
}

/// First run, before the backends start: the settings that would ask at
/// launch start off, so the setup explains them first.
pub fn defer(c: &mut Config, p: Platform) {
    match p {
        Platform::Mac => c.system.replace_system_hud = false,
        Platform::Windows => c.notifications.enabled = false,
    }
    // Off by default on both; asked only from its row.
    c.calendar.enabled = false;
}

/// How the island sits at the top of the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Against the top edge, like the notch.
    Notch,
    /// A small gap under the top edge.
    Floating,
}

impl Layout {
    pub const ALL: [Layout; 2] = [Self::Notch, Self::Floating];
    /// The floating gap, DIPs (`position.top_offset`).
    pub const FLOATING_GAP: f64 = 10.0;

    pub fn key(self) -> &'static str {
        match self {
            Self::Notch => "onboard.layout.notch",
            Self::Floating => "onboard.layout.floating",
        }
    }

    pub fn of(c: &Config) -> Layout {
        if c.position.top_offset > 0.0 {
            Self::Floating
        } else {
            Self::Notch
        }
    }

    pub fn apply(self, c: &mut Config) {
        c.position.top_offset = match self {
            Self::Notch => 0.0,
            Self::Floating => Self::FLOATING_GAP,
        };
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0)
    }
}

/// i18n keys of the glass presets, in `GlassPreset::ALL` order.
pub const GLASS_KEYS: [&str; 4] = ["glass.liquid", "glass.crystal", "glass.frosted", "glass.smoked"];

/// Pick a glass preset the way Studio does: its matching dim comes with it.
pub fn set_glass(c: &mut Config, i: usize) {
    let preset = GlassPreset::ALL[i.min(GlassPreset::ALL.len() - 1)];
    if preset != c.glass.preset {
        c.glass.preset = preset;
        c.glass.dim = preset.default_dim();
    }
}

pub fn glass_index(c: &Config) -> usize {
    GlassPreset::ALL.iter().position(|g| *g == c.glass.preset).unwrap_or(0)
}

pub fn set_motion(c: &mut Config, i: usize) {
    use dyn_settings::MotionStyle;
    c.motion.style = MotionStyle::ALL[i.min(MotionStyle::ALL.len() - 1)];
}

pub fn motion_index(c: &Config) -> usize {
    dyn_settings::MotionStyle::ALL.iter().position(|s| *s == c.motion.style).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dyn_settings::i18n::t_in;
    use dyn_settings::{Language, MotionStyle};

    #[test]
    fn walks_forward_back_and_finishes() {
        let mut f = Flow::new();
        assert_eq!(f.step(), Step::Welcome);
        assert!(!f.can_back());
        f.back();
        assert_eq!(f.step(), Step::Welcome, "no step before the first");
        f.next();
        assert_eq!(f.step(), Step::Permissions);
        assert!(f.can_back());
        f.next();
        f.next();
        assert_eq!(f.step(), Step::Done);
        assert_eq!(f.step().next_key(), "onboard.finish");
        assert!(!f.finished());
        f.back();
        assert_eq!(f.step(), Step::Layout);
        f.next();
        f.next();
        assert!(f.finished());
    }

    #[test]
    fn skip_works_on_every_step() {
        for s in Step::ALL {
            let mut f = Flow::new();
            while f.step() != s {
                f.next();
            }
            assert!(f.act("onboard-skip"));
            assert!(f.finished(), "{s:?}");
            f.restart();
            assert_eq!(f, Flow::new());
        }
        assert!(!Flow::new().act("update-check"));
    }

    #[test]
    fn permissions_per_platform_and_their_settings() {
        assert_eq!(Permission::list(Platform::Mac), [Permission::Accessibility, Permission::Automation, Permission::Calendar]);
        assert_eq!(Permission::list(Platform::Windows), [Permission::Notifications, Permission::Calendar]);
        let mut c = Config::default();
        defer(&mut c, Platform::Mac);
        assert_eq!(Permission::Accessibility.setting_on(&c), Some(false));
        assert!(c.notifications.enabled, "Mac banners are not a Windows permission");
        grant(&mut c, Permission::Accessibility);
        assert!(c.system.replace_system_hud);
        let mut c = Config::default();
        defer(&mut c, Platform::Windows);
        assert!(!c.notifications.enabled && !c.calendar.enabled);
        assert!(c.system.replace_system_hud, "the Windows OSD switch asks nothing");
        grant(&mut c, Permission::Notifications);
        grant(&mut c, Permission::Calendar);
        assert!(c.notifications.enabled && c.calendar.enabled);
        let before = c.clone();
        grant(&mut c, Permission::Automation);
        assert_eq!(c, before, "Automation is asked by macOS on first use");
        assert_eq!(Permission::Automation.setting_on(&c), None);
        for p in [Permission::Accessibility, Permission::Automation, Permission::Calendar, Permission::Notifications] {
            assert_eq!(Permission::from_action(p.action()), Some(p));
        }
        assert_eq!(Permission::from_action("onboard-grant:camera"), None);
    }

    #[test]
    fn layout_and_style_choices_write_the_config() {
        let mut c = Config::default();
        assert_eq!(Layout::of(&c), Layout::Notch);
        Layout::Floating.apply(&mut c);
        assert_eq!(c.position.top_offset, Layout::FLOATING_GAP);
        assert_eq!(Layout::of(&c), Layout::Floating);
        c.clamp();
        assert_eq!(Layout::of(&c), Layout::Floating, "the gap is within the clamp range");
        Layout::Notch.apply(&mut c);
        assert_eq!(Layout::of(&c), Layout::Notch);
        set_glass(&mut c, 3);
        assert_eq!((c.glass.preset, c.glass.dim), (GlassPreset::Smoked, GlassPreset::Smoked.default_dim()));
        assert_eq!(glass_index(&c), 3);
        set_glass(&mut c, 99);
        assert_eq!(c.glass.preset, GlassPreset::Smoked);
        set_motion(&mut c, 0);
        assert_eq!(c.motion.style, MotionStyle::Snappy);
        assert_eq!(motion_index(&c), 0);
    }

    #[test]
    fn every_key_is_translated() {
        let mut keys: Vec<&'static str> = Vec::new();
        for s in Step::ALL {
            keys.extend([s.title_key(), s.body_key(), s.progress_key(), s.next_key()]);
        }
        for p in [Permission::Accessibility, Permission::Automation, Permission::Calendar, Permission::Notifications] {
            keys.extend([p.title_key(), p.why_key(), p.button_key()]);
        }
        keys.extend(Layout::ALL.map(Layout::key));
        keys.extend(GLASS_KEYS);
        keys.extend([
            "onboard.back",
            "onboard.skip",
            "onboard.layout",
            "onboard.layout.desc",
            "onboard.perm.on",
            "onboard.perm.off",
            "onboard.feature.media",
            "onboard.feature.media.desc",
            "onboard.feature.system",
            "onboard.feature.system.desc",
            "onboard.feature.alerts",
            "onboard.feature.alerts.desc",
            "onboard.about.group",
            "onboard.about.tour",
            "onboard.about.tour.desc",
            "onboard.about.open",
            "section.whatsnew",
            "whatsnew.subtitle",
            "whatsnew.group",
            "whatsnew.row",
            "whatsnew.none",
            "whatsnew.notes_button",
            "whatsnew.show",
            "whatsnew.show.desc",
            "whatsnew.about.show",
            "whatsnew.later",
            "whatsnew.open",
        ]);
        for lang in Language::ALL {
            for k in &keys {
                let s = t_in(lang, k);
                assert!(s != *k && !s.trim().is_empty(), "{lang:?} {k}");
            }
        }
    }
}
