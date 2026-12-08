//! Strings of the Shelf and Timer pages.
//!
//! Most come from `dyn_settings::i18n` (`island.shelf`, `island.drop_files`,
//! `island.focus`, `island.timer`, `island.focus.done`). The few the shared
//! table does not have yet (the macOS widgets hard-code them in English) are
//! kept here in the same three languages, so the pages are fully localized
//! today; they can move into `dyn-settings` without changing any caller.

use dyn_settings::i18n::t_in;
use dyn_settings::Language;

/// (key, English, Tiếng Việt, 中文)
const LOCAL: &[(&str, &str, &str, &str)] = &[
    ("shelf.clear", "Clear", "Xóa", "清空"),
    ("shelf.item", "1 item", "1 mục", "1 项"),
    ("shelf.items", "{n} items", "{n} mục", "{n} 项"),
    ("timer.focusing", "Focusing", "Đang tập trung", "专注中"),
    ("timer.paused", "Paused", "Tạm dừng", "已暂停"),
    ("timer.done", "Done", "Xong", "完成"),
    ("timer.min", "min", "phút", "分钟"),
];

fn local(lang: Language, key: &str) -> &'static str {
    match LOCAL.iter().find(|r| r.0 == key) {
        Some(&(_, en, vi, zh)) => match lang {
            Language::En => en,
            Language::Vi => vi,
            Language::Zh => zh,
        },
        None => {
            debug_assert!(false, "missing local string {key}");
            ""
        }
    }
}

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
    local(lang, "shelf.clear")
}

/// Item count under the title: empty for none, "1 item", "N items".
pub fn count_label(lang: Language, n: usize) -> String {
    match n {
        0 => String::new(),
        1 => local(lang, "shelf.item").to_string(),
        n => local(lang, "shelf.items").replace("{n}", &n.to_string()),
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
        Status::Ready(m) => format!("{} · {m} {}", t_in(lang, "island.focus"), local(lang, "timer.min")),
        Status::Running => local(lang, "timer.focusing").to_string(),
        Status::Paused => local(lang, "timer.paused").to_string(),
        Status::Finished => local(lang, "timer.done").to_string(),
    }
    .to_uppercase()
}

/// A custom-length menu entry: "45 min".
pub fn minutes_item(lang: Language, m: u32) -> String {
    format!("{m} {}", local(lang, "timer.min"))
}

/// "Focus complete" (the finish activity's text).
pub fn focus_done(lang: Language) -> &'static str {
    t_in(lang, "island.focus.done")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_local_string_has_all_languages() {
        let mut seen = std::collections::HashSet::new();
        for &(key, en, vi, zh) in LOCAL {
            assert!(seen.insert(key), "duplicate {key}");
            assert!(!en.is_empty() && !vi.is_empty() && !zh.is_empty(), "{key}");
            assert_eq!(en.matches("{n}").count(), vi.matches("{n}").count(), "{key}");
            assert_eq!(en.matches("{n}").count(), zh.matches("{n}").count(), "{key}");
        }
    }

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
    fn menu_items() {
        assert_eq!(minutes_item(Language::En, 45), "45 min");
        assert_eq!(minutes_item(Language::Vi, 1), "1 phút");
    }
}
