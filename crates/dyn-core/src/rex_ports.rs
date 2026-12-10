//! Dev server ports in Rex terminals, read-only: parse what Rex reports
//! about the TCP ports programs in a block listen on, and track which ones
//! are new (a card: "localhost:5173 · Open").
//!
//! What Rex reports (API revision 31, Rex 1.0; samples in
//! `testdata/rex/`):
//! - `com.superlogical.terminal.ports` (block method): `{status, ports[],
//!   processes[], truncated?, id?}`. `status` is `ok`, `partial` (some
//!   processes could not be looked at: a missing port may still be open) or
//!   `unsupported`. Each port: `{port, address, protocol, first_seen_at,
//!   pid?}`; each process: `{pid, user_id, name, path?, argv0?, script?,
//!   cwd?, …}` (Rex never returns other arguments).
//! - `ports_changed` (block event): the same reply, the whole list, pushed
//!   when it changes ("call it once and then follow the ports_changed
//!   event"). The server scans in the background (every second while any
//!   terminal has output or input), at most one event a second per terminal.
//!
//! So nothing polls: the watcher seeds each block once (silently: a port
//! already open when watching began is not news) and follows the event.
//! Because a quiet terminal is scanned at most every 5 minutes, a program
//! starting in a block also gets three checks ([`PortNudges`]: +3 s, +10 s,
//! +30 s), then none until the next start.
//!
//! What counts as a dev server port ([`is_dev_port`]): TCP, bound to a
//! loopback or wildcard address (so `localhost` reaches it), and below the
//! dynamic range (49152+). The dynamic-range rule drops what tools open on
//! an ephemeral port: Claude Code's IDE bridge listens on 127.0.0.1:49xxx
//! in every block it runs in (seen live).
//!
//! The link a card opens is built here from the port number alone
//! ([`open_url`]): never from text Rex sent.

use std::collections::BTreeMap;

use serde_json::Value;

/// The first port of the dynamic (ephemeral) range: ports from here up are
/// not dev servers.
pub const DYNAMIC_FIRST: u16 = 49152;
/// Longest program name kept (characters).
pub const PROGRAM_MAX: usize = 24;

/// How complete a ports reply is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortsStatus {
    /// Every process in the terminal was looked at.
    #[default]
    Ok,
    /// Some could not be (any unknown value, too): a port missing from the
    /// reply may still be open.
    Partial,
    /// This server cannot list ports for this terminal.
    Unsupported,
}

/// One listening port, with the program that holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenPort {
    pub port: u16,
    /// The bound address, as Rex gives it (`127.0.0.1`, `::1`, `0.0.0.0`, `::`).
    pub address: String,
    /// The program's short name ([`program_label`]); empty when unknown.
    pub program: String,
}

/// A `ports` reply or `ports_changed` payload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortsReply {
    pub status: PortsStatus,
    /// TCP ports only, in Rex's order (by port, then address).
    pub ports: Vec<ListenPort>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The last path component without a script extension (`…/bin/vite.js` → `vite`).
fn base_name(p: &str) -> &str {
    let base = p.rsplit(['/', '\\']).next().unwrap_or(p);
    let base = base.strip_prefix('-').unwrap_or(base); // `-zsh` (a login shell)
    for ext in [".js", ".mjs", ".cjs", ".ts", ".py", ".rb", ".exe"] {
        if let Some(stem) = base.strip_suffix(ext).filter(|s| !s.is_empty()) {
            return stem;
        }
    }
    base
}

/// A process's short name: "use the first of script, argv0, and name that
/// is present" (Rex API docs), its last path component, one line, at most
/// [`PROGRAM_MAX`] characters.
pub fn program_label(process: &Value) -> String {
    let raw = ["script", "argv0", "name"].iter().map(|k| s(process, k)).find(|v| !v.trim().is_empty()).unwrap_or("");
    crate::rex::clean(base_name(raw.trim()), PROGRAM_MAX)
}

/// Parse a ports reply (the method's result or the event's payload).
pub fn parse_ports_value(v: &Value) -> PortsReply {
    let status = match s(v, "status") {
        "ok" => PortsStatus::Ok,
        "unsupported" => PortsStatus::Unsupported,
        _ => PortsStatus::Partial,
    };
    let programs: BTreeMap<i64, String> = v
        .get("processes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|p| Some((p.get("pid")?.as_i64()?, program_label(p)))).collect())
        .unwrap_or_default();
    let ports = v
        .get("ports")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|p| s(p, "protocol") == "tcp")
                .filter_map(|p| {
                    let port = u16::try_from(p.get("port")?.as_u64()?).ok()?;
                    let program = p.get("pid").and_then(Value::as_i64).and_then(|pid| programs.get(&pid).cloned()).unwrap_or_default();
                    Some(ListenPort { port, address: s(p, "address").to_string(), program })
                })
                .collect()
        })
        .unwrap_or_default();
    PortsReply { status, ports }
}

