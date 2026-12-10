//! Hot process alert: one process burning CPU for minutes, or its memory past a
//! line (a runaway `rustc`, a leaking `node`, a stuck `qemu`). Shown once as a
//! compact card ("rustc · 312% CPU · 3 min", Show / ×); nothing is ever killed.
//!
//! The platform samplers only read counters; everything that decides lives
//! here and is tested:
//!
//! - [`rates`] / [`remember`]: per-process CPU (in cores) from two
//!   cumulative CPU-time readings, a reused pid with another name skipped;
//! - [`pick_candidates`]: the few processes worth following between full
//!   scans (the expensive part is listing every process; it runs every
//!   [`SCAN_EVERY`] ticks, the candidates are read every [`TICK_SECS`]);
//! - [`ignored`]: noisy system processes that are never alerted (the
//!   kernel, the window server, Spotlight, Time Machine, Windows services);
//! - [`HotWatch`]: the sustained-CPU / memory state machine with its
//!   per-process debounce (once an hour, again sooner only when it got much
//!   worse).

use std::collections::HashMap;

/// Seconds between two candidate readings.
pub const TICK_SECS: u64 = 10;
/// Every this many ticks the sampler lists every process (30 s).
pub const SCAN_EVERY: u32 = 3;
/// Candidates followed between scans.
pub const TOP_N: usize = 6;
/// A process below this many cores (and under the memory watch line) is not
/// worth following.
pub const MIN_CANDIDATE_CORES: f32 = 0.5;
/// The same process (by name) alerts at most once in this many seconds...
pub const REPEAT_SECS: u64 = 3600;
/// ...unless its CPU or memory reached this many times what was shown.
pub const MUCH_WORSE: f32 = 1.5;
/// Under the threshold by this fraction (jitter between samples) still
/// counts as hot; lower resets the sustained clock.
const HYSTERESIS: f32 = 0.9;
/// A process absent from the readings this long is forgotten.
const FORGET_SECS: u64 = 90;

/// One GiB, the unit of the memory threshold and the card ("5.2 GB", as
/// Activity Monitor and Task Manager count).
pub const GIB: u64 = 1 << 30;

/// What counts as hot (`hot_process.*` settings).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HotConfig {
    /// CPU in cores (1.5 = 150 % of one core).
    pub cpu_cores: f32,
    /// How long the CPU must stay over it.
    pub sustain_secs: u64,
    /// Memory (footprint / private working set) that alerts on its own.
    pub mem_bytes: u64,
}

impl Default for HotConfig {
    fn default() -> Self {
        HotConfig { cpu_cores: 1.5, sustain_secs: 120, mem_bytes: 4 * GIB }
    }
}

/// One process's cumulative counters at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcStat {
    pub pid: u32,
    /// Executable name (`rustc`, `node`, `Google Chrome Helper`).
    pub name: String,
    /// User + system CPU time since the process started, in nanoseconds.
    pub cpu_ns: u64,
    /// Memory as the system's monitor shows it, in bytes.
    pub mem: u64,
}

/// One process's CPU over an interval and its memory now.
#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    pub pid: u32,
    pub name: String,
    /// Cores busy on average over the interval (2.0 = two full cores).
    pub cores: f32,
    pub mem: u64,
}

/// What the last reading of one process saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub cpu_ns: u64,
    pub name: String,
    /// When it was read (the caller's monotonic clock, nanoseconds).
    pub at_ns: u64,
}

/// CPU rates from each process's last reading in `prev` to `cur`, read at
/// `now_ns`. A pid missing from `prev`, or reused by another program, has
/// no rate yet ([`remember`] keeps it for the next round).
pub fn rates(prev: &HashMap<u32, Seen>, cur: &[ProcStat], now_ns: u64) -> Vec<Rate> {
    cur.iter()
        .filter_map(|p| {
            let s = prev.get(&p.pid)?;
            let dt = now_ns.checked_sub(s.at_ns).filter(|&d| d > 0)?;
            if s.name != p.name || p.cpu_ns < s.cpu_ns {
                return None;
            }
            Some(Rate { pid: p.pid, name: p.name.clone(), cores: ((p.cpu_ns - s.cpu_ns) as f64 / dt as f64) as f32, mem: p.mem })
        })
        .collect()
}

/// Keep `cur` (read at `now_ns`) as the next round's `prev`. A full scan
/// (`full`) also forgets the processes it did not see (they ended).
pub fn remember(prev: &mut HashMap<u32, Seen>, cur: &[ProcStat], now_ns: u64, full: bool) {
    if full {
        prev.clear();
    }
    for p in cur {
        prev.insert(p.pid, Seen { cpu_ns: p.cpu_ns, name: p.name.clone(), at_ns: now_ns });
    }
}

