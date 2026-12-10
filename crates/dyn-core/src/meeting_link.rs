//! Find the join link of a calendar event: the meeting-provider URL
//! catalogue and the candidate ranking of MeetingBar (leits/MeetingBar,
//! Apache-2.0: `MeetingBar/Meetings/MeetingProvider.swift` and
//! `MeetingLinkDetector.swift`), ported to Rust.
//!
//! Changes from the Swift original: providers are a table here (no icons,
//! opening modes, custom regexes or Google `authuser`); the one lookahead
//! (Clari Copilot) is checked by hand and the one possessive quantifier
//! (Suit Conference) is a plain `*`, because the `regex` crate has neither;
//! the `<script>` / `<style>` back-reference is two patterns.
//!
//! Pure: [`detect`] takes the event's fields as text and returns the best
//! link. No I/O.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

/// A meeting service the catalogue knows.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Provider {
    /// MeetingBar's `MeetingServices` raw value ("Zoom", "Google Meet").
    pub name: &'static str,
    /// URL pattern (`regex` syntax).
    pattern: &'static str,
    /// Ranking tier: 0 conferencing, 1 content (YouTube, Vimeo), 2 generic.
    tier: u8,
}

const fn p(name: &'static str, pattern: &'static str) -> Provider {
    Provider { name, pattern, tier: 0 }
}

const fn content(name: &'static str, pattern: &'static str) -> Provider {
    Provider { name, pattern, tier: 1 }
}

