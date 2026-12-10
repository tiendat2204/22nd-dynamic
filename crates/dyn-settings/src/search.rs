//! Studio search: find a setting by its row title, its description or the
//! section / group it sits in, in the UI language.
//!
//! Both Studios describe their rows as [`Entry`] values (the row's text plus
//! a `target` the app uses to jump there) and ask an [`Index`]. Matching
//! ignores case and accents ([`fold`]: "do toi" finds "Độ tối"), every word
//! of the query must appear somewhere, and title hits rank above group /
//! section hits, which rank above description hits. Ties keep page order.
//!
//! ```
//! use dyn_settings::search::{Entry, Index};
//! let index = Index::new(vec![
//!     Entry { target: 0, section: "Glass".into(), group: Some("Material".into()), title: "Dim".into(), desc: "Darkening over the glass.".into() },
//!     Entry { target: 1, section: "Island".into(), group: None, title: "Shadow".into(), desc: String::new() },
//! ]);
//! let hits = index.search("dim", 8);
//! assert_eq!(hits[0].target, 0);
//! assert_eq!(hits[0].path(), "Glass › Material");
//! ```

/// One searchable row.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<T> {
    /// What the app needs to jump to the row (section, group and row index…).
    pub target: T,
    /// The section's title ("Island").
    pub section: String,
    /// The group heading above the row's card, if any ("Show").
    pub group: Option<String>,
    /// The row's title.
    pub title: String,
    /// The grey line under the title ("" when none).
    pub desc: String,
}

impl<T> Entry<T> {
    /// Where the row lives: "Island › Show", or "Island" without a heading.
    pub fn path(&self) -> String {
        match &self.group {
            Some(g) if !g.trim().is_empty() && g != &self.title => format!("{} \u{203A} {}", self.section, g),
            _ => self.section.clone(),
        }
    }
}

/// Lower-case `text` and drop accents and tone marks (Vietnamese, the
/// Latin-1 / Latin Extended-A letters): "Độ TỐI" → "do toi". Other scripts
/// (Chinese) pass through unchanged.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        out.push(base_letter(c));
    }
    out
}

/// The unaccented letter of a lower-case accented Latin letter (itself otherwise).
fn base_letter(c: char) -> char {
    if c.is_ascii() {
        return c;
    }
    const TABLE: &[(char, &str)] = &[
        ('a', "àáâãäåāăąǎạảấầẩẫậắằẳẵặ"),
        ('c', "çćĉċč"),
        ('d', "đďð"),
        ('e', "èéêëēĕėęěẹẻẽếềểễệ"),
        ('g', "ĝğġģ"),
        ('h', "ĥħ"),
        ('i', "ìíîïĩīĭįıǐỉị"),
        ('j', "ĵ"),
        ('k', "ķ"),
        ('l', "ĺļľŀł"),
        ('n', "ñńņňŉ"),
        ('o', "òóôõöøōŏőơǒọỏốồổỗộớờởỡợ"),
        ('r', "ŕŗř"),
        ('s', "śŝşšș"),
        ('t', "ţťŧț"),
        ('u', "ùúûüũūŭůűųưǔụủứừửữự"),
        ('w', "ŵ"),
        ('y', "ýÿŷỳỵỷỹ"),
        ('z', "źżž"),
    ];
    TABLE.iter().find(|(_, set)| set.contains(c)).map_or(c, |(base, _)| *base)
}

/// The rows of a Studio, folded once, ready to search.
#[derive(Clone, Debug)]
pub struct Index<T> {
    entries: Vec<Entry<T>>,
    /// Folded (title, group + section, desc) per entry.
    folded: Vec<(String, String, String)>,
}

impl<T> Index<T> {
    pub fn new(entries: Vec<Entry<T>>) -> Index<T> {
        let folded = entries
            .iter()
            .map(|e| (fold(&e.title), fold(&format!("{} {}", e.group.as_deref().unwrap_or(""), e.section)), fold(&e.desc)))
            .collect();
        Index { entries, folded }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Up to `limit` rows matching `query`, best first (ties in page order).
    /// An empty query finds nothing.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Entry<T>> {
        let q = fold(query.trim());
        let words: Vec<&str> = q.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let q = words.join(" ");
        let mut hits: Vec<(u32, usize)> = self
            .folded
            .iter()
            .enumerate()
            .filter_map(|(i, (title, place, desc))| score(title, place, desc, &q, &words).map(|s| (s, i)))
            .collect();
        // Stable: equal scores keep page order.
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        hits.into_iter().take(limit).map(|(_, i)| &self.entries[i]).collect()
    }
}

/// How well a row matches (higher is better); `None` when a word is missing.
fn score(title: &str, place: &str, desc: &str, q: &str, words: &[&str]) -> Option<u32> {
    if title == q {
        return Some(1000);
    }
    if title.starts_with(q) {
        return Some(900);
    }
    if starts_word(title, q) {
        return Some(800);
    }
    if title.contains(q) {
        return Some(700);
    }
    if words.iter().all(|w| title.contains(w)) {
        return Some(600);
    }
    if words.iter().all(|w| title.contains(w) || place.contains(w)) {
        return Some(400);
    }
    if words.iter().all(|w| title.contains(w) || place.contains(w) || desc.contains(w)) {
        return Some(200);
    }
    None
}