/// The pids worth following until the next scan: not ignored, not `own`,
/// busy (≥ [`MIN_CANDIDATE_CORES`]) or near the memory line (¾ of it);
/// developer tools first, then the busiest, then the largest; at most `n`.
pub fn pick_candidates(rates: &[Rate], cfg: &HotConfig, own: u32, n: usize) -> Vec<u32> {
    let mut c: Vec<&Rate> = rates
        .iter()
        .filter(|r| r.pid != own && r.pid != 0 && !ignored(&r.name))
        .filter(|r| r.cores >= MIN_CANDIDATE_CORES || r.mem >= cfg.mem_bytes / 4 * 3)
        .collect();
    c.sort_by(|a, b| {
        is_dev_tool(&b.name)
            .cmp(&is_dev_tool(&a.name))
            .then(b.cores.total_cmp(&a.cores))
            .then(b.mem.cmp(&a.mem))
            .then(a.pid.cmp(&b.pid))
    });
    c.into_iter().take(n).map(|r| r.pid).collect()
}

/// A name as the lists spell it: the file name, lower case, no `.exe`.
fn norm(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim().to_ascii_lowercase();
    base.strip_suffix(".exe").map(str::to_string).unwrap_or(base)
}

/// System processes that are busy by nature (indexing, backups, the window
/// server) or not the user's to act on: never alerted.
const IGNORED: &[&str] = &[
    // macOS kernel and core services.
    "kernel_task", "launchd", "windowserver", "loginwindow", "logd", "configd", "powerd", "opendirectoryd",
    "coreaudiod", "coreservicesd", "runningboardd", "distnoted", "cfprefsd", "notifyd", "securityd", "secd",
    "trustd", "syspolicyd", "lsd", "usernoted", "hidd", "bluetoothd", "airportd", "locationd", "thermalmonitord",
    "kernelmanagerd", "watchdogd", "corebrightnessd", "dasd", "coreduetd", "triald", "analyticsd", "diagnosticd",
    "symptomsd", "apsd", "sharingd", "rapportd", "nsurlsessiond", "cloudd", "bird", "fileproviderd",
    "softwareupdated", "softwareupdate", "installd", "system_installd", "mobileassetd",
    // Spotlight, Time Machine, Photos / media analysis, crash reporting.
    "mds", "mds_stores", "mdworker", "mdworker_shared", "mdsync", "mdbulkimport", "corespotlightd",
    "spotlightknowledged", "spotlight", "backupd", "backupd-helper", "photoanalysisd", "photolibraryd",
    "mediaanalysisd", "suggestd", "knowledge-agent", "siriknowledged", "reportcrash", "spindump", "tailspind",
    "xprotect", "xprotectservice", "xprotectbehaviorservice", "mrt", "searchpartyd",
    // Windows kernel and services.
    "system", "idle", "system idle process", "registry", "memory compression", "secure system", "csrss",
    "smss", "wininit", "winlogon", "services", "lsass", "svchost", "dwm", "fontdrvhost", "audiodg",
    "msmpeng", "mpdefendercoreservice", "nissrv", "searchindexer", "searchprotocolhost", "searchfilterhost",
    "tiworker", "trustedinstaller", "wmiprvse", "wuauclt", "usocoreworker", "compattelrunner", "sihost",
];

/// Prefixes of the same families (`mdworker_shared`, `com.apple.…` agents).
const IGNORED_PREFIXES: &[&str] = &["com.apple.", "mdworker", "backupd"];

/// A noisy system process (allow-listed, never alerted).
pub fn ignored(name: &str) -> bool {
    let n = norm(name);
    n.is_empty() || IGNORED.contains(&n.as_str()) || IGNORED_PREFIXES.iter().any(|p| n.starts_with(p))
}

/// Developer tools: what the alert is mostly for (followed first).
pub fn is_dev_tool(name: &str) -> bool {
    const TOOLS: &[&str] = &[
        "rustc", "cargo", "rust-analyzer", "clippy-driver", "node", "deno", "bun", "tsserver", "tsc", "java",
        "kotlin-daemon", "gradle", "docker", "dockerd", "com.docker.backend", "com.docker.virtualization",
        "vmmem", "vmmemwsl", "xcode", "xcodebuild", "swift-frontend", "sourcekit-lsp", "sourcekitservice",
        "clang", "clang++", "cc1plus", "ld", "ld64", "lld", "go", "gopls", "python", "esbuild", "webpack", "vite",
        "msbuild", "cl", "link",
    ];
    let n = norm(name);
    TOOLS.contains(&n.as_str()) || n.starts_with("qemu-system") || n.starts_with("python3")
}

