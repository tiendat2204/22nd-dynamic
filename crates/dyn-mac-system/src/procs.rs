//! Per-process CPU / memory for the hot process alert (`dyn_core::hot`), via
//! libproc (`proc_listallpids`, `proc_pid_rusage`, `proc_name`; libSystem,
//! no extra crate).
//!
//! Cheap by design: every [`hot::SCAN_EVERY`]-th tick lists every process
//! and reads its counters (one `proc_pid_rusage` each, a `proc_name` only
//! for a process not seen before); the ticks between read only the few
//! candidates the last scan picked. Processes of other users (root daemons,
//! `_windowserver`) refuse `proc_pid_rusage`: they are never read, which
//! also keeps them out of the alert.

use dyn_core::hot::{self, HotAlert, HotConfig, HotWatch, ProcStat, Seen};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Instant;

/// `struct rusage_info_v0` (`<sys/resource.h>`).
#[repr(C)]
#[derive(Default)]
struct RusageInfoV0 {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    pkg_idle_wkups: u64,
    interrupt_wkups: u64,
    pageins: u64,
    wired_size: u64,
    resident_size: u64,
    phys_footprint: u64,
    proc_start_abstime: u64,
    proc_exit_abstime: u64,
}

#[repr(C)]
#[derive(Default)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

const RUSAGE_INFO_V0: i32 = 0;

extern "C" {
    fn proc_listallpids(buffer: *mut c_void, buffersize: i32) -> i32;
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
    fn proc_name(pid: i32, buffer: *mut c_void, buffersize: u32) -> i32;
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
}

/// Every pid on the system (empty on failure).
fn all_pids() -> Vec<u32> {
    // SAFETY: a null buffer asks for the count.
    let n = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 {
        return Vec::new();
    }
    // Room for processes started in between.
    let mut buf = vec![0i32; n as usize + 64];
    // SAFETY: `buf` holds `len * 4` bytes.
    let got = unsafe { proc_listallpids(buf.as_mut_ptr().cast(), (buf.len() * 4) as i32) };
    if got <= 0 {
        return Vec::new();
    }
    buf.truncate((got as usize).min(buf.len()));
    buf.into_iter().filter(|&p| p > 0).map(|p| p as u32).collect()
}

fn rusage(pid: u32) -> Option<RusageInfoV0> {
    let mut info = RusageInfoV0::default();
    // SAFETY: `info` is a `rusage_info_v0` the call fills.
    let r = unsafe { proc_pid_rusage(pid as i32, RUSAGE_INFO_V0, (&mut info as *mut RusageInfoV0).cast()) };
    (r == 0).then_some(info)
}

fn name_of(pid: u32) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is writable for its length.
    let n = unsafe { proc_name(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..(n as usize).min(buf.len())]).into_owned()).filter(|s| !s.is_empty())
}

/// The hot process sampler, ticked by the system worker every
/// [`hot::TICK_SECS`] while the alert is on.
pub(crate) struct HotSampler {
    watch: HotWatch,
    /// Mach absolute time → nanoseconds (the rusage times are in Mach
    /// units on Apple silicon, nanoseconds on Intel where this is 1/1).
    timebase: (u64, u64),
    /// pid → (start time, name): `proc_name` once per process.
    names: HashMap<u32, (u64, String)>,
    prev: HashMap<u32, Seen>,
    candidates: Vec<u32>,
    ticks: u32,
    epoch: Instant,
    own: u32,
}

impl HotSampler {
    pub fn new(cfg: HotConfig) -> Self {
        let mut tb = MachTimebaseInfo::default();
        // SAFETY: fills the struct.
        unsafe { mach_timebase_info(&mut tb) };
        let timebase = if tb.numer == 0 || tb.denom == 0 { (1, 1) } else { (u64::from(tb.numer), u64::from(tb.denom)) };
        HotSampler {
            watch: HotWatch::new(cfg),
            timebase,
            names: HashMap::new(),
            prev: HashMap::new(),
            candidates: Vec::new(),
            ticks: 0,
            epoch: Instant::now(),
            own: std::process::id(),
        }
    }

