//! Credit / notice line detection for every lyrics provider.
//!
//! Adapted from DynamicRust (AndrewNg/AndrewQng, GPL-3.0), src/lyrics.rs
//! "Credit & Notice Filtering", modified 2026-12-08: tag lists merged with this
//! crate's former NetEase-only list.

const WRITER_TAGS: &[&str] = &[
    "词", "詞", "作词", "作詞", "曲", "作曲", "词曲", "詞曲", "作词作曲", "作詞作曲",
    "writtenby", "lyricsby", "composedby", "lyricist", "composer",
];

const CREDIT_TAGS: &[&str] = &[
    "编曲", "編曲", "和声", "和聲", "混音", "吉他", "制作人", "製作人", "演唱", "原唱", "翻唱",
    "后期", "後期", "和音", "录音", "錄音", "策划", "策劃", "伴奏", "美工", "海报", "海報", "旁白",
    "母带", "母帶", "监制", "監製", "出品",
    "producedby", "arrangedby", "mixing", "mastering", "vocal", "vocals", "guitar", "bass",
    "drums", "producer", "arranger",
];

const CREDIT_SUFFIXES: &[char] = &['词', '詞', '曲', '声', '聲', '音'];

/// `"name : rest"` / `"name：rest"` with both sides non-empty.
fn split_label(t: &str) -> Option<(&str, &str)> {
    let i = t.find([':', '：'])?;
    let sep = t[i..].chars().next()?.len_utf8();
    let (name, rest) = (&t[..i], t[i + sep..].trim_start());
    (!name.is_empty() && !rest.is_empty()).then_some((name, rest))
}

fn is_credit_tag(t: &str) -> bool {
    WRITER_TAGS.contains(&t) || CREDIT_TAGS.contains(&t) || (t.chars().count() <= 4 && t.ends_with(CREDIT_SUFFIXES))
}

fn is_credit_label(t: &str) -> bool {
    let n: String = t.to_lowercase().split_whitespace().collect();
    if WRITER_TAGS.contains(&n.as_str()) || CREDIT_TAGS.contains(&n.as_str()) {
        return true;
    }
    let no_latin: String = n.chars().filter(|c| !c.is_ascii_lowercase()).collect();
    let pieces: Vec<&str> = no_latin
        .split(['/', '&', '、', ',', '，', '・', '·'])
        .filter(|s| !s.is_empty())
        .collect();
    !pieces.is_empty() && pieces.iter().all(|p| is_credit_tag(p))
}

/// Non-lyric credit lines (`"作词 : …"`, `"Written by: …"`) and NetEase notices.
pub fn is_credit_or_notice_line(text: &str) -> bool {
    let t = text.trim();
    if t.contains("纯音乐，请欣赏") || t.contains("純音樂，請欣賞") {
        return true;
    }
    split_label(t).is_some_and(|(name, _)| name.contains("版权") || is_credit_label(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credit_lines() {
        for t in [
            "作词 : X",
            "作曲：Y",
            "Written by: A",
            "Lyrics by: B",
            "Producer：C",
            "编曲 : D",
            "Composer: Z",
            "监制 : E",
            "纯音乐，请欣赏",
        ] {
            assert!(is_credit_or_notice_line(t), "{t}");
        }
        for t in ["Love: is all you need", "Hello world", "Baby: come back", "Hello: world is mine", "plain"] {
            assert!(!is_credit_or_notice_line(t), "{t}");
        }
    }
}
