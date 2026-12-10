//! Studio search on Windows: every sidebar page's rows as
//! [`dyn_settings::search`] entries (title, its fixed description, the group
//! heading and the page title, in the UI language).

use dyn_settings::config::Language;
use dyn_settings::search::{Entry, Index};

use super::{page, Desc};
use crate::spec::Section;

/// Where a search hit lives: the page, then the group and row in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub section: Section,
    pub group: usize,
    pub row: usize,
}

/// The rows of every sidebar page in `lang` (live status lines are left out:
/// they change, and say nothing about what a row is).
pub fn search_index(lang: Language) -> Index<Target> {
    let mut entries = Vec::new();
    for section in Section::ALL {
        let p = page(section, lang);
        for (gi, g) in p.groups.iter().enumerate() {
            for (ri, r) in g.rows.iter().enumerate() {
                let desc = match r.desc {
                    Desc::Text(d) => d.to_string(),
                    Desc::None | Desc::Live(_) => String::new(),
                };
                entries.push(Entry {
                    target: Target { section, group: gi, row: ri },
                    section: p.title.to_string(),
                    group: g.heading.map(str::to_string),
                    title: r.title.to_string(),
                    desc,
                });
            }
        }
    }
    Index::new(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(lang: Language, q: &str) -> (Target, String) {
        let index = search_index(lang);
        let hit = index.search(q, 8).into_iter().next().unwrap_or_else(|| panic!("no hit for {q:?}"));
        (hit.target, hit.title.clone())
    }

    #[test]
    fn every_sidebar_row_is_searchable() {
        let index = search_index(Language::En);
        let rows: usize = Section::ALL.iter().map(|s| page(*s, Language::En).groups.iter().map(|g| g.rows.len()).sum::<usize>()).sum();
        assert_eq!(index.len(), rows);
    }

    #[test]
    fn a_title_finds_its_row_and_page() {
        let (t, title) = first(Language::En, "second activity");
        assert_eq!(title, "Second activity");
        assert_eq!(t.section, Section::Island);
        let p = page(t.section, Language::En);
        assert_eq!(p.groups[t.group].rows[t.row].title, "Second activity");
    }

    #[test]
    fn vietnamese_matches_without_tones() {
        let (t, title) = first(Language::Vi, "hoat dong thu hai");
        assert_eq!(t.section, Section::Island);
        assert_eq!(title, "Hoạt động thứ hai");
        let (t, _) = first(Language::Vi, "XUAT CAI DAT");
        assert_eq!(t.section, Section::About);
    }

    #[test]
    fn chinese_matches_by_characters() {
        let (t, _) = first(Language::Zh, "导出");
        assert_eq!(t.section, Section::About);
    }

    #[test]
    fn a_description_word_finds_the_row() {
        // "Darkening over the glass." is Dim's description.
        let (t, title) = first(Language::En, "darkening");
        assert_eq!((t.section, title.as_str()), (Section::Glass, "Dim"));
    }
}