/// Parse the `com.superlogical.terminal.ports` result.
pub fn parse_ports(json: &str) -> Option<PortsReply> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.is_object().then(|| parse_ports_value(&v))
}

/// Parse one `rex events --json --all` line if it is a `ports_changed`
/// block event: (session id, block id, reply). Other lines are `None`
/// (cheaply: no JSON parse unless the line names the event).
pub fn parse_ports_event(line: &str) -> Option<(String, String, PortsReply)> {
    if !line.contains("\"ports_changed\"") {
        return None;
    }
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if s(&v, "type") != "session_event" {
        return None;
    }
    let payload = v.get("payload")?;
    let ev = payload.get("event")?;
    if s(ev, "type") != "block_event" {
        return None;
    }
    let ep = ev.get("payload")?;
    if s(ep, "name") != "ports_changed" {
        return None;
    }
    let (session, block) = (s(payload, "session_id"), s(ep, "block_id"));
    if session.is_empty() || block.is_empty() {
        return None;
    }
    Some((session.to_string(), block.to_string(), parse_ports_value(ep.get("payload")?)))
}

/// An address `localhost` reaches: loopback (`127.0.0.0/8`, `::1`) or every
/// interface (`0.0.0.0`, `::`).
pub fn local_address(a: &str) -> bool {
    matches!(a, "0.0.0.0" | "::" | "::1" | "localhost") || a.strip_prefix("127.").is_some_and(|r| r.split('.').count() == 3 && r.split('.').all(|o| o.parse::<u8>().is_ok()))
}

/// A port worth a card: in `1..49152`, on an address `localhost` reaches.
pub fn is_dev_port(p: &ListenPort) -> bool {
    p.port != 0 && p.port < DYNAMIC_FIRST && local_address(&p.address)
}

/// The only link a port card opens: built from the number, host fixed.
pub fn open_url(port: u16) -> Option<String> {
    (port != 0).then(|| format!("http://localhost:{port}/"))
}

/// A card action's port (`"5173"`): ASCII digits only, `1..=65535`.
pub fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u16>().ok().filter(|p| *p != 0)
}

/// A port a card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortCard {
    pub session_id: String,
    pub block_id: String,
    pub port: u16,
    /// The program holding it (`vite`, `Python`); may be empty.
    pub program: String,
    /// The Rex session / block name ([`crate::rex::display_label`]).
    pub label: String,
    /// The remote host's label (`rex -S <host>`), `None` on this machine.
    /// A remote port is shown without Open: `localhost` would be this Mac.
    pub host: Option<String>,
}

impl PortCard {
    /// Can the card open the port here (a local port)?
    pub fn openable(&self) -> bool {
        self.host.is_none()
    }

    /// The card's title: `localhost:5173`, or `studio-win:5173` for a remote host.
    pub fn title(&self) -> String {
        format!("{}:{}", self.host.as_deref().unwrap_or("localhost"), self.port)
    }

    /// The subtitle: program, then the Rex name (`vite · web`).
    pub fn subtitle(&self) -> String {
        let parts: Vec<&str> = [self.program.as_str(), self.label.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        parts.join(" \u{00B7} ")
    }

    /// The arbiter key of this (block, port).
    pub fn key(&self) -> u64 {
        crate::dev::key_of(&format!("port {} {}", self.block_id, self.port))
    }
}

/// What a ports update asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortOut {
    /// A dev server port opened: show its card once.
    Opened(PortCard),
    /// It closed (or its block went away): drop its card silently.
    Closed { block_id: String, port: u16 },
}

#[derive(Clone, Debug, Default)]
struct BlockPorts {
    session_id: String,
    /// Open dev ports → program.
    open: BTreeMap<u16, String>,
}

/// Tracks each block's open dev server ports.
#[derive(Clone, Debug, Default)]
pub struct PortBoard {
    blocks: BTreeMap<String, BlockPorts>,
}

/// A reply's dev ports, one entry per port (127.0.0.1 and ::1 are one).
fn dev_ports(reply: &PortsReply) -> BTreeMap<u16, String> {
    let mut m = BTreeMap::new();
    for p in reply.ports.iter().filter(|p| is_dev_port(p)) {
        let e = m.entry(p.port).or_insert_with(String::new);
        if e.is_empty() {
            e.clone_from(&p.program);
        }
    }
    m
}