/// The catalogue, in MeetingBar's order (`MeetingProvider.all`, providers
/// without a URL pattern left out).
pub static PROVIDERS: &[Provider] = &[
    p("Google Meet", r"https?://meet.google.com/(_meet/)?[a-z-]+"),
    p("Proton Meet", r"https?://meet\.proton\.me/join/[A-Za-z0-9-]+(?:[?#][^\s]*)?"),
    p("Google Meet Stream", r"https?://stream\.meet\.google\.com/stream/[a-z0-9-]+"),
    p("Google Hangouts", r"https?://hangouts\.google\.com/[^\s]*"),
    p("Google Duo", r"https?://duo\.app\.goo\.gl/[^\s]*"),
    p(
        "Zoom",
        r"https:\/\/(?:[a-zA-Z0-9\-.]+)?zoom(-x)?\.(?:us|com|com\.cn|de)\/(?:my|[a-z]{1,2}|webinar)\/[-a-zA-Z0-9()@:%_\+.~#?&=\/]*",
    ),
    p("Zoom native", r"zoommtg://([a-z0-9\-.]+)?zoom(-x)?\.(?:us|com|com\.cn|de)/join[-a-zA-Z0-9()@:%_\+.~#?&=\/]*"),
    p("ZoomGov", r"https?://([a-z0-9.]+)?zoomgov\.com/j/[-a-zA-Z0-9()@:%_\+.~#?&=/]+"),
    p("Reclaim.ai", r"https?://reclaim\.ai/z/[A-Za-z0-9./]+"),
    p(
        "Microsoft Teams",
        r"https?://((gov\.)?teams\.microsoft\.(com|us)|teams\.live\.com)/(l/meetup-join/[a-zA-Z0-9_%\/=\-\+\.?]+(?:&[^\s]+)?|meet/\d+\?p=[A-Za-z0-9_\-]+(?:&[^\s]+)?)",
    ),
    p(
        "Cisco Webex",
        r"https?://(?:[A-Za-z0-9-]+\.)?webex\.com(?:(?:/[-A-Za-z0-9]+/j\.php\?MTID=[A-Za-z0-9]+(?:&\S*)?)|(?:/(?:meet|join)/[A-Za-z0-9\-._@]+(?:\?\S*)?))",
    ),
    p("Jitsi", r"https?://meet\.jit\.si/[^\s]*"),
    p("Amazon Chime", r"https?://([a-z0-9\-.]+)?chime\.aws/[0-9]*"),
    p("Ring Central", r"https?://([a-z0-9.]+)?ringcentral\.com/[^\s]*"),
    p("GoToMeeting", r"https?://([a-z0-9.]+)?gotomeeting\.com/[^\s]*"),
    p("GoToWebinar", r"https?://([a-z0-9.]+)?gotowebinar\.com/[^\s]*"),
    p("BlueJeans", r"https?://([a-z0-9.]+)?bluejeans\.com/[^\s]*"),
    p("8x8", r"https?://8x8\.vc/[^\s]*"),
    p("Demio", r"https?://event\.demio\.com/[^\s]*"),
    p("Join.me", r"https?://join\.me/[^\s]*"),
    p("Whereby", r"https?://whereby\.com/[^\s]*"),
    p("Uber Conference", r"https?://uberconference\.com/[^\s]*"),
    p("Blizz", r"https?://go\.blizz\.com/[^\s]*"),
    p("Teamviewer Meeting", r"https?://go\.teamviewer\.com/[^\s]*"),
    p("VSee", r"https?://vsee\.com/[^\s]*"),
    p("StarLeaf", r"https?://meet\.starleaf\.com/[^\s]*"),
    p("Tencent VooV", r"https?://voovmeeting\.com/[^\s]*"),
    p("Facebook Workspace", r"https?://([a-z0-9\-.]+)?workplace\.com/groupcall/[^\s]+"),
    p("Lifesize", r"https?://call\.lifesizecloud\.com/[^\s]*"),
    p("Skype", r"https?://join\.skype\.com/[^\s]*"),
    p("Skype For Business", r"https?://meet\.lync\.com/[^\s]*"),
    p("Skype For Business (SH)", r"https?:\/\/(meet|join)\.[^\s]*\/[a-z0-9.]+/meet\/[A-Za-z0-9./]+"),
    p("Facetime", r"https://facetime\.apple\.com/join[^\s]*"),
    content("YouTube", r"https?://((www|m)\.)?(youtube\.com|youtu\.be)/[^\s]*"),
    p("Vonage Meetings", r"https?://meetings\.vonage\.com/[0-9]{9}"),
    p("Around", r"https?://(meet\.)?around\.co/[^\s]*"),
    p("Jam", r"https?://jam\.systems/[^\s]*"),
    p("Discord", r"(http|https|discord)://(www\.)?(canary\.)?discord(app)?\.([a-zA-Z]{2,})(.+)?"),
    p("Blackboard Collaborate", r"https?://us\.bbcollab\.com/[^\s]*"),
    p("CoScreen", r"https?://join\.coscreen\.co/[^\s]*"),
    p("Vowel", r"https?://([a-z0-9.]+)?vowel\.com/#/g/[^\s]*"),
    p("Zhumu", r"https://welink\.zhumu\.com/(?:j/[0-9]+(?:\?pwd=[A-Za-z0-9]+)?|wc/join/[0-9]+\?wpk=[A-Za-z0-9]+)"),
    p("Lark", r"https://vc\.larksuite\.com/j/[0-9]+"),
    p("Feishu", r"https://vc\.feishu\.cn/j/[0-9]+"),
    content("Vimeo", r"https://vimeo\.com/(showcase|event)/[0-9]+|https://venues\.vimeo\.com/[^\s]+"),
    p("oVice", r"https://([a-z0-9\-.]+)?ovice\.(in|com)/[^\s]*"),
    p("Luma", r"https://lu\.ma/join/[^\s]*"),
    p("Preply", r"https://preply\.com/[^\s]*"),
    p("UserZoom", r"https://go\.userzoom\.com/participate/[a-z0-9-]+"),
    p("Venue", r"https://app\.venue\.live/app/[^\s]*"),
    p("Teemyco", r"https://app\.teemyco\.com/room/[^\s]*"),
    p("Demodesk", r"https://demodesk\.com/[^\s]*"),
    p("Zoho Cliq", r"https://cliq\.zoho\.eu/meetings/[^\s]*"),
    p("Slack", r"https?://app\.slack\.com/huddle/[A-Za-z0-9./]+"),
    p("Gather", r"https?://app.gather.town/app/[A-Za-z0-9]+/[A-Za-z0-9_%\-]+\?(spawnToken|meeting)=[^\s]*"),
    p("Pop", r"https?://pop\.com/j/[0-9-]+"),
    p("Chorus", r"https?://go\.chorus\.ai/[^\s]+"),
    p("Gong", r"https?://([a-z0-9\-.]+)?join\.gong\.io/[^\s]+"),
    p("Livestorm", r"https?://app\.livestorm\.com/p/[^\s]+"),
    p("Tuple", r"https://tuple\.app/c/[^\s]*"),
    p("Pumble", r"https?://meet\.pumble\.com/[a-z-]+"),
    p("Suit Conference", r"https?://([a-z0-9.]+)?conference\.istesuit\.com/[^\s]*"),
    p("Doxy.me", r"https://([a-z0-9.]+)?doxy\.me/[^\s]*"),
    p("Cal Video", r"https?://app.cal\.com/video/[A-Za-z0-9./]+"),
    p("zm.page", r"https?://([a-zA-Z0-9.]+)\.zm\.page"),
    p("LiveKit Meet", r"https?://meet[a-zA-Z0-9.]*\.livekit\.io/rooms/[a-zA-Z0-9\-#]+"),
    p("Meetecho", r"https?://meetings\.conf\.meetecho\.com/.+"),
    p("StreamYard", r"https://(?:www\.)?streamyard\.com/(?:guest/)?([a-z0-9]{8,13})(?:/|\?[^ \n]*)?"),
    p("Riverside", r"https?://riverside\.(com|fm)/studio/[^\s]*"),
];

