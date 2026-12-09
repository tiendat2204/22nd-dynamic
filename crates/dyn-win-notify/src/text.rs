//! Pure text helpers: sanitising notification text, brand classification and
//! browser tab-title parsing (`"(3) Instagram - Google Chrome"`).
//!
//! The app name is classified before the title / body, so a Discord toast that mentions
//! "threads" stays Discord.

/// Collapses control characters and runs of whitespace to one space, trims, and caps the
/// result at `max_chars` characters.
pub(crate) fn sanitize(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars * 4));
    let mut prev_space = false;
    let mut count = 0usize;
    for ch in raw.chars() {
        let ch = if ch.is_control() || ch.is_whitespace() { ' ' } else { ch };
        if ch == ' ' {
            if prev_space || out.is_empty() {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        out.push(ch);
        count += 1;
        if count >= max_chars {
            break;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Fingerprint of a notification's text, for dedupe.
pub(crate) fn hash_text(a: &str, b: &str, c: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    a.hash(&mut h);
    0xffu8.hash(&mut h);
    b.hash(&mut h);
    0xffu8.hash(&mut h);
    c.hash(&mut h);
    h.finish()
}

/// ASCII case-insensitive substring test (non-ASCII bytes compare exactly).
pub(crate) fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    !n.is_empty() && n.len() <= h.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// How a banner from some app should look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BrandStyle {
    /// `0xRRGGBB`.
    pub accent: u32,
    /// Short glyph for the badge.
    pub badge: &'static str,
    /// A well-known brand that should replace the raw app name (a Chrome toast from
    /// instagram.com shows as "Instagram").
    pub brand: Option<&'static str>,
}

/// Known brands in match order: Threads before Instagram (Threads toasts mention
/// Instagram), Messenger before Facebook.
const BRANDS: [(&[&str], BrandStyle); 10] = [
    (&["threads"], brand(0xE2E8F0, "@", "Threads")),
    (&["instagram"], brand(0xE1306C, "IG", "Instagram")),
    (&["messenger"], brand(0xA033FF, "M", "Messenger")),
    (&["facebook"], brand(0x1877F2, "f", "Facebook")),
    (&["zalo"], brand(0x0068FF, "Z", "Zalo")),
    (&["discord"], brand(0x5865F2, "D", "Discord")),
    (&["telegram"], brand(0x26A5E4, "TG", "Telegram")),
    (&["whatsapp"], brand(0x25D366, "WA", "WhatsApp")),
    (&["tiktok"], brand(0xFE2C55, "TT", "TikTok")),
    (&["youtube"], brand(0xFF0033, "YT", "YouTube")),
];

const fn brand(accent: u32, badge: &'static str, name: &'static str) -> BrandStyle {
    BrandStyle { accent, badge, brand: Some(name) }
}

/// Brands whose browser tabs show an unread count as `"(N) …"`, in match order.
const TAB_BRANDS: [&str; 8] =
    ["Threads", "Instagram", "Messenger", "Facebook", "Zalo", "Discord", "WhatsApp", "Telegram"];

/// Picks the brand style for a notification.
pub(crate) fn classify_brand(app_name: &str, title: &str, body: &str) -> BrandStyle {
    // An app that is itself a known brand wins over whatever its text mentions.
    if let Some(style) = BRANDS.iter().find(|(needles, _)| needles.iter().any(|n| contains_ascii_ci(app_name, n))) {
        return style.1;
    }
    let has = |needle: &str| {
        contains_ascii_ci(app_name, needle) || contains_ascii_ci(title, needle) || contains_ascii_ci(body, needle)
    };
    if let Some(style) = BRANDS.iter().find(|(needles, _)| needles.iter().any(|n| has(n))) {
        return style.1;
    }
    let generic = |accent, badge| BrandStyle { accent, badge, brand: None };
    if has("gmail") || has("mail") || has("outlook") {
        return generic(0xEA4335, "M");
    }
    if has("chrome") {
        return generic(0x4285F4, "C");
    }
    if has("edge") {
        return generic(0x0078D4, "E");
    }
    let lower = |s: &str| s.to_lowercase();
    if has("coccoc") || lower(app_name).contains("cốc cốc") || lower(title).contains("cốc cốc") {
        return generic(0x34D399, "CC");
    }
    generic(0x38BDF8, "!")
}

/// Drops the browser name (and "Audio playing") from a window or tab title.
pub(crate) fn strip_browser_suffix(raw: &str) -> String {
    const SUFFIXES: [&str; 9] = [
        " - Google Chrome",
        " - Microsoft",
        " - Cốc Cốc",
        " - Brave",
        " — Mozilla Firefox",
        " - Opera",
        " — Zen Browser",
        " - Audio playing",
        " - Đang phát âm thanh",
    ];
    let mut s = raw;
    for suffix in SUFFIXES {
        if let Some(i) = s.find(suffix) {
            s = &s[..i];
        }
    }
    strip_memory_usage(s).trim().to_string()
}

/// Drops a tab hover card's `" - Memory usage - 21.5 MB"` (any language: a label segment
/// followed by a size segment) and anything after it.
fn strip_memory_usage(s: &str) -> &str {
    let is_size = |seg: &str| {
        let seg = seg.trim();
        let Some(num) = ["KB", "MB", "GB"].iter().find_map(|u| {
            seg.len().checked_sub(u.len()).filter(|&i| seg.is_char_boundary(i) && seg[i..].eq_ignore_ascii_case(u)).map(|i| &seg[..i])
        }) else {
            return false;
        };
        let num = num.trim_end();
        !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    };
    let cuts: Vec<usize> = s.match_indices(" - ").map(|(i, _)| i).collect();
    for (k, &label_at) in cuts.iter().enumerate() {
        let Some(&size_at) = cuts.get(k + 1) else { break };
        let size_end = cuts.get(k + 2).copied().unwrap_or(s.len());
        if is_size(&s[size_at + 3..size_end]) {
            return &s[..label_at];
        }
    }
    s
}

/// A browser tab showing an unread count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SocialUnread {
    pub brand: &'static str,
    pub count: u32,
    /// The tab title without the count and browser suffix.
    pub title: String,
}

/// Parses a browser window or tab title like `"(2) Threads"`, `"(9+) Messenger"`.
pub(crate) fn parse_social_tab_unread(raw_title: &str) -> Option<SocialUnread> {
    let trimmed = raw_title.trim();
    let inner = trimmed.strip_prefix('(')?;
    let close = inner.find(')')?;
    let count: u32 = inner[..close].trim().trim_end_matches('+').parse().ok()?;
    if count == 0 {
        return None;
    }
    let rest = inner[close + 1..].trim();
    let brand = TAB_BRANDS.into_iter().find(|b| contains_ascii_ci(rest, b))?;
    Some(SocialUnread { brand, count, title: strip_browser_suffix(rest) })
}

/// The tab title says nothing beyond the brand (`"Instagram"`), so a change to it is not news.
pub(crate) fn is_generic_brand_title(brand: &str, clean_tab: &str) -> bool {
    let t = clean_tab.trim();
    t.is_empty() || t.eq_ignore_ascii_case(brand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_collapses_whitespace_and_controls() {
        assert_eq!(sanitize("  Hello\n\n world\t! ", 100), "Hello world !");
        assert_eq!(sanitize("\u{0}\u{1}", 10), "");
        assert_eq!(sanitize("", 10), "");
        assert_eq!(sanitize("a\r\nb", 10), "a b");
    }

    #[test]
    fn sanitize_caps_characters_not_bytes() {
        assert_eq!(sanitize("abcdef", 3), "abc");
        assert_eq!(sanitize("Xin chào bạn", 6), "Xin ch");
        assert_eq!(sanitize("Nguyễn Văn", 6), "Nguyễn");
        // the cut lands on a space: no trailing space
        assert_eq!(sanitize("ab cd", 3), "ab");
    }

    #[test]
    fn hash_text_separates_fields() {
        assert_eq!(hash_text("a", "b", "c"), hash_text("a", "b", "c"));
        assert_ne!(hash_text("ab", "", "c"), hash_text("a", "b", "c"));
        assert_ne!(hash_text("a", "b", "c"), hash_text("a", "b", "d"));
    }

    #[test]
    fn contains_ascii_ci_basics() {
        assert!(contains_ascii_ci("Google CHROME", "chrome"));
        assert!(!contains_ascii_ci("chr", "chrome"));
        assert!(!contains_ascii_ci("anything", ""));
        assert!(contains_ascii_ci("Cốc Cốc Zalo", "zalo"));
    }

    #[test]
    fn classify_known_brands() {
        let c = classify_brand("Google Chrome", "Instagram", "new message");
        assert_eq!(c, BrandStyle { accent: 0xE1306C, badge: "IG", brand: Some("Instagram") });
        assert_eq!(classify_brand("Zalo", "Nguyen", "hi").brand, Some("Zalo"));
        assert_eq!(classify_brand("Discord", "Server", "").brand, Some("Discord"));
        assert_eq!(classify_brand("Telegram Desktop", "x", "").brand, Some("Telegram"));
        assert_eq!(classify_brand("WhatsApp", "x", "").brand, Some("WhatsApp"));
        assert_eq!(classify_brand("x", "TikTok", "").brand, Some("TikTok"));
        assert_eq!(classify_brand("x", "", "youtube.com").brand, Some("YouTube"));
        assert_eq!(classify_brand("x", "INSTAGRAM", "").brand, Some("Instagram"));
    }

    #[test]
    fn classify_order_threads_before_instagram_messenger_before_facebook() {
        assert_eq!(classify_brand("Google Chrome", "threads.net", "via Instagram").brand, Some("Threads"));
        assert_eq!(classify_brand("Google Chrome", "Messenger", "Facebook").brand, Some("Messenger"));
    }

    #[test]
    fn classify_app_name_wins_over_text() {
        // DR would call these Threads / Facebook from the text.
        assert_eq!(classify_brand("Discord", "New threads in #general", "").brand, Some("Discord"));
        assert_eq!(classify_brand("Zalo", "An", "facebook.com/link").brand, Some("Zalo"));
    }

    #[test]
    fn classify_generic_apps() {
        let mail = classify_brand("Mail", "Invoice", "");
        assert_eq!((mail.accent, mail.badge, mail.brand), (0xEA4335, "M", None));
        assert_eq!(classify_brand("Google Chrome", "Build done", "").badge, "C");
        assert_eq!(classify_brand("Microsoft Edge", "x", "").badge, "E");
        assert_eq!(classify_brand("Cốc Cốc", "x", "").badge, "CC");
        assert_eq!(classify_brand("Some App", "x", "y"), BrandStyle { accent: 0x38BDF8, badge: "!", brand: None });
    }

    #[test]
    fn strip_browser_suffixes() {
        assert_eq!(strip_browser_suffix("(3) Instagram - Google Chrome"), "(3) Instagram");
        assert_eq!(strip_browser_suffix("Zalo - Cốc Cốc"), "Zalo");
        assert_eq!(strip_browser_suffix("Discord — Mozilla Firefox"), "Discord");
        assert_eq!(strip_browser_suffix("YouTube - Audio playing - Google Chrome"), "YouTube");
        assert_eq!(strip_browser_suffix("Messenger - Personal - Microsoft\u{200b} Edge"), "Messenger - Personal");
        assert_eq!(strip_browser_suffix("  Plain title "), "Plain title");
    }

    #[test]
    fn strips_tab_memory_usage_in_any_language() {
        // Edge / Chrome tab names (seen live) carry the hover card's memory figure, which
        // changes every scan: it must not look like a new title.
        assert_eq!(strip_browser_suffix("(3) Instagram - Memory usage - 21.5 MB"), "(3) Instagram");
        assert_eq!(strip_browser_suffix("Zalo - Mức sử dụng bộ nhớ - 1,2 GB"), "Zalo");
        assert_eq!(strip_browser_suffix("Discord - Speicherverbrauch - 300 MB - Audio playing"), "Discord");
        // a real title that merely ends in a size stays
        assert_eq!(strip_browser_suffix("Backup 2 GB"), "Backup 2 GB");
        assert_eq!(
            parse_social_tab_unread("(3) Instagram - Memory usage - 21.5 MB"),
            unread("Instagram", 3, "Instagram")
        );
    }

    fn unread(brand: &'static str, count: u32, title: &str) -> Option<SocialUnread> {
        Some(SocialUnread { brand, count, title: title.into() })
    }

    #[test]
    fn parses_social_unread_titles() {
        assert_eq!(parse_social_tab_unread("(2) Threads"), unread("Threads", 2, "Threads"));
        assert_eq!(parse_social_tab_unread("(9+) Messenger - Google Chrome"), unread("Messenger", 9, "Messenger"));
        assert_eq!(parse_social_tab_unread("(1) Facebook"), unread("Facebook", 1, "Facebook"));
        assert_eq!(parse_social_tab_unread("(3) Zalo - Cốc Cốc"), unread("Zalo", 3, "Zalo"));
        assert_eq!(
            parse_social_tab_unread("  (12) Instagram • Chats "),
            unread("Instagram", 12, "Instagram • Chats")
        );
        assert_eq!(
            parse_social_tab_unread("(1) Nguyễn Văn A - Messenger"),
            unread("Messenger", 1, "Nguyễn Văn A - Messenger")
        );
        assert_eq!(
            parse_social_tab_unread("(5) Discord | #general | Server"),
            unread("Discord", 5, "Discord | #general | Server")
        );
        assert_eq!(parse_social_tab_unread("(4) WhatsApp"), unread("WhatsApp", 4, "WhatsApp"));
    }

    #[test]
    fn rejects_non_social_or_malformed_titles() {
        assert_eq!(parse_social_tab_unread("(0) Instagram"), None);
        assert_eq!(parse_social_tab_unread("Instagram"), None);
        assert_eq!(parse_social_tab_unread("(abc) Instagram"), None);
        assert_eq!(parse_social_tab_unread("(4) Inbox - Gmail"), None);
        assert_eq!(parse_social_tab_unread("("), None);
        assert_eq!(parse_social_tab_unread("()"), None);
        assert_eq!(parse_social_tab_unread("(3 Instagram"), None);
    }

    #[test]
    fn generic_brand_titles() {
        assert!(is_generic_brand_title("Instagram", "instagram"));
        assert!(is_generic_brand_title("Instagram", "  "));
        assert!(!is_generic_brand_title("Instagram", "Instagram • Chats"));
    }
}