impl PortBoard {
    pub fn new() -> Self {
        Self::default()
    }

    /// A block's first reply (watching began, or a new block): remembered,
    /// no cards.
    pub fn seed(&mut self, session_id: &str, block_id: &str, reply: &PortsReply) {
        if reply.status == PortsStatus::Unsupported {
            return;
        }
        self.blocks.insert(block_id.to_string(), BlockPorts { session_id: session_id.to_string(), open: dev_ports(reply) });
    }

    /// Is the block known (seeded or updated)?
    pub fn knows(&self, block_id: &str) -> bool {
        self.blocks.contains_key(block_id)
    }

    /// A `ports_changed`: ports that appeared are [`PortOut::Opened`]
    /// (`label` names the block); ports that went away are
    /// [`PortOut::Closed`]. A partial reply only adds (a missing port may
    /// still be open); an unsupported one changes nothing.
    pub fn update(&mut self, session_id: &str, block_id: &str, reply: &PortsReply, label: &str) -> Vec<PortOut> {
        let mut out = Vec::new();
        if reply.status == PortsStatus::Unsupported {
            return out;
        }
        let now = dev_ports(reply);
        let b = self.blocks.entry(block_id.to_string()).or_insert_with(|| BlockPorts { session_id: session_id.to_string(), ..Default::default() });
        b.session_id = session_id.to_string();
        if reply.status == PortsStatus::Ok {
            let gone: Vec<u16> = b.open.keys().filter(|p| !now.contains_key(p)).copied().collect();
            for port in gone {
                b.open.remove(&port);
                out.push(PortOut::Closed { block_id: block_id.to_string(), port });
            }
        }
        for (port, program) in now {
            if let std::collections::btree_map::Entry::Vacant(e) = b.open.entry(port) {
                e.insert(program.clone());
                out.push(PortOut::Opened(PortCard {
                    session_id: session_id.to_string(),
                    block_id: block_id.to_string(),
                    port,
                    program,
                    label: label.to_string(),
                    host: None,
                }));
            }
        }
        out
    }

    /// A block went away (closed, gone from a snapshot): its ports close.
    pub fn forget(&mut self, block_id: &str) -> Vec<PortOut> {
        self.blocks
            .remove(block_id)
            .map(|b| b.open.into_keys().map(|port| PortOut::Closed { block_id: block_id.to_string(), port }).collect())
            .unwrap_or_default()
    }

    /// Every block of a session that went away.
    pub fn forget_session(&mut self, session_id: &str) -> Vec<PortOut> {
        let ids: Vec<String> = self.blocks.iter().filter(|(_, b)| b.session_id == session_id).map(|(id, _)| id.clone()).collect();
        ids.iter().flat_map(|id| self.forget(id)).collect()
    }

    /// Drop the blocks `keep` rejects (gone from a snapshot).
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) -> Vec<PortOut> {
        let ids: Vec<String> = self.blocks.keys().filter(|id| !keep(id)).cloned().collect();
        ids.iter().flat_map(|id| self.forget(id)).collect()
    }
}

/// Seconds after a program starts in a block when its ports are asked for
/// (asking makes Rex scan at once; on its own it scans every second only
/// while a terminal has output, and at most every 5 minutes otherwise).
pub const NUDGES: [f64; 3] = [3.0, 10.0, 30.0];

/// A bounded back-off of ports checks after a program starts in a block:
/// [`NUDGES`], then nothing until the next start. No checks while nothing
/// starts (idle costs nothing); the pushed `ports_changed` stays the main path.
#[derive(Clone, Debug, Default)]
pub struct PortNudges {
    /// Block → (session, next step in [`NUDGES`], start time).
    pending: BTreeMap<String, (String, usize, f64)>,
}

impl PortNudges {
    pub fn new() -> Self {
        Self::default()
    }

    /// A program started in `block` at `now` (seconds, any monotonic clock):
    /// schedule its checks, unless some are pending already.
    pub fn started(&mut self, session_id: &str, block_id: &str, now: f64) {
        self.pending.entry(block_id.to_string()).or_insert_with(|| (session_id.to_string(), 0, now));
    }

    /// The block is back at its prompt or went away: no more checks.
    pub fn forget(&mut self, block_id: &str) {
        self.pending.remove(block_id);
    }

    /// When the next check is due.
    pub fn next_due(&self) -> Option<f64> {
        self.pending.values().map(|(_, step, t0)| t0 + NUDGES[*step]).reduce(f64::min)
    }