/// A link from the provider's own conference field that no pattern knows.
pub static OTHER: Provider = Provider { name: "Other", pattern: "", tier: 2 };

fn compiled() -> &'static [(&'static Provider, Regex)] {
    static RE: OnceLock<Vec<(&'static Provider, Regex)>> = OnceLock::new();
    RE.get_or_init(|| PROVIDERS.iter().map(|p| (p, Regex::new(p.pattern).expect("built-in meeting pattern"))).collect())
}

/// A join link and the service it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingLink {
    pub provider: &'static Provider,
    pub url: String,
}

/// Where a candidate came from; a higher priority wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The calendar's own conference field (Windows `OnlineMeetingLink`).
    ConferenceData,
    /// The event's URL field.
    EventUrl,
    Location,
    Notes,
    /// Notes after HTML stripping (only when that changed them).
    StrippedHtmlNotes,
}

impl Source {
    pub const fn priority(self) -> u8 {
        match self {
            Source::ConferenceData => 60,
            Source::EventUrl => 50,
            Source::Location => 40,
            Source::Notes => 30,
            Source::StrippedHtmlNotes => 20,
        }
    }
}

/// One link found in one field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub url: String,
    pub provider: &'static Provider,
    pub source: Source,
    /// Byte offset of the match in its field (ranking only).
    pub at: usize,
}

/// Longest part of a field that is scanned (bytes, cut on a character
/// boundary): calendar notes can be huge or hostile.
pub const FIELD_MAX: usize = 32 * 1024;
/// Most candidates kept per event (the rest are not ranked).
pub const CANDIDATES_MAX: usize = 64;

/// Schemes a join link may use (anything else — `javascript:`, `file:`,
/// `ms-msdt:`, `search-ms:` … — is never opened).
pub const JOIN_SCHEMES: [&str; 7] = ["http", "https", "zoommtg", "zoomus", "msteams", "facetime", "discord"];

/// Whether `url` may be handed to the system's default handler: a scheme
/// from [`JOIN_SCHEMES`] (any case), something after it, and no whitespace or
/// control characters anywhere.
pub fn safe_join_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    !rest.is_empty() && JOIN_SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(scheme))
}