/// What made a process hot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HotKind {
    /// Over the CPU line for `secs` (≥ the sustain window), at `cores` now.
    Cpu { cores: f32, secs: u64 },
    /// Memory past the line.
    Memory { bytes: u64 },
}

/// One alert to show.
#[derive(Debug, Clone, PartialEq)]
pub struct HotAlert {
    pub pid: u32,
    pub name: String,
    pub kind: HotKind,
}

impl HotAlert {
    /// `--demo-hot`: a build that has been busy for three minutes.
    pub fn demo() -> HotAlert {
        HotAlert { pid: 0, name: "rustc".into(), kind: HotKind::Cpu { cores: 3.12, secs: 192 } }
    }

    /// The CPU as a percent of one core ("312"), as Activity Monitor and `top` show it.
    pub fn cpu_percent(cores: f32) -> u32 {
        (cores.max(0.0) * 100.0).round() as u32
    }

    /// Whole minutes (at least 1) of `secs`.
    pub fn minutes(secs: u64) -> u64 {
        (secs / 60).max(1)
    }

    /// Memory in GB with one decimal ("5.2").
    pub fn gigabytes(bytes: u64) -> String {
        format!("{:.1}", bytes as f64 / GIB as f64)
    }
}

#[derive(Debug, Clone)]
struct Track {
    name: String,
    /// When the CPU went over the line (cleared under it).
    since: Option<u64>,
    seen: u64,
}

#[derive(Debug, Clone, Copy)]
struct Shown {
    at: u64,
    /// The CPU (cores) or memory (bytes) on the card.
    value: f64,
}

/// The sustained-CPU / memory state machine (pure; the caller passes the
/// clock in seconds).
#[derive(Debug, Default)]
pub struct HotWatch {
    cfg: HotConfig,
    procs: HashMap<u32, Track>,
    /// (name, is_cpu) → last shown.
    shown: HashMap<(String, bool), Shown>,
}

impl HotWatch {
    pub fn new(cfg: HotConfig) -> Self {
        HotWatch { cfg, ..Default::default() }
    }

    pub fn config(&self) -> HotConfig {
        self.cfg
    }

    /// New thresholds: running clocks are kept (the next reading judges).
    pub fn set_config(&mut self, cfg: HotConfig) {
        self.cfg = cfg;
    }

    /// One round of readings at `now` (seconds). Returns the alerts to show
    /// (at most one per process: CPU before memory).
    pub fn observe(&mut self, now: u64, rates: &[Rate]) -> Vec<HotAlert> {
        let mut out = Vec::new();
        for r in rates {
            if ignored(&r.name) {
                continue;
            }
            let t = self.procs.entry(r.pid).or_insert_with(|| Track { name: r.name.clone(), since: None, seen: now });
            if t.name != r.name {
                // The pid was reused.
                *t = Track { name: r.name.clone(), since: None, seen: now };
            }
            t.seen = now;
            let line = self.cfg.cpu_cores;
            if r.cores >= line {
                t.since.get_or_insert(now);
            } else if r.cores < line * HYSTERESIS {
                t.since = None;
            }
            let hot_for = t.since.map(|s| now.saturating_sub(s));
            let key = norm(&r.name);
            if let Some(secs) = hot_for.filter(|&s| s >= self.cfg.sustain_secs && r.cores >= line * HYSTERESIS) {
                if self.due((key.clone(), true), now, f64::from(r.cores)) {
                    out.push(HotAlert { pid: r.pid, name: r.name.clone(), kind: HotKind::Cpu { cores: r.cores, secs } });
                    continue;
                }
            }
            if self.cfg.mem_bytes > 0 && r.mem >= self.cfg.mem_bytes && self.due((key, false), now, r.mem as f64) {
                out.push(HotAlert { pid: r.pid, name: r.name.clone(), kind: HotKind::Memory { bytes: r.mem } });
            }
        }
        self.procs.retain(|_, t| now.saturating_sub(t.seen) <= FORGET_SECS);
        self.shown.retain(|_, s| now.saturating_sub(s.at) < REPEAT_SECS * 24);
        out
    }

