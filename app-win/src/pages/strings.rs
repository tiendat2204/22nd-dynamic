//! Strings of the Shelf, Timer and System Monitor pages, from `dyn_settings::i18n` (`island.shelf`,
//! `island.drop_files`, `island.focus`, `island.focus.done`, `shelf.*`, `timer.*`, `monitor.*`).

use dyn_settings::i18n::t_in;
use dyn_settings::Language;

/// "Shelf".
pub fn shelf_title(lang: Language) -> &'static str {
    t_in(lang, "island.shelf")
}

/// "Drop files here".
pub fn drop_hint(lang: Language) -> &'static str {
    t_in(lang, "island.drop_files")
}

/// "Clear".
pub fn clear(lang: Language) -> &'static str {
    t_in(lang, "shelf.clear")
}

/// The tile's right-click menu: "Share…", "Show in folder".
pub fn share(lang: Language) -> &'static str {
    t_in(lang, "shelf.share")
}

pub fn show_in_folder(lang: Language) -> &'static str {
    t_in(lang, "shelf.show_in_folder")
}

/// Item count under the title: empty for none, "1 item", "N items".
pub fn count_label(lang: Language, n: usize) -> String {
    match n {
        0 => String::new(),
        1 => t_in(lang, "shelf.item").to_string(),
        n => t_in(lang, "shelf.items").replace("{n}", &n.to_string()),
    }
}

/// The small caps line above the countdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Ready, with this length in minutes.
    Ready(u32),
    Running,
    Paused,
    Finished,
}

/// Upper-cased like the macOS label ("FOCUS · 25 MIN", "FOCUSING", …).
pub fn status_text(lang: Language, status: Status) -> String {
    match status {
        Status::Ready(m) => format!("{} · {m} {}", t_in(lang, "island.focus"), t_in(lang, "timer.min")),
        Status::Running => t_in(lang, "timer.focusing").to_string(),
        Status::Paused => t_in(lang, "timer.paused").to_string(),
        Status::Finished => t_in(lang, "timer.done").to_string(),
    }
    .to_uppercase()
}

/// A custom-length menu entry: "45 min".
pub fn minutes_item(lang: Language, m: u32) -> String {
    format!("{m} {}", t_in(lang, "timer.min"))
}

/// "Focus complete" (the finish activity's text).
pub fn focus_done(lang: Language) -> &'static str {
    t_in(lang, "island.focus.done")
}

/// Row names of the System Monitor page: "CPU", "RAM", "Battery".
pub fn metric_name(lang: Language, metric: dyn_style::sysmon::Metric) -> &'static str {
    use dyn_style::sysmon::Metric;
    t_in(
        lang,
        match metric {
            Metric::Cpu => "monitor.cpu",
            Metric::Ram => "monitor.ram",
            Metric::Battery => "monitor.battery",
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_keys_exist() {
        for l in Language::ALL {
            assert!(!shelf_title(l).is_empty());
            assert!(!drop_hint(l).is_empty());
            assert!(!focus_done(l).is_empty());
        }
    }

    #[test]
    fn item_counts() {
        assert_eq!(count_label(Language::En, 0), "");
        assert_eq!(count_label(Language::En, 1), "1 item");
        assert_eq!(count_label(Language::En, 7), "7 items");
        assert_eq!(count_label(Language::Vi, 7), "7 mục");
        assert_eq!(count_label(Language::Zh, 24), "24 项");
    }

    #[test]
    fn status_lines_are_upper_case() {
        assert_eq!(status_text(Language::En, Status::Ready(25)), "FOCUS · 25 MIN");
        assert_eq!(status_text(Language::En, Status::Running), "FOCUSING");
        assert_eq!(status_text(Language::En, Status::Paused), "PAUSED");
        assert_eq!(status_text(Language::En, Status::Finished), "DONE");
        assert_eq!(status_text(Language::Vi, Status::Paused), "TẠM DỪNG");
        // Chinese has no case; the text is unchanged.
        assert_eq!(status_text(Language::Zh, Status::Paused), "已暂停");
        assert_eq!(status_text(Language::Zh, Status::Ready(5)), "专注 · 5 分钟");
    }

    #[test]
    fn system_rows_are_named_in_every_language() {
        use dyn_style::sysmon::Metric;
        assert_eq!(metric_name(Language::En, Metric::Cpu), "CPU");
        assert_eq!(metric_name(Language::Vi, Metric::Battery), "Pin");
        assert_eq!(metric_name(Language::Zh, Metric::Ram), "内存");
    }

    #[test]
    fn menu_items() {
        assert_eq!(minutes_item(Language::En, 45), "45 min");
        assert_eq!(minutes_item(Language::Vi, 1), "1 phút");
    }
}
