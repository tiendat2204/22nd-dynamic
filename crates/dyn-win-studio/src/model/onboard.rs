//! Studio's two pages without a sidebar row: What's New (the island card and
//! About open it) and the first-run setup (`dyn_onboard::Flow`, one step at a
//! time; the host moves the step and rebuilds the page).

use std::cell::{Cell, RefCell};

use dyn_onboard::flow::{self, Layout, Permission, Platform, Step};
use dyn_settings::config::{Config, Language, MotionStyle};

use super::{calendar_status, choice, group, live_status, notification_access, text, toggle, tr, Control, Desc, Footer, Group, Row};

thread_local! {
    /// The setup's step (UI thread).
    static STEP: Cell<Step> = const { Cell::new(Step::Welcome) };
    /// What's New's body (the host fills it from the notes cache).
    static WHATS_NEW: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The setup's step the Welcome page shows.
pub fn set_onboarding_step(step: Step) {
    STEP.with(|s| s.set(step));
}

pub fn onboarding_step() -> Step {
    STEP.with(Cell::get)
}

/// What's New's body ("• item" lines, or the line pointing to GitHub).
pub fn set_whats_new_text(text: String) {
    WHATS_NEW.with(|w| *w.borrow_mut() = text);
}

pub fn whats_new_text() -> String {
    WHATS_NEW.with(|w| w.borrow().clone())
}

/// About › Getting started: the tour and What's New.
pub(super) fn about_group(lang: Language) -> Group {
    let t = |key: &'static str| tr(lang, key);
    group(
        Some(t("onboard.about.group")),
        vec![
            Row::new(t("onboard.about.tour"), text(t("onboard.about.tour.desc")), Control::Action { label: t("onboard.about.open"), action: "onboard-open" }),
            Row::new(t("section.whatsnew"), text(t("whatsnew.subtitle")), Control::Action { label: t("whatsnew.about.show"), action: "whats-new-open" }),
        ],
    )
}

pub(super) fn whats_new(lang: Language) -> Vec<Group> {
    let t = |key: &'static str| tr(lang, key);
    vec![
        group(
            Some(t("whatsnew.group")),
            vec![Row::new(
                t("whatsnew.row"),
                Desc::Live(|_, lang| {
                    let s = whats_new_text();
                    if s.is_empty() {
                        tr(lang, "whatsnew.none").to_string()
                    } else {
                        s
                    }
                }),
                Control::Action { label: t("whatsnew.notes_button"), action: "whats-new-notes" },
            )],
        ),
        group(
            None,
            vec![
                toggle(t("whatsnew.show"), text(t("whatsnew.show.desc")), |c| c.welcome.whats_new, |c, v| c.welcome.whats_new = v),
                Row::new(t("onboard.about.tour"), text(t("onboard.about.tour.desc")), Control::Action { label: t("onboard.about.open"), action: "onboard-open" }),
            ],
        ),
    ]
}

/// The permission's why, then where it stands.
fn notifications_line(c: &Config, lang: Language) -> String {
    let state = if c.notifications.enabled { tr(lang, notification_access().key()) } else { tr(lang, "onboard.perm.off") };
    format!("{}\n{state}", tr(lang, Permission::Notifications.why_key()))
}

/// Unavailable (not the packaged build): only why not (a row shows three lines).
fn calendar_line(c: &Config, lang: Language) -> String {
    if !live_status().calendar_available {
        return calendar_status(c, lang);
    }
    format!("{}\n{}", tr(lang, Permission::Calendar.why_key()), calendar_status(c, lang))
}

/// Segoe Fluent Icons glyphs of the Welcome step's feature list: music, volume, bell.
pub const FEATURE_GLYPHS: [char; 3] = ['\u{EC4F}', '\u{E767}', '\u{EA8F}'];

/// The Welcome page: the step's title, its explanation, its rows, and the
/// bottom bar (step dots; Skip; Back and the accent Continue / Done).
pub(super) fn welcome(lang: Language) -> (&'static str, &'static str, Vec<Group>, Footer) {
    let t = |key: &'static str| tr(lang, key);
    let step = onboarding_step();
    let mut groups = Vec::new();
    match step {
        Step::Welcome => groups.push(group(
            None,
            vec![
                Row::new(t("onboard.feature.media"), text(t("onboard.feature.media.desc")), Control::None).icon(FEATURE_GLYPHS[0]),
                Row::new(t("onboard.feature.system"), text(t("onboard.feature.system.desc")), Control::None).icon(FEATURE_GLYPHS[1]),
                Row::new(t("onboard.feature.alerts"), text(t("onboard.feature.alerts.desc")), Control::None).icon(FEATURE_GLYPHS[2]),
            ],
        )),
        Step::Permissions => {
            let rows = Permission::list(Platform::Windows)
                .iter()
                .map(|p| {
                    let control = Control::Action { label: t(p.button_key()), action: p.action() };
                    match p {
                        Permission::Calendar => Row::new(t(p.title_key()), Desc::Live(calendar_line), control)
                            .when(|c| live_status().calendar_available && !c.calendar.enabled),
                        _ => Row::new(t(p.title_key()), Desc::Live(notifications_line), control).when(|c| !c.notifications.enabled),
                    }
                })
                .collect();
            groups.push(group(None, rows));
        }
        Step::Layout => groups.push(group(
            None,
            vec![
                choice(
                    t("onboard.layout"),
                    text(t("onboard.layout.desc")),
                    Layout::ALL.iter().map(|l| t(l.key())).collect(),
                    |c| Layout::of(c).index(),
                    |c, i| Layout::ALL[i.min(Layout::ALL.len() - 1)].apply(c),
                ),
                choice(t("glass.preset"), text(t("glass.preset.desc")), flow::GLASS_KEYS.iter().map(|k| t(k)).collect(), flow::glass_index, flow::set_glass),
                choice(
                    t("motion.style"),
                    text(t("motion.style.desc")),
                    MotionStyle::ALL.iter().map(|s| t(s.key())).collect(),
                    flow::motion_index,
                    flow::set_motion,
                ),
            ],
        )),
        Step::Done => {}
    }
    let footer = Footer {
        step: Step::ALL.iter().position(|s| *s == step).unwrap_or(0),
        steps: Step::ALL.len(),
        progress: t(step.progress_key()),
        next: (t(step.next_key()), "onboard-next"),
        back: (step != Step::Welcome).then(|| (t("onboard.back"), "onboard-back")),
        skip: (step != Step::Done).then(|| (t("onboard.skip.row"), "onboard-skip")),
    };
    (t(step.title_key()), t(step.body_key()), groups, footer)
}

#[cfg(test)]
mod tests {
    use super::super::{page, set_live_status, LiveStatus, Page};
    use super::*;
    use crate::spec::Section;

    fn titles(p: &Page) -> Vec<&'static str> {
        p.groups.iter().flat_map(|g| g.rows.iter().map(|r| r.title)).collect()
    }

    fn actions(p: &Page) -> Vec<&'static str> {
        let rows = p.groups.iter().flat_map(|g| g.rows.iter()).filter_map(|r| match r.control {
            Control::Action { action, .. } => Some(action),
            _ => None,
        });
        let footer = p.footer.iter().flat_map(|f| [Some(f.next), f.back, f.skip]).flatten().map(|(_, a)| a);
        rows.chain(footer).collect()
    }

    #[test]
    fn welcome_pages_follow_the_step() {
        for step in Step::ALL {
            set_onboarding_step(step);
            assert_eq!(onboarding_step(), step);
            for lang in Language::ALL {
                let p = page(Section::Welcome, lang);
                assert_eq!(p.title, tr(lang, step.title_key()));
                assert!(!p.subtitle.is_empty());
                assert!(titles(&p).iter().all(|t| !t.trim().is_empty()));
            }
            let a = actions(&page(Section::Welcome, Language::En));
            assert!(a.contains(&"onboard-next"));
            assert_eq!(a.contains(&"onboard-back"), step != Step::Welcome, "{step:?}");
            assert_eq!(a.contains(&"onboard-skip"), step != Step::Done, "{step:?}");
            let f = page(Section::Welcome, Language::En).footer.expect("the setup has a bottom bar");
            assert_eq!((f.step, f.steps), (Step::ALL.iter().position(|s| *s == step).unwrap(), 4));
            assert_eq!(f.progress, tr(Language::En, step.progress_key()));
        }
        set_onboarding_step(Step::Welcome);
        let p = page(Section::Welcome, Language::En);
        assert!(p.groups[0].rows.iter().all(|r| r.icon.is_some()), "the feature list has glyphs");
        assert!(page(Section::Glass, Language::En).footer.is_none());
        set_onboarding_step(Step::Permissions);
        let p = page(Section::Welcome, Language::En);
        assert!(actions(&p).starts_with(&["onboard-grant:notifications", "onboard-grant:calendar"]));
        set_onboarding_step(Step::Welcome);
    }

    #[test]
    fn permission_rows_explain_then_show_their_state() {
        set_onboarding_step(Step::Permissions);
        let p = page(Section::Welcome, Language::En);
        let rows: Vec<&Row> = p.groups[0].rows.iter().collect();
        let mut c = Config::default();
        c.notifications.enabled = false;
        let Desc::Live(f) = rows[0].desc else { panic!("live") };
        let line = f(&c, Language::En);
        assert!(line.starts_with("Shows your apps' notifications") && line.ends_with("Not yet"), "{line}");
        assert!(rows[0].enabled.unwrap()(&c));
        c.notifications.enabled = true;
        assert!(!rows[0].enabled.unwrap()(&c), "granted: the button greys out");
        // Calendar: only a packaged app can read it.
        set_live_status(LiveStatus::default());
        assert!(!rows[1].enabled.unwrap()(&c));
        set_live_status(LiveStatus { calendar_available: true, ..LiveStatus::default() });
        assert!(rows[1].enabled.unwrap()(&c));
        set_live_status(LiveStatus::default());
        set_onboarding_step(Step::Welcome);
    }

    #[test]
    fn layout_step_writes_the_choices() {
        set_onboarding_step(Step::Layout);
        let p = page(Section::Welcome, Language::En);
        let Control::Choice { set, get, items } = &p.groups[0].rows[0].control else { panic!("choice") };
        assert_eq!(items, &["Notch", "Floating"]);
        let mut c = Config::default();
        set(&mut c, 1);
        assert_eq!((get(&c), Layout::of(&c)), (1, Layout::Floating));
        set_onboarding_step(Step::Welcome);
    }

    #[test]
    fn every_key_used_exists() {
        for lit in dyn_settings::i18n::key_literals(include_str!(concat!("onboard", ".rs"))) {
            assert!(dyn_settings::i18n::has_key(lit), "unknown i18n key {lit:?}");
        }
    }

    #[test]
    fn whats_new_page_shows_the_notes_or_the_pointer() {
        let p = page(Section::WhatsNew, Language::En);
        assert_eq!(p.title, "What's New");
        let Desc::Live(f) = p.groups[0].rows[0].desc else { panic!("live") };
        set_whats_new_text(String::new());
        assert!(f(&Config::default(), Language::En).contains("GitHub"));
        set_whats_new_text("• Faster lyrics".into());
        assert_eq!(f(&Config::default(), Language::En), "• Faster lyrics");
        assert_eq!(actions(&p), ["whats-new-notes", "onboard-open"]);
        let about = page(Section::About, Language::En);
        assert!(actions(&about).contains(&"onboard-open") && actions(&about).contains(&"whats-new-open"));
    }
}