    /// The checks due at `now`: (session, block); each moves to its next
    /// step, or ends after the last.
    pub fn due(&mut self, now: f64) -> Vec<(String, String)> {
        let mut out = Vec::new();
        self.pending.retain(|block, (session, step, t0)| {
            if *t0 + NUDGES[*step] > now {
                return true;
            }
            out.push((session.clone(), block.clone()));
            *step += 1;
            *step < NUDGES.len()
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudges_back_off_and_stop() {
        let mut n = PortNudges::new();
        assert_eq!(n.next_due(), None, "idle: nothing scheduled");
        n.started("s", "b", 100.0);
        n.started("s", "b", 101.0); // A wrapper's child: no new schedule.
        assert_eq!(n.next_due(), Some(103.0));
        assert!(n.due(102.9).is_empty());
        for t in [103.0, 110.0, 130.0] {
            assert_eq!(n.due(t), [("s".to_string(), "b".to_string())]);
        }
        assert_eq!(n.next_due(), None, "three checks, then nothing");
        n.started("s", "b", 200.0);
        n.forget("b");
        assert_eq!(n.next_due(), None);
    }

    const REPLY: &str = include_str!("../testdata/rex/ports_reply.json");
    const IDLE: &str = include_str!("../testdata/rex/ports_idle.json");
    const EVENTS: &str = include_str!("../testdata/rex/ports_changed.jsonl");
    const SESSION: &str = "session:01a25ea2-0000-7000-8000-000000000001";
    const BLOCK: &str = "block:01a25e4c-0000-7000-8000-000000000002";

    #[test]
    fn parses_the_method_reply() {
        let r = parse_ports(REPLY).unwrap();
        assert_eq!(r.status, PortsStatus::Ok);
        assert_eq!(
            r.ports,
            [
                ListenPort { port: 5173, address: "127.0.0.1".into(), program: "Python".into() },
                ListenPort { port: 49191, address: "127.0.0.1".into(), program: "claude".into() },
            ]
        );
        assert!(is_dev_port(&r.ports[0]) && !is_dev_port(&r.ports[1]));
        // A block with only Claude Code's IDE bridge: nothing to show.
        assert!(parse_ports(IDLE).unwrap().ports.iter().all(|p| !is_dev_port(p)));
        assert_eq!(parse_ports("[]"), None);
        assert_eq!(parse_ports("not json"), None);
    }

    #[test]
    fn parses_the_event_and_ignores_other_lines() {
        let lines: Vec<&str> = EVENTS.lines().collect();
        let (s, b, open) = parse_ports_event(lines[0]).unwrap();
        assert_eq!((s.as_str(), b.as_str()), (SESSION, BLOCK));
        assert_eq!(open.ports.iter().map(|p| p.port).collect::<Vec<_>>(), [5173, 49191]);
        let (_, _, closed) = parse_ports_event(lines[1]).unwrap();
        assert_eq!(closed.ports.iter().map(|p| p.port).collect::<Vec<_>>(), [49191]);
        let other = r#"{"type":"session_event","payload":{"session_id":"s","event":{"type":"block_event","payload":{"block_id":"b","name":"process_changed","payload":{"note":"ports_changed"}}}}}"#;
        assert_eq!(parse_ports_event(other), None);
        assert_eq!(parse_ports_event(r#"{"type":"client_changed","payload":{}}"#), None);
    }

    #[test]
    fn a_port_shows_once_per_appearance_and_closes_silently() {
        let lines: Vec<&str> = EVENTS.lines().collect();
        let mut board = PortBoard::new();
        // Seeded with only the ephemeral port: no card.
        board.seed(SESSION, BLOCK, &parse_ports(IDLE).unwrap());
        let (s, b, open) = parse_ports_event(lines[0]).unwrap();
        let out = board.update(&s, &b, &open, "web");
        assert_eq!(out.len(), 1);
        let PortOut::Opened(card) = &out[0] else { panic!("{out:?}") };
        assert_eq!((card.title().as_str(), card.subtitle().as_str(), card.openable()), ("localhost:5173", "Python · web", true));
        // The same list again (a rescan): nothing new.
        assert!(board.update(&s, &b, &open, "web").is_empty());
        // Closed: dropped silently.
        let (_, _, closed) = parse_ports_event(lines[1]).unwrap();
        assert_eq!(board.update(&s, &b, &closed, "web"), [PortOut::Closed { block_id: BLOCK.into(), port: 5173 }]);
        // Opened again: a new appearance, a new card.
        assert!(matches!(board.update(&s, &b, &open, "web")[..], [PortOut::Opened(_)]));
        // The block goes: its port closes.
        assert_eq!(board.forget(BLOCK), [PortOut::Closed { block_id: BLOCK.into(), port: 5173 }]);
    }

    #[test]
    fn seeded_ports_are_not_news_and_partial_replies_only_add() {
        let mut board = PortBoard::new();
        board.seed(SESSION, BLOCK, &parse_ports(REPLY).unwrap());
        assert!(board.update(SESSION, BLOCK, &parse_ports(REPLY).unwrap(), "web").is_empty());
        let mut partial = parse_ports(IDLE).unwrap();
        partial.status = PortsStatus::Partial;
        assert!(board.update(SESSION, BLOCK, &partial, "web").is_empty(), "5173 may still be open");
        let mut unsupported = parse_ports(REPLY).unwrap();
        unsupported.status = PortsStatus::Unsupported;
        let mut fresh = PortBoard::new();
        assert!(fresh.update(SESSION, BLOCK, &unsupported, "web").is_empty());
        assert!(!fresh.knows(BLOCK));
        assert_eq!(board.forget_session(SESSION).len(), 1);
    }

    #[test]
    fn dual_stack_is_one_port_and_odd_addresses_are_skipped() {
        let v: Value = serde_json::from_str(
            r#"{"status":"ok","ports":[
                {"port":3000,"address":"127.0.0.1","protocol":"tcp","first_seen_at":"x","pid":1},
                {"port":3000,"address":"::1","protocol":"tcp","first_seen_at":"x","pid":1},
                {"port":8080,"address":"192.168.1.5","protocol":"tcp","first_seen_at":"x","pid":1},
                {"port":5353,"address":"0.0.0.0","protocol":"udp","first_seen_at":"x","pid":1},
                {"port":70000,"address":"0.0.0.0","protocol":"tcp","first_seen_at":"x","pid":1},
                {"port":4200,"address":"::","protocol":"tcp","first_seen_at":"x"}
            ],"processes":[{"pid":1,"user_id":501,"name":"node","argv0":"node","script":"/Users/dev/web/node_modules/vite/bin/vite.js"}]}"#,
        )
        .unwrap();
        let r = parse_ports_value(&v);
        assert_eq!(r.ports.len(), 4, "udp and out-of-range ports are dropped");
        let mut board = PortBoard::new();
        let out = board.update("s", "b", &r, "");
        let cards: Vec<(u16, String)> =
            out.iter().filter_map(|o| if let PortOut::Opened(c) = o { Some((c.port, c.program.clone())) } else { None }).collect();
        assert_eq!(cards, [(3000, "vite".into()), (4200, String::new())]);
    }

    #[test]
    fn program_names_and_addresses() {
        let p = |j: &str| program_label(&serde_json::from_str::<Value>(j).unwrap());
        assert_eq!(p(r#"{"name":"node","argv0":"node","script":"/a/node_modules/.bin/next"}"#), "next");
        assert_eq!(p(r#"{"name":"python3.12","argv0":"/usr/bin/python3"}"#), "python3");
        assert_eq!(p(r#"{"name":"-zsh"}"#), "zsh");
        assert_eq!(p(r#"{"name":"C:\\Tools\\caddy.exe"}"#), "caddy");
        assert_eq!(p(r#"{"name":"a\u0007b"}"#), "a b");
        for ok in ["127.0.0.1", "127.1.2.3", "::1", "0.0.0.0", "::"] {
            assert!(local_address(ok), "{ok}");
        }
        for no in ["192.168.1.5", "fe80::1%1", "127.0.0", "127.0.0.1.5", "10.0.0.1", ""] {
            assert!(!local_address(no), "{no}");
        }
    }

    #[test]
    fn links_come_from_the_number_only() {
        assert_eq!(open_url(5173).as_deref(), Some("http://localhost:5173/"));
        assert_eq!(open_url(0), None);
        assert_eq!(parse_port("5173"), Some(5173));
        for bad in ["", "0", "65536", "-1", "+80", "80 ", "8o", "http://evil", "000080000"] {
            assert_eq!(parse_port(bad), None, "{bad}");
        }
        let remote = PortCard { session_id: "s".into(), block_id: "b".into(), port: 3000, program: "vite".into(), label: "web".into(), host: Some("studio-win".into()) };
        assert_eq!((remote.title().as_str(), remote.openable()), ("studio-win:3000", false));
        assert_ne!(remote.key(), PortCard { port: 3001, ..remote.clone() }.key());
    }
}
