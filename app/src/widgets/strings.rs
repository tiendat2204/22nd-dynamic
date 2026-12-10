//! Strings of the Shelf and Timer pages, from `dyn_settings::i18n`
//! (`island.shelf`, `island.drop_files`, `island.airdrop`, `island.focus`,
//! `shelf.*`, `timer.*`). Pure: each takes the language, so tests pin all three.

use dyn_settings::i18n::t_in;
use dyn_settings::Language;

/// The shelf header's title: "Shelf".
pub fn shelf_title(lang: Language) -> &'static str {
    t_in(lang, "island.shelf")
}

/// The empty shelf's hint: "Drop files here".
pub fn drop_hint(lang: Language) -> &'static str {
    t_in(lang, "island.drop_files")
}

/// Header pills: "AirDrop", "Clear".
pub fn airdrop(lang: Language) -> &'static str {
    t_in(lang, "island.airdrop")
}

pub fn clear(lang: Language) -> &'static str {
    t_in(lang, "shelf.clear")
}

/// The tile's right-click menu: "Open", "Show in Finder", "Remove from Shelf".
pub fn tile_menu(lang: Language) -> [&'static str; 3] {
    [t_in(lang, "shelf.open"), t_in(lang, "shelf.show_in_finder"), t_in(lang, "shelf.remove")]
}

/// Item count beside the title: empty for none, "1 item", "N items".
pub fn count_label(lang: Language, n: usize) -> String {
    match n {
        0 => String::new(),
        1 => t_in(lang, "shelf.item").to_string(),
        n => t_in(lang, "shelf.items").replace("{n}", &n.to_string()),
    }
}

/// The timer's small caps line above the countdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Ready, with this length in minutes.
    Ready(u32),
    Running,
    Paused,
    Finished,
}

/// Sentence case, as the rest of the island ("Focus · 25 min", "Focusing",
/// "Paused", "Done").
pub fn status_text(lang: Language, status: Status) -> String {
    match status {
        Status::Ready(m) => format!("{} · {m} {}", t_in(lang, "island.focus"), t_in(lang, "timer.min")),
        Status::Running => t_in(lang, "timer.focusing").to_string(),
        Status::Paused => t_in(lang, "timer.paused").to_string(),
        Status::Finished => t_in(lang, "timer.done").to_string(),
    }
}

/// A preset chip's short length: "25m" ("25p", "25分").
pub fn chip_label(lang: Language, m: u32) -> String {
    t_in(lang, "timer.chip").replace("{n}", &m.to_string())
}

/// The empty shelf's second line: what the shelf is for.
pub fn shelf_hint(lang: Language) -> &'static str {
    t_in(lang, "island.shelf.hint")
}

/// A custom-length menu entry: "45 min".
pub fn minutes_item(lang: Language, m: u32) -> String {
    format!("{m} {}", t_in(lang, "timer.min"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_matches_the_old_hard_coded_text() {
        let en = Language::En;
        assert_eq!(shelf_title(en), "Shelf");
        assert_eq!(drop_hint(en), "Drop files here");
        assert_eq!((airdrop(en), clear(en)), ("AirDrop", "Clear"));
        assert_eq!(tile_menu(en), ["Open", "Show in Finder", "Remove from Shelf"]);
        assert_eq!(count_label(en, 0), "");
        assert_eq!(count_label(en, 1), "1 item");
        assert_eq!(count_label(en, 3), "3 items");
        assert_eq!(status_text(en, Status::Ready(25)), "Focus · 25 min");
        assert_eq!(status_text(en, Status::Running), "Focusing");
        assert_eq!(status_text(en, Status::Paused), "Paused");
        assert_eq!(status_text(en, Status::Finished), "Done");
        assert_eq!(chip_label(en, 25), "25m");
        assert_eq!(shelf_hint(en), "Keep files here to drag out or AirDrop later");
        assert_eq!(minutes_item(en, 45), "45 min");
    }

    #[test]
    fn vietnamese_pages_are_vietnamese() {
        let vi = Language::Vi;
        assert_eq!(shelf_title(vi), "Kệ tệp");
        assert_eq!(drop_hint(vi), "Thả tệp vào đây");
        assert_eq!(clear(vi), "Xóa");
        assert_eq!(count_label(vi, 3), "3 mục");
        assert_eq!(status_text(vi, Status::Ready(25)), "Tập trung · 25 phút");
        assert_eq!(status_text(vi, Status::Paused), "Tạm dừng");
        assert_eq!(chip_label(vi, 5), "5p");
        assert_eq!(minutes_item(vi, 45), "45 phút");
        assert_eq!(tile_menu(vi)[0], "Mở");
    }

    #[test]
    fn chinese_is_not_english() {
        let zh = Language::Zh;
        assert_eq!(shelf_title(zh), "文件架");
        assert_eq!(status_text(zh, Status::Running), "专注中");
        assert_eq!(chip_label(zh, 50), "50分");
        assert!(!shelf_hint(zh).is_ascii());
        for s in tile_menu(zh) {
            assert!(!s.is_ascii(), "{s}");
        }
    }
}