/// Whether `needle` starts a word of `hay` (after a space or punctuation).
fn starts_word(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(target: u32, section: &str, group: Option<&str>, title: &str, desc: &str) -> Entry<u32> {
        Entry { target, section: section.into(), group: group.map(Into::into), title: title.into(), desc: desc.into() }
    }

    fn targets(index: &Index<u32>, q: &str) -> Vec<u32> {
        index.search(q, 50).iter().map(|e| e.target).collect()
    }

    fn sample() -> Index<u32> {
        Index::new(vec![
            e(0, "Glass", Some("Material"), "Style", "Each style sets a matching dim level."),
            e(1, "Glass", Some("Material"), "Dim", "Darkening over the glass."),
            e(2, "Glass", Some("Light"), "Rim light", "A thin light along the edge of the island."),
            e(3, "Island", Some("Show"), "Show clock", ""),
            e(4, "Island", Some("Show"), "Second activity", "Side by side shows both in the island."),
            e(5, "System", Some("Developer"), "Long commands", "Shows when a terminal command ran long."),
            e(6, "Kính", Some("Chất liệu"), "Độ tối", "Lớp tối phủ lên kính."),
            e(7, "Giới thiệu", None, "Ứng dụng đang dùng", ""),
            e(8, "歌词", Some("时间"), "全局偏移", "所有歌曲的偏移。"),
        ])
    }

    #[test]
    fn fold_drops_case_and_vietnamese_tones() {
        assert_eq!(fold("Độ TỐI"), "do toi");
        assert_eq!(fold("Giới thiệu"), "gioi thieu");
        assert_eq!(fold("Hoạt động thứ hai"), "hoat dong thu hai");
        assert_eq!(fold("Ứng dụng đang dùng"), "ung dung dang dung");
        assert_eq!(fold("Đảo"), "dao");
        assert_eq!(fold("Crème brûlée"), "creme brulee");
        assert_eq!(fold("歌词 Lyrics"), "歌词 lyrics");
        assert_eq!(fold("1.25×"), "1.25×");
    }

    #[test]
    fn an_empty_query_finds_nothing() {
        let index = sample();
        assert!(index.search("", 10).is_empty());
        assert!(index.search("   ", 10).is_empty());
    }

    #[test]
    fn titles_match_without_case_or_tones() {
        let index = sample();
        assert_eq!(targets(&index, "do toi"), [6]);
        assert_eq!(targets(&index, "ĐỘ TỐI"), [6]);
        assert_eq!(targets(&index, "ung dung"), [7]);
        assert_eq!(targets(&index, "全局"), [8]);
    }

    #[test]
    fn a_title_hit_ranks_above_a_description_hit() {
        let index = sample();
        // "dim" is Dim's title and in Style's description.
        assert_eq!(targets(&index, "dim"), [1, 0]);
        // "light": Rim light's title, then the Light group's row… which is Rim light itself.
        assert_eq!(targets(&index, "light")[0], 2);
    }

    #[test]
    fn prefix_and_word_starts_rank_above_inner_matches() {
        let index = Index::new(vec![
            e(0, "S", None, "Unshown things", ""),
            e(1, "S", None, "Clock shown", ""),
            e(2, "S", None, "Shown", ""),
            e(3, "S", None, "Shown always", ""),
        ]);
        assert_eq!(targets(&index, "shown"), [2, 3, 1, 0]);
    }

    #[test]
    fn every_word_must_appear_somewhere() {
        let index = sample();
        assert_eq!(targets(&index, "second activity"), [4]);
        assert_eq!(targets(&index, "activity second"), [4]);
        assert!(targets(&index, "second bluetooth").is_empty());
        // A word from the group, one from the title.
        assert_eq!(targets(&index, "developer long"), [5]);
    }

    #[test]
    fn section_and_group_names_find_their_rows() {
        let index = sample();
        assert_eq!(targets(&index, "material"), [0, 1]);
        assert_eq!(targets(&index, "gioi thieu"), [7]);
        assert_eq!(targets(&index, "chat lieu"), [6]);
    }

    #[test]
    fn descriptions_match_last() {
        let index = sample();
        assert_eq!(targets(&index, "terminal"), [5]);
        // "island": Island's rows by section (3, 4), Rim light by its description.
        assert_eq!(targets(&index, "island"), [3, 4, 2]);
    }

    #[test]
    fn the_limit_caps_the_results() {
        let index = sample();
        assert_eq!(index.search("s", 2).len(), 2);
    }

    #[test]
    fn the_path_names_section_and_group() {
        assert_eq!(e(0, "Island", Some("Show"), "Show clock", "").path(), "Island \u{203A} Show");
        assert_eq!(e(0, "About", None, "This app uses", "").path(), "About");
        // A heading that repeats the title adds nothing.
        assert_eq!(e(0, "System", Some("Keep awake"), "Keep awake", "").path(), "System");
    }
}