    /// Whether an alert for `key` may show now at `value`; records it if so.
    fn due(&mut self, key: (String, bool), now: u64, value: f64) -> bool {
        let ok = match self.shown.get(&key) {
            None => true,
            Some(s) => now.saturating_sub(s.at) >= REPEAT_SECS || value >= s.value * f64::from(MUCH_WORSE),
        };
        if ok {
            self.shown.insert(key, Shown { at: now, value });
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(pid: u32, name: &str, cores: f32, mem: u64) -> Rate {
        Rate { pid, name: name.into(), cores, mem }
    }

    fn stat(pid: u32, name: &str, cpu_s: f64, mem: u64) -> ProcStat {
        ProcStat { pid, name: name.into(), cpu_ns: (cpu_s * 1e9) as u64, mem }
    }

    #[test]
    fn rates_from_cpu_time_deltas() {
        let mut prev = HashMap::new();
        remember(&mut prev, &[stat(10, "rustc", 5.0, 0), stat(11, "node", 1.0, 0), stat(12, "zsh", 2.0, 0)], 0, true);
        let cur = [stat(10, "rustc", 35.0, 7), stat(11, "python", 9.0, 0), stat(13, "new", 1.0, 0), stat(12, "zsh", 1.0, 0)];
        let r = rates(&prev, &cur, 10_000_000_000);
        // rustc: 30 s of CPU in 10 s = 3 cores; node's pid reused by python, a new pid
        // and a counter that went backwards have no rate yet.
        assert_eq!(r, vec![rate(10, "rustc", 3.0, 7)]);
        assert!(rates(&prev, &cur, 0).is_empty());
    }

    #[test]
    fn each_process_has_its_own_interval() {
        // A full scan at 0 s, the candidate alone at 10 s, the next scan at 30 s.
        let mut prev = HashMap::new();
        remember(&mut prev, &[stat(1, "rustc", 0.0, 0), stat(2, "node", 0.0, 0)], 0, true);
        let s = 1_000_000_000u64;
        remember(&mut prev, &[stat(1, "rustc", 20.0, 0)], 10 * s, false);
        let r = rates(&prev, &[stat(1, "rustc", 60.0, 0), stat(2, "node", 30.0, 0)], 30 * s);
        assert_eq!(r, vec![rate(1, "rustc", 2.0, 0), rate(2, "node", 1.0, 0)]);
        // The full scan forgets what ended.
        remember(&mut prev, &[stat(1, "rustc", 60.0, 0)], 30 * s, true);
        assert!(!prev.contains_key(&2));
    }

    #[test]
    fn candidates_skip_system_and_self_and_prefer_dev_tools() {
        let cfg = HotConfig::default();
        let rs = [
            rate(1, "kernel_task", 4.0, 0),
            rate(2, "WindowServer", 2.0, 0),
            rate(3, "mdworker_shared", 1.5, 0),
            rate(4, "Safari", 2.5, 0),
            rate(5, "rustc", 0.9, 0),
            rate(6, "idle-thing", 0.1, 0),
            rate(7, "Electron", 0.1, 3 * GIB + GIB / 2),
            rate(99, "22nd-dynamic", 3.0, 0),
        ];
        assert_eq!(pick_candidates(&rs, &cfg, 99, TOP_N), vec![5, 4, 7]);
        assert_eq!(pick_candidates(&rs, &cfg, 99, 1), vec![5]);
    }

    #[test]
    fn ignore_list() {
        for n in ["kernel_task", "WindowServer", "mds_stores", "mdworker_shared", "backupd-helper", "com.apple.WebKit.Networking", "svchost.exe", "MsMpEng.exe", "/usr/libexec/logd", ""] {
            assert!(ignored(n), "{n}");
        }
        for n in ["rustc", "cargo", "node", "rust-analyzer", "java", "qemu-system-aarch64", "Xcode", "clang", "Google Chrome Helper (Renderer)", "Code Helper (Plugin)"] {
            assert!(!ignored(n), "{n}");
        }
        assert!(is_dev_tool("qemu-system-x86_64") && is_dev_tool("rustc") && is_dev_tool("node.exe") && is_dev_tool("Xcode"));
        assert!(!is_dev_tool("Safari"));
    }

    #[test]
    fn cpu_alert_after_the_sustain_window_once() {
        let mut w = HotWatch::new(HotConfig::default());
        let hot = [rate(10, "rustc", 3.12, GIB)];
        assert!(w.observe(0, &hot).is_empty());
        assert!(w.observe(60, &hot).is_empty());
        assert!(w.observe(110, &hot).is_empty());
        let a = w.observe(120, &hot);
        assert_eq!(a, vec![HotAlert { pid: 10, name: "rustc".into(), kind: HotKind::Cpu { cores: 3.12, secs: 120 } }]);
        // Still hot: nothing more for an hour.
        for t in (130..3600).step_by(10) {
            assert!(w.observe(t, &hot).is_empty(), "{t}");
        }
        // An hour after the card: again.
        assert_eq!(w.observe(3720, &hot).len(), 1);
    }

    #[test]
    fn a_dip_resets_the_clock_but_jitter_does_not() {
        let mut w = HotWatch::new(HotConfig::default());
        w.observe(0, &[rate(1, "node", 2.0, 0)]);
        // 1.4 is within the hysteresis of 1.5: still hot.
        w.observe(60, &[rate(1, "node", 1.4, 0)]);
        assert_eq!(w.observe(120, &[rate(1, "node", 2.0, 0)]).len(), 1);

        let mut w = HotWatch::new(HotConfig::default());
        w.observe(0, &[rate(1, "node", 2.0, 0)]);
        w.observe(60, &[rate(1, "node", 0.3, 0)]);
        assert!(w.observe(120, &[rate(1, "node", 2.0, 0)]).is_empty());
        assert!(w.observe(230, &[rate(1, "node", 2.0, 0)]).is_empty());
        assert_eq!(w.observe(240, &[rate(1, "node", 2.0, 0)]).len(), 1);
    }

    #[test]
    fn much_worse_alerts_again_within_the_hour() {
        let mut w = HotWatch::new(HotConfig::default());
        w.observe(0, &[rate(1, "java", 2.0, 0)]);
        assert_eq!(w.observe(120, &[rate(1, "java", 2.0, 0)]).len(), 1);
        assert!(w.observe(300, &[rate(1, "java", 2.9, 0)]).is_empty());
        assert_eq!(w.observe(310, &[rate(1, "java", 3.0, 0)]).len(), 1);
    }

    #[test]
    fn debounce_is_per_name_not_pid() {
        // cargo builds spawn a new rustc per crate.
        let mut w = HotWatch::new(HotConfig::default());
        w.observe(0, &[rate(1, "rustc", 2.0, 0)]);
        assert_eq!(w.observe(120, &[rate(1, "rustc", 2.0, 0)]).len(), 1);
        w.observe(200, &[rate(2, "rustc", 2.0, 0)]);
        assert!(w.observe(400, &[rate(2, "rustc", 2.0, 0)]).is_empty());
    }

    #[test]
    fn memory_alert_and_its_growth() {
        let mut w = HotWatch::new(HotConfig::default());
        assert!(w.observe(0, &[rate(1, "node", 0.1, 3 * GIB)]).is_empty());
        let a = w.observe(10, &[rate(1, "node", 0.1, 5 * GIB)]);
        assert_eq!(a, vec![HotAlert { pid: 1, name: "node".into(), kind: HotKind::Memory { bytes: 5 * GIB } }]);
        assert!(w.observe(20, &[rate(1, "node", 0.1, 6 * GIB)]).is_empty());
        assert_eq!(w.observe(30, &[rate(1, "node", 0.1, 8 * GIB)]).len(), 1);
        // A memory line of 0 means off.
        let mut off = HotWatch::new(HotConfig { mem_bytes: 0, ..Default::default() });
        assert!(off.observe(0, &[rate(1, "node", 0.1, 64 * GIB)]).is_empty());
    }

    #[test]
    fn ignored_processes_never_alert() {
        let mut w = HotWatch::new(HotConfig::default());
        let rs = [rate(1, "WindowServer", 4.0, 9 * GIB), rate(2, "kernel_task", 4.0, 9 * GIB)];
        for t in (0..600).step_by(10) {
            assert!(w.observe(t, &rs).is_empty());
        }
    }

    #[test]
    fn reused_pid_starts_over_and_absent_processes_are_forgotten() {
        let mut w = HotWatch::new(HotConfig::default());
        w.observe(0, &[rate(1, "node", 2.0, 0)]);
        w.observe(100, &[rate(1, "java", 2.0, 0)]);
        assert!(w.observe(130, &[rate(1, "java", 2.0, 0)]).is_empty());
        // Gone for longer than FORGET_SECS: its clock starts over.
        w.observe(300, &[]);
        assert!(w.observe(310, &[rate(1, "java", 2.0, 0)]).is_empty());
    }

    #[test]
    fn labels() {
        assert_eq!(HotAlert::cpu_percent(3.12), 312);
        assert_eq!(HotAlert::minutes(192), 3);
        assert_eq!(HotAlert::minutes(5), 1);
        assert_eq!(HotAlert::gigabytes(5 * GIB + GIB / 5), "5.2");
        assert_eq!(HotAlert::demo().name, "rustc");
    }
}
