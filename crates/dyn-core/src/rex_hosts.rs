//! Rex remote hosts, read-only: the other Rex servers the owner connects to
//! by label (`rex hosts --json`, `rex -S <label> …`).
//!
//! `rex hosts --json` (Rex 1.0; samples in `testdata/rex/`):
//! `{"home": {label, endpoint, this_machine, reached}, "hosts": [{id?,
//! label, endpoints[], host_id?, icon?, added_from?, source?, updated_at?}],
//! "warnings": []}`; `hosts` is empty (or `null`) without hosts. Labels are
//! unique ignoring case, at most 64 characters.
//!
//! A label is passed to the CLI as `-S <label>`, so only plain labels are
//! kept ([`valid_label`]): never one that starts with `-` (it would read as
//! a flag) and only `[A-Za-z0-9._-]` (no `:`, so it is never taken as an
//! address with a port, no spaces, quotes or path separators).

use serde_json::Value;

/// Longest label Rex allows.
pub const LABEL_MAX: usize = 64;
/// Most remote hosts watched at once (one `rex events` child each).
pub const WATCH_MAX: usize = 8;

/// A host label safe to pass as `-S <label>`.
pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= LABEL_MAX
        && !label.starts_with('-')
        && !label.starts_with('.')
        && label.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The hosts' labels from `rex hosts --json` (or `hosts.list`), in Rex's
/// order: invalid labels dropped, duplicates (ignoring case) kept once.
/// `None` when the text is not a hosts reply.
pub fn parse_hosts(json: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let hosts = v.get("hosts")?;
    let mut out: Vec<String> = Vec::new();
    for h in hosts.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(label) = h.get("label").and_then(Value::as_str) else { continue };
        if valid_label(label) && !out.iter().any(|l| l.eq_ignore_ascii_case(label)) {
            out.push(label.to_string());
        }
    }
    Some(out)
}

/// The enabled labels to watch: valid, once each (ignoring case), at most
/// [`WATCH_MAX`].
pub fn watch_list(enabled: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in enabled.iter().map(|l| l.trim()) {
        if valid_label(l) && !out.iter().any(|o| o.eq_ignore_ascii_case(l)) && out.len() < WATCH_MAX {
            out.push(l.to_string());
        }
    }
    out
}

/// A card's Rex name with the host after it: `api · studio-win`.
pub fn with_host(label: &str, host: &str) -> String {
    if label.is_empty() {
        host.to_string()
    } else {
        format!("{label} \u{00B7} {host}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_hosts_is_an_empty_list() {
        let real = include_str!("../testdata/rex/hosts_none.json");
        assert_eq!(parse_hosts(real), Some(vec![]));
        assert_eq!(parse_hosts(r#"{"hosts":null,"hash":"x"}"#), Some(vec![]));
        assert_eq!(parse_hosts("No hosts. Add one with: rex hosts add LABEL ENDPOINT"), None);
        assert_eq!(parse_hosts(r#"{"home":{}}"#), None);
    }

    #[test]
    fn labels_are_validated_and_deduplicated() {
        let doc = include_str!("../testdata/rex/hosts_doc.json");
        assert_eq!(parse_hosts(doc).unwrap(), ["studio-win", "attic"]);
    }

    #[test]
    fn label_rules() {
        for ok in ["studio", "studio-win", "a.b_c", "Box1"] {
            assert!(valid_label(ok), "{ok}");
        }
        let long = "x".repeat(65);
        for bad in ["", "-S", "--server=evil", "a b", "a:7297", "a/b", "a\"b", "é", ".hidden", "a;b", long.as_str()] {
            assert!(!valid_label(bad), "{bad}");
        }
        let many: Vec<String> = (0..20).map(|i| format!("h{i}")).collect();
        assert_eq!(watch_list(&many).len(), WATCH_MAX);
        assert_eq!(watch_list(&["Studio".into(), "studio".into(), "-x".into(), " attic ".into()]), ["Studio", "attic"]);
    }

    #[test]
    fn host_suffix() {
        assert_eq!(with_host("api", "studio-win"), "api · studio-win");
        assert_eq!(with_host("", "studio-win"), "studio-win");
    }
}