/// `s` cut to at most `max` bytes on a character boundary.
pub fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The best join link of an event, if any (MeetingBar's `MeetingLinkDetector.detect`).
pub fn detect(conference: Option<&str>, event_url: Option<&str>, location: Option<&str>, notes: Option<&str>) -> Option<MeetingLink> {
    candidates(conference, event_url, location, notes).into_iter().next().map(|c| MeetingLink { provider: c.provider, url: c.url })
}

/// Every link found, best first, one per URL (`allCandidates`). Each field
/// is scanned up to [`FIELD_MAX`]; at most [`CANDIDATES_MAX`] are kept. The
/// conference field's link counts only when it passes [`safe_join_url`]
/// after unwrapping (the catalogue's own patterns only match safe schemes).
pub fn candidates(conference: Option<&str>, event_url: Option<&str>, location: Option<&str>, notes: Option<&str>) -> Vec<Candidate> {
    let mut c = Vec::new();
    if let Some(url) = conference.map(|u| clip(u, FIELD_MAX).trim()).filter(|u| !u.is_empty()) {
        let url = cleanup_redirects(url);
        if safe_join_url(&url) {
            let provider = detect_in(&url).map_or(&OTHER, |l| l.provider);
            c.push(Candidate { url, provider, source: Source::ConferenceData, at: 0 });
        }
    }
    if let Some(u) = event_url {
        scan(clip(u, FIELD_MAX), Source::EventUrl, &mut c);
    }
    if let Some(l) = location {
        scan(clip(l, FIELD_MAX), Source::Location, &mut c);
    }
    if let Some(n) = notes {
        let n = clip(n, FIELD_MAX);
        scan(n, Source::Notes, &mut c);
        let stripped = strip_html(n);
        if stripped != n {
            scan(&stripped, Source::StrippedHtmlNotes, &mut c);
        }
    }
    ranked(c)
}

/// The first catalogue match in `text` (redirects unwrapped), in catalogue
/// order (MeetingBar's `detectMeetingLink` without custom patterns).
pub fn detect_in(raw: &str) -> Option<MeetingLink> {
    let text = cleanup_redirects(clip(raw, FIELD_MAX));
    if !text.contains("://") {
        return None;
    }
    compiled().iter().find_map(|(p, re)| re.find(&text).map(|m| MeetingLink { provider: p, url: m.as_str().to_string() }))
}

/// Catalogue matches in one field, appended to `out` while it has room.
fn scan(raw: &str, source: Source, out: &mut Vec<Candidate>) {
    if out.len() >= CANDIDATES_MAX {
        return;
    }
    let text = cleanup_redirects(raw);
    if !text.contains("://") {
        return;
    }
    for (p, re) in compiled() {
        for m in re.find_iter(&text) {
            if out.len() >= CANDIDATES_MAX {
                return;
            }
            out.push(Candidate { url: m.as_str().to_string(), provider: p, source, at: m.start() });
        }
    }
}

// ---------------------------------------------------------------- ranking

/// Best first, deduplicated by URL (`MeetingLinkCandidatePolicy.ranked`):
/// source priority, then service tier, then the service's first appearance
/// in its field, then the longer URL (a Zoom link with its `pwd`), then the URL.
pub fn ranked(candidates: Vec<Candidate>) -> Vec<Candidate> {
    // One per URL: the best of its duplicates (hash map: linear in the candidates).
    let pos = positions(&candidates);
    let mut best: HashMap<String, Candidate> = HashMap::with_capacity(candidates.len());
    for c in candidates {
        match best.get(&c.url) {
            Some(b) if order(b, &c, &pos) != Ordering::Greater => {}
            _ => {
                best.insert(c.url.clone(), c);
            }
        }
    }
    let mut deduped: Vec<Candidate> = best.into_values().collect();
    let pos = positions(&deduped);
    deduped.sort_by(|a, b| order(a, b, &pos));
    deduped
}

type Positions = HashMap<(Source, &'static str), usize>;

/// Earliest match offset per (source, service).
fn positions(c: &[Candidate]) -> Positions {
    let mut out: Positions = HashMap::new();
    for x in c {
        let at = out.entry((x.source, x.provider.name)).or_insert(x.at);
        *at = (*at).min(x.at);
    }
    out
}

fn order(a: &Candidate, b: &Candidate, pos: &Positions) -> Ordering {
    let group = |c: &Candidate| pos.get(&(c.source, c.provider.name)).copied().unwrap_or(c.at);
    b.source
        .priority()
        .cmp(&a.source.priority())
        .then(a.provider.tier.cmp(&b.provider.tier))
        .then(group(a).cmp(&group(b)))
        .then(b.url.len().cmp(&a.url.len()))
        .then(a.url.cmp(&b.url))
}

// ---------------------------------------------------------------- cleanups

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("built-in pattern"))
}

/// Outlook SafeLinks: the encoded `url` value is the target.
fn safelink() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    regex(
        &R,
        r#"https://[^\s/?#"'<>]+\.safelinks\.protection\.outlook\.com/[^\s"'<>]*?[?&](?:amp;)?url=([^\s&"'<>]+)(?:&(?:amp;)?[A-Za-z][A-Za-z0-9_]*=[^\s&"'<>]*)*"#,
    )
}

/// Google Calendar's `google.<tld>/url?q=<target>` redirect.
fn google_redirect() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    regex(&R, r#"https://(?:www\.)?google\.[a-z]{2,}(?:\.[a-z]{2,})?/url\?q=([^\s&"'<>]+)(?:&(?:amp;)?[A-Za-z][A-Za-z0-9_]*=[^\s&"'<>]*)*"#)
}

/// Clari Copilot's Meet wrapper; the lookahead `(?=$|[?#\s"'<>])` is
/// checked by hand in [`cleanup_clari`].
fn clari() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    regex(&R, r"https?://go\.copilot\.clari\.com/hangout/([a-z]{3}-[a-z]{4}-[a-z]{3})/?")
}