    pub fn set_config(&mut self, cfg: HotConfig) {
        self.watch.set_config(cfg);
    }

    fn read(&mut self, pid: u32) -> Option<ProcStat> {
        let r = rusage(pid)?;
        let name = match self.names.get(&pid) {
            Some((start, n)) if *start == r.proc_start_abstime => n.clone(),
            _ => {
                let n = name_of(pid)?;
                self.names.insert(pid, (r.proc_start_abstime, n.clone()));
                n
            }
        };
        let (num, den) = self.timebase;
        let cpu = (u128::from(r.user_time + r.system_time) * u128::from(num) / u128::from(den)) as u64;
        Some(ProcStat { pid, name, cpu_ns: cpu, mem: r.phys_footprint })
    }

    /// One tick: a full scan or the candidates, then the alerts due.
    pub fn tick(&mut self) -> Vec<HotAlert> {
        let full = self.ticks.is_multiple_of(hot::SCAN_EVERY);
        self.ticks = self.ticks.wrapping_add(1);
        let pids = if full { all_pids() } else { self.candidates.clone() };
        let own = self.own;
        let cur: Vec<ProcStat> = pids.into_iter().filter(|&p| p != own).filter_map(|p| self.read(p)).collect();
        let now = self.epoch.elapsed();
        let now_ns = now.as_nanos() as u64;
        let rates = hot::rates(&self.prev, &cur, now_ns);
        hot::remember(&mut self.prev, &cur, now_ns, full);
        if full {
            self.names.retain(|pid, _| self.prev.contains_key(pid));
            self.candidates = hot::pick_candidates(&rates, &self.watch.config(), self.own, hot::TOP_N);
        }
        let followed: Vec<_> = rates.into_iter().filter(|r| self.candidates.contains(&r.pid)).collect();
        self.watch.observe(now.as_secs(), &followed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process_and_lists_pids() {
        let pids = all_pids();
        assert!(pids.contains(&std::process::id()));
        let mut s = HotSampler::new(HotConfig::default());
        let me = s.read(std::process::id()).expect("own rusage");
        assert!(me.mem > 0 && !me.name.is_empty());
        // Burn a little CPU: the counter moves forward.
        let mut x = 0u64;
        for i in 0..20_000_000u64 {
            x = x.wrapping_mul(31).wrapping_add(i);
        }
        std::hint::black_box(x);
        assert!(s.read(std::process::id()).unwrap().cpu_ns > me.cpu_ns);
    }

    #[test]
    fn ticks_without_alerts_on_a_quiet_start() {
        let mut s = HotSampler::new(HotConfig::default());
        // The first scan has no baseline: no rates, no alerts.
        assert!(s.tick().is_empty());
    }

    /// Dev aid (read-only): `cargo test -p dyn-mac-system live_scan -- --ignored --nocapture`
    /// prints what one scan reads, the candidates and what a 0-second window would alert.
    #[test]
    #[ignore]
    fn live_scan() {
        let cfg = HotConfig { cpu_cores: 0.2, sustain_secs: 0, mem_bytes: 2 * hot::GIB };
        let mut s = HotSampler::new(cfg);
        let t0 = Instant::now();
        let all = all_pids();
        let readable = all.iter().filter(|&&p| rusage(p).is_some()).count();
        println!("pids {} readable {} ({:?})", all.len(), readable, t0.elapsed());
        s.tick();
        std::thread::sleep(std::time::Duration::from_secs(2));
        s.ticks = 0;
        let t1 = Instant::now();
        let alerts = s.tick();
        println!("scan {:?}; candidates {:?}", t1.elapsed(), s.candidates);
        for a in alerts {
            println!("  {a:?}");
        }
        let t2 = Instant::now();
        s.tick();
        println!("candidate tick {:?}", t2.elapsed());
    }
}
