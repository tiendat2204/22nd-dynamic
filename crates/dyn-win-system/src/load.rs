//! CPU / RAM sampling: `GetSystemTimes` deltas + `GlobalMemoryStatusEx`.

use dyn_core::LoadSample;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// One `GetSystemTimes` snapshot in 100 ns units. As on Windows, `kernel` *includes* `idle`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// Busy fraction (0.0..=1.0) between two snapshots across all cores.
pub(crate) fn cpu_usage(prev: CpuTimes, cur: CpuTimes) -> f32 {
    let d_idle = cur.idle.saturating_sub(prev.idle);
    let d_total = cur
        .kernel
        .saturating_sub(prev.kernel)
        .saturating_add(cur.user.saturating_sub(prev.user));
    if d_total == 0 {
        return 0.0;
    }
    let busy = d_total.saturating_sub(d_idle);
    (busy as f64 / d_total as f64).clamp(0.0, 1.0) as f32
}

fn filetime_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn read_cpu_times() -> Option<CpuTimes> {
    let (mut idle, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three valid out-pointers.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimes {
        idle: filetime_u64(idle),
        kernel: filetime_u64(kernel),
        user: filetime_u64(user),
    })
}

/// `(used, total)` physical memory in bytes. Used = total - available, like Task Manager.
fn read_memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a correctly sized, initialized MEMORYSTATUSEX.
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        (m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys)
    } else {
        (0, 0)
    }
}

/// Holds the previous CPU snapshot between samples.
pub(crate) struct LoadSampler {
    prev: Option<CpuTimes>,
}

impl LoadSampler {
    pub fn new() -> Self {
        Self { prev: None }
    }

    /// Takes the baseline snapshot the next [`sample`](Self::sample) is measured against.
    pub fn reset(&mut self) {
        self.prev = read_cpu_times();
    }

    pub fn sample(&mut self) -> LoadSample {
        let cur = read_cpu_times();
        let cpu = match (self.prev, cur) {
            (Some(p), Some(c)) => cpu_usage(p, c),
            _ => 0.0,
        };
        self.prev = cur;
        let (used, total) = read_memory();
        LoadSample { cpu, mem_used_bytes: used, mem_total_bytes: total }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(idle: u64, kernel: u64, user: u64) -> CpuTimes {
        CpuTimes { idle, kernel, user }
    }

    #[test]
    fn three_quarters_busy() {
        // +50 idle, +100 kernel (incl. idle), +100 user => total 200, busy 150.
        let u = cpu_usage(t(100, 300, 100), t(150, 400, 200));
        assert!((u - 0.75).abs() < 1e-6, "{u}");
    }

    #[test]
    fn no_elapsed_time_is_zero() {
        assert_eq!(cpu_usage(t(5, 10, 5), t(5, 10, 5)), 0.0);
    }

    #[test]
    fn fully_idle_and_fully_busy() {
        assert_eq!(cpu_usage(t(0, 0, 0), t(100, 100, 0)), 0.0);
        assert_eq!(cpu_usage(t(0, 0, 0), t(0, 60, 40)), 1.0);
    }

    #[test]
    fn inconsistent_counters_stay_in_range() {
        // Idle advancing more than total (can happen across sleep/resume) must not go negative
        // or exceed 1.
        let u = cpu_usage(t(0, 0, 0), t(500, 100, 0));
        assert!((0.0..=1.0).contains(&u));
        // Counters going backwards are treated as no elapsed time.
        assert_eq!(cpu_usage(t(100, 100, 100), t(0, 0, 0)), 0.0);
    }
}