/// Unwrap SafeLinks and Google redirects to a fixed point (they can nest),
/// then Clari Copilot wrappers.
pub fn cleanup_redirects(raw: &str) -> String {
    let mut text = raw.to_string();
    for _ in 0..32 {
        let before = text.clone();
        for re in [safelink(), google_redirect()] {
            if let Some(t) = rewrite(&text, re) {
                text = t;
            }
        }
        if text == before {
            break;
        }
    }
    cleanup_clari(&text)
}

/// One pass: every decodable redirect replaced by its target; `None` when
/// nothing changed. A malformed escape skips that match only.
fn rewrite(text: &str, re: &Regex) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut did = false;
    for caps in re.captures_iter(text) {
        let (Some(full), Some(target)) = (caps.get(0), caps.get(1)) else { continue };
        let Some(decoded) = percent_decode(target.as_str()) else { continue };
        out.push_str(&text[copied..full.start()]);
        out.push_str(&decoded);
        copied = full.end();
        did = true;
    }
    if !did {
        return None;
    }
    out.push_str(&text[copied..]);
    (out != text).then_some(out)
}

fn cleanup_clari(text: &str) -> String {
    if !text.contains("go.copilot.clari.com") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for caps in clari().captures_iter(text) {
        let (Some(full), Some(code)) = (caps.get(0), caps.get(1)) else { continue };
        // The wrapper must end here: end of text, a query / fragment or a delimiter.
        let ends = text[full.end()..].chars().next().is_none_or(|c| matches!(c, '?' | '#' | '"' | '\'' | '<' | '>') || c.is_whitespace());
        if !ends {
            continue;
        }
        out.push_str(&text[copied..full.start()]);
        out.push_str("https://meet.google.com/");
        out.push_str(code.as_str());
        copied = full.end();
    }
    out.push_str(&text[copied..]);
    out
}

/// `%XX` decoding like Foundation's `removingPercentEncoding`: `None` for a
/// malformed escape or bytes that are not UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            let hi = b.get(i + 1).copied().and_then(hex)?;
            let lo = b.get(i + 2).copied().and_then(hex)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------- HTML notes

/// HTML notes to plain text (MeetingBar's `HTMLPlainText`): drop
/// `<script>` / `<style>`, block tags become line breaks, other tags go,
/// entities are decoded. Text without tags is returned as is.
pub fn strip_html(text: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static STYLE: OnceLock<Regex> = OnceLock::new();
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static ANY: OnceLock<Regex> = OnceLock::new();
    static TRAILING: OnceLock<Regex> = OnceLock::new();
    static BLANKS: OnceLock<Regex> = OnceLock::new();
    if !regex(&TAG, r"</?[A-z][ \t\S]*>").is_match(text) {
        return text.to_string();
    }
    let t = regex(&SCRIPT, r"(?is)<script\b[^>]*>.*?</script>").replace_all(text, "");
    let t = regex(&STYLE, r"(?is)<style\b[^>]*>.*?</style>").replace_all(&t, "");
    let t = regex(&BLOCK, r"(?i)<br\s*/?>|</p>|</div>|</li>|</tr>|</h[1-6]>|</blockquote>").replace_all(&t, "\n");
    let t = regex(&ANY, r"<[^>]+>").replace_all(&t, "");
    let t = decode_entities(&t);
    let t = regex(&TRAILING, r"[ \t]+\n").replace_all(&t, "\n");
    let t = regex(&BLANKS, r"\n{3,}").replace_all(&t, "\n\n");
    t.trim().to_string()
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        // `;` within the next 12 characters.
        let window: String = after.chars().take(12).collect();
        let decoded = window.find(';').and_then(|end| decode_entity(&window[..end]).map(|c| (c, end)));
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(e: &str) -> Option<char> {
    if let Some(num) = e.strip_prefix('#') {
        let v = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse::<u32>().ok()?,
        };
        return char::from_u32(v);
    }
    let c = match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '\u{00A9}',
        "reg" => '\u{00AE}',
        "trade" => '\u{2122}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "middot" => '\u{00B7}',
        "bull" => '\u{2022}',
        "euro" => '\u{20AC}',
        "pound" => '\u{00A3}',
        "deg" => '\u{00B0}',
        "times" => '\u{00D7}',
        _ => return latin1(e),
    };
    Some(c)
}

/// The Latin-1 accented-letter entities (`&eacute;` …).
fn latin1(e: &str) -> Option<char> {
    const NAMES: [&str; 62] = [
        "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave",
        "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "", "Oslash", "Ugrave", "Uacute",
        "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
        "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde", "ograve", "oacute", "ocirc",
        "otilde", "ouml", "", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute",
    ];
    if e.is_empty() {
        return None;
    }
    if e == "thorn" {
        return Some('\u{00FE}');
    }
    if e == "yuml" {
        return Some('\u{00FF}');
    }
    // U+00C0 … U+00FD in order (× and ÷ are the empty slots).
    NAMES.iter().position(|n| *n == e).and_then(|i| char::from_u32(0xC0 + i as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(url: &str) -> Option<&'static str> {
        detect_in(url).map(|l| l.provider.name)
    }

    fn safelink_of(url: &str) -> String {
        let enc: String = url.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        format!("https://nam11.safelinks.protection.outlook.com/?url={enc}")
    }

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(compiled().len(), PROVIDERS.len());
    }

    /// MeetingBar `MeetingLinkDetectionTests.meetings`.
    #[test]
    fn known_links_match_their_service() {
        let cases = [
            ("Zoom", "https://zoom.us/j/5551112222"),
            ("Zoom", "https://any-client.zoom-x.de/j/65194487075"),
            ("Zoom native", "zoommtg://zoom.us/join?confno=123456789&pwd=xxxx&zc=0&browser=chrome&uname=Betty"),
            ("Zoom native", "zoommtg://zoom-x.de/join?confno=123456789&pwd=xxxx&zc=0&browser=chrome&uname=Betty"),
            ("Around", "https://meet.around.co/r/kyafvk1b"),
            ("Blackboard Collaborate", "https://us.bbcollab.com/guest/C2419D0F68382D351B97376D6B47ABA2"),
            ("CoScreen", "https://join.coscreen.co/Eng-Leads/95RyHqtzn7EoQjQ19ju3"),
            ("oVice", "https://universeph-armynight.ovice.in/lobby/enter"),
            ("Facetime", "https://facetime.apple.com/join#v=1&p=AeVKu1rGEeyppwJC8kftBg&k=FrCNneouFgL26VdnDit78WHNoGjzZyteymBi1U5I23E"),
            ("Pop", "https://pop.com/j/810-218-630"),
            ("Gong", "https://join.gong.io/mycompany/ryker.morgan"),
            ("Chorus", "https://go.chorus.ai/1234567890"),
            ("Google Meet Stream", "https://stream.meet.google.com/stream/abc12ab1-abc1-1234-123a-a1234a1abc12"),
            ("UserZoom", "https://go.userzoom.com/participate/12345xxx-1000-1234-1234-1234-12345xxx"),
            ("Slack", "https://app.slack.com/huddle/T01ABCDEFGH/C02ABCDEFGH"),
            ("Gather", "https://app.gather.town/app/1a2S3d4F5G/1a2S-3d%204F_5G6h?spawnToken=1a2S3d4F5G"),
            ("Vimeo", "https://venues.vimeo.com/12345678/abcdef123"),
            ("Reclaim.ai", "https://reclaim.ai/z/T01ABCDEFGH/C02ABCDEFGH"),
            ("Tuple", "https://tuple.app/c/V1StGXR8_Z5jdHi6B"),
            ("Pumble", "https://meet.pumble.com/vly-hggs-xsn"),
            ("Suit Conference", "https://turkcell.conference.istesuit.com/username"),
            ("Doxy.me", "https://bbc.doxy.me/dr.who"),
            ("Cal Video", "https://app.cal.com/video/1de4BmdXEb983kIUHomUnA"),
            ("zm.page", "https://meetingbar.zm.page"),
            ("LiveKit Meet", "https://meet.staging.livekit.io/rooms/of4q-y10s"),
            ("Meetecho", "https://meetings.conf.meetecho.com/ietf122/?session=34071"),
            ("Cisco Webex", "https://yourmeetingsite.webex.com/meet/username"),
            ("Cisco Webex", "https://yourmeetingsite.webex.com/yourbusinessID/j.php?MTID=aO5678eFGH"),
            ("StreamYard", "https://streamyard.com/guest/u6qes7i8cj?utm_source=test"),
            ("Microsoft Teams", "https://teams.live.com/meet/9425716001426?p=0SystrMw2goKHi8LK6"),
            ("Google Meet", "https://meet.google.com/abc-defg-hij"),
            ("Proton Meet", "https://meet.proton.me/join/id-FRMQ717ZMW#pwd-GoslDQl8D7mu"),
            ("ZoomGov", "https://www.zoomgov.com/j/16111111111?pwd=abc+DEF/123"),
            ("Zhumu", "https://welink.zhumu.com/wc/join/150525986?wpk=wcpk5b53"),
        ];
        for (service, url) in cases {
            let l = detect_in(url).unwrap_or_else(|| panic!("no match: {url}"));
            assert_eq!((l.provider.name, l.url.as_str()), (service, url));
        }
    }

    #[test]
    fn teams_variants_and_non_meeting_pages() {
        for url in [
            "https://teams.microsoft.com/l/meetup-join/abc?context=xyz&anon=true",
            "https://teams.microsoft.com/meet/1234567890123?p=Aa1Bb2Cc3Dd4Ee5&anon=true",
            "https://gov.teams.microsoft.us/l/meetup-join/abc?context=xyz",
        ] {
            assert_eq!(detect_in(url).map(|l| (l.provider.name, l.url)), Some(("Microsoft Teams", url.to_string())));
        }
        for url in [
            "https://teams.microsoft.com/",
            "https://teams.microsoft.com/meet/1234567890123",
            "https://teams.microsoft.com/meet/channel?p=Aa1Bb2Cc3Dd4Ee5",
            "https://welink.zhumu.com/wc/join/150525986",
            "https://www.zoomgov.com/j/",
        ] {
            assert_eq!(name(url), None, "{url}");
        }
    }

    #[test]
    fn source_priority_then_tier_then_length() {
        // Event URL beats location and notes.
        let l = detect(None, Some("https://us02web.zoom.us/j/12345"), Some("https://meet.google.com/abc-defg-hij"), Some("https://teams.microsoft.com/l/meetup-join/abc"));
        assert_eq!(l.unwrap().provider.name, "Zoom");
        // The calendar's own conference link beats everything.
        let l = detect(Some("https://meet.google.com/abc-defg-hij"), Some("https://us02web.zoom.us/j/12345"), None, Some("Old: https://us02web.zoom.us/j/99999"));
        assert_eq!(l.unwrap().provider.name, "Google Meet");
        // Location beats notes.
        let l = detect(None, None, Some("https://meet.google.com/abc-defg-hij"), Some("https://us02web.zoom.us/j/1"));
        assert_eq!(l.unwrap().provider.name, "Google Meet");
        // Within notes: Meet beats an earlier, longer YouTube link.
        let l = detect(None, None, None, Some("Watch https://www.youtube.com/watch?v=dQw4w9WgXcQ-and-more then join https://meet.google.com/abc-defg-hij"));
        assert_eq!(l.unwrap().provider.name, "Google Meet");
        // Same service: the longer URL (with its password) wins.
        let l = detect(None, None, None, Some("Short https://us02web.zoom.us/j/12345\nFull https://us02web.zoom.us/j/12345?pwd=abcdef"));
        assert_eq!(l.unwrap().url, "https://us02web.zoom.us/j/12345?pwd=abcdef");
        // Same tier, different services: the first in the field wins.
        let l = detect(None, None, None, Some("https://teams.microsoft.com/l/meetup-join/abc then https://meet.google.com/abc-defg-hij"));
        assert_eq!(l.unwrap().provider.name, "Microsoft Teams");
        // An unknown conference link still counts (as "Other").
        let l = detect(Some("https://example.com/room/1"), None, None, Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(l.unwrap().provider.name, "Other");
        assert_eq!(detect(None, None, Some("Room 4.2"), Some("Bring snacks")), None);
    }

    #[test]
    fn ranked_lists_every_source_once() {
        let c = candidates(
            Some("https://meet.google.com/abc-defg-hij"),
            Some("https://us02web.zoom.us/j/12345?pwd=abcdef"),
            Some("https://teams.microsoft.com/l/meetup-join/location-link"),
            Some("Old reminder: https://us02web.zoom.us/j/99999 https://us02web.zoom.us/j/99999"),
        );
        let s: Vec<Source> = c.iter().map(|c| c.source).collect();
        assert_eq!(s, [Source::ConferenceData, Source::EventUrl, Source::Location, Source::Notes]);
    }

    #[test]
    fn unwraps_safelinks_google_redirects_and_clari() {
        let l = detect(None, None, None, Some(&format!("Join: {}", safelink_of("https://meet.google.com/abc-defg-hij")))).unwrap();
        assert_eq!((l.provider.name, l.url.as_str()), ("Google Meet", "https://meet.google.com/abc-defg-hij"));
        // Nested: a Google redirect around a SafeLink.
        let inner = safelink_of("https://us02web.zoom.us/j/123?pwd=X");
        let wrapped = format!("https://www.google.com/url?q={}&sa=D&source=calendar&usg=AOv", inner.replace('%', "%25").replace('?', "%3F").replace('=', "%3D"));
        assert_eq!(cleanup_redirects(&wrapped), "https://us02web.zoom.us/j/123?pwd=X");
        // A malformed escape leaves that link alone.
        assert_eq!(cleanup_redirects("https://www.google.com/url?q=%ZZ"), "https://www.google.com/url?q=%ZZ");
        assert_eq!(cleanup_redirects("x https://go.copilot.clari.com/hangout/abc-defg-hij y"), "x https://meet.google.com/abc-defg-hij y");
        // Not a bare Meet code: left alone.
        let longer = "https://go.copilot.clari.com/hangout/abc-defg-hijk";
        assert_eq!(cleanup_redirects(longer), longer);
    }

    #[test]
    fn only_safe_schemes_join() {
        for ok in ["https://meet.google.com/abc-defg-hij", "HTTPS://zoom.us/j/1", "zoommtg://zoom.us/join?confno=1", "msteams:/l/meetup-join/x", "facetime://x", "discord://discord.gg/x", "zoomus://x", "http://x"] {
            assert!(safe_join_url(ok), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "JavaScript://%0aalert(1)",
            "file:///etc/passwd",
            "ms-msdt:/id PCWDiagnostic",
            "search-ms:query=x&crumb=location:\\\\evil\\share",
            "https://meet.google.com/a b",
            "https://x\u{7}y",
            "https:",
            "",
            "meet.google.com/abc",
        ] {
            assert!(!safe_join_url(bad), "{bad:?}");
        }
        // The conference field is checked after unwrapping: a SafeLink around `file:` is dropped.
        let wrapped = safelink_of("file:///C:/Windows/System32/calc.exe");
        assert_eq!(cleanup_redirects(&wrapped), "file:///C:/Windows/System32/calc.exe");
        assert_eq!(detect(Some(&wrapped), None, None, None), None);
        assert_eq!(detect(Some("javascript:alert(1)"), None, None, Some("https://meet.google.com/abc-defg-hij")).unwrap().provider.name, "Google Meet");
        assert_eq!(detect(Some("ms-msdt:/id PCWDiagnostic"), None, None, None), None);
        assert_eq!(detect(Some("search-ms:query=x"), None, None, None), None);
        // An uppercase scheme is fine.
        assert_eq!(detect(Some("HTTPS://example.com/room"), None, None, None).unwrap().url, "HTTPS://example.com/room");
    }

    #[test]
    fn long_notes_are_bounded() {
        // ~2 MB of notes with thousands of links: clipped, capped, still quick.
        let many = "https://us02web.zoom.us/j/1234567 ".repeat(60_000);
        let t = std::time::Instant::now();
        let c = candidates(None, None, None, Some(&many));
        assert!(c.len() <= CANDIDATES_MAX);
        assert!(!c.is_empty());
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
        // A link past the scanned part is not seen.
        let late = format!("{}https://meet.google.com/abc-defg-hij", "x".repeat(FIELD_MAX + 10));
        assert_eq!(detect(None, None, None, Some(&late)), None);
        // Clipping keeps a character boundary.
        let s = "é".repeat(10);
        assert_eq!(clip(&s, 5), "éé");
        let uniq: String = (0..500).map(|i| format!("https://us02web.zoom.us/j/{i} ")).collect();
        assert_eq!(candidates(None, None, None, Some(&uniq)).len(), CANDIDATES_MAX);
    }

    #[test]
    fn html_notes() {
        let raw = "<p>&#x68;&#x74;&#x74;&#x70;&#x73;://meet.google.com/abc-defg-hij</p>";
        assert_eq!(detect_in(raw), None, "no link before decoding");
        let l = detect(None, None, None, Some(raw)).unwrap();
        assert_eq!((l.provider.name, l.url.as_str()), ("Google Meet", "https://meet.google.com/abc-defg-hij"));
        assert_eq!(strip_html("<style>p{}</style><b>Caf&eacute;</b><br>M&uuml;nchen &amp; co"), "Café\nMünchen & co");
        assert_eq!(strip_html("no tags & plain"), "no tags & plain");
        assert_eq!(percent_decode("%E2%9C%93ok"), Some("✓ok".into()));
        assert_eq!(percent_decode("%C3"), None);
    }
}
