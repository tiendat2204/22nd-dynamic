//! CPU / RAM sampling via Mach host statistics.

use crate::ffi::*;
use dyn_core::LoadSample;

/// Aggregate CPU tick counters: user, system, idle, nice.
pub(crate) type CpuTicks = [u32; 4];

/// Fraction of non-idle ticks between two snapshots (0.0..=1.0).
/// Counters are `u32` and may wrap, hence `wrapping_sub`.
pub(crate) fn cpu_usage(prev: CpuTicks, cur: CpuTicks) -> f32 {
    let d: [u64; 4] = std::array::from_fn(|i| cur[i].wrapping_sub(prev[i]) as u64);
    let total = d[0] + d[1] + d[2] + d[3];
    if total == 0 {
        return 0.0;
    }
    let busy = d[0] + d[1] + d[3];
    (busy as f64 / total as f64).clamp(0.0, 1.0) as f32
}

/// Used memory = (active + wired + compressed) pages.
pub(crate) fn mem_used_bytes(vm: &VmStatistics64, page_size: u64) -> u64 {
    (vm.active_count as u64 + vm.wire_count as u64 + vm.compressor_page_count as u64) * page_size
}

/// Holds the Mach host port and the previous CPU snapshot.
pub(crate) struct LoadSampler {
    host: MachPort,
    page_size: u64,
    mem_total: u64,
    prev: Option<CpuTicks>,
}

impl LoadSampler {
    pub fn new() -> Self {
        // SAFETY: plain Mach / sysctl calls with correctly sized out-params.
        unsafe {
            let host = mach_host_self();
            let mut ps: usize = 0;
            if host_page_size(host, &mut ps) != 0 || ps == 0 {
                ps = 16384;
            }
            let mut mem: u64 = 0;
            let mut len = std::mem::size_of::<u64>();
            sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut mem as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            );
            Self {
                host,
                page_size: ps as u64,
                mem_total: mem,
                prev: None,
            }
        }
    }

    fn cpu_ticks(&self) -> Option<CpuTicks> {
        let mut info = HostCpuLoadInfo::default();
        let mut count = (std::mem::size_of::<HostCpuLoadInfo>() / 4) as u32;
        // SAFETY: `info` is a HOST_CPU_LOAD_INFO-sized buffer; count is in `integer_t`s.
        let kr = unsafe {
            host_statistics(
                self.host,
                HOST_CPU_LOAD_INFO,
                (&mut info as *mut HostCpuLoadInfo).cast(),
                &mut count,
            )
        };
        (kr == 0).then_some(info.ticks)
    }

    fn mem_used(&self) -> u64 {
        let mut vm = VmStatistics64::default();
        let mut count = (std::mem::size_of::<VmStatistics64>() / 4) as u32;
        // SAFETY: `vm` matches `vm_statistics64`; the kernel fills at most `count` ints.
        let kr = unsafe {
            host_statistics64(
                self.host,
                HOST_VM_INFO64,
                (&mut vm as *mut VmStatistics64).cast(),
                &mut count,
            )
        };
        if kr == 0 {
            mem_used_bytes(&vm, self.page_size)
        } else {
            0
        }
    }

    /// Forget the previous CPU snapshot and take a fresh baseline.
    pub fn reset(&mut self) {
        self.prev = self.cpu_ticks();
    }

    /// Takes a sample. CPU is relative to the previous call (or `reset`).
    pub fn sample(&mut self) -> LoadSample {
        let cur = self.cpu_ticks();
        let cpu = match (self.prev, cur) {
            (Some(p), Some(c)) => cpu_usage(p, c),
            _ => 0.0,
        };
        self.prev = cur;
        LoadSample {
            cpu,
            mem_used_bytes: self.mem_used(),
            mem_total_bytes: self.mem_total,
        }
    }
}

impl Drop for LoadSampler {
    fn drop(&mut self) {
        // SAFETY: mach_host_self returns a send right we own.
        unsafe { mach_port_deallocate(mach_task_self(), self.host) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_half_busy() {
        // +30 user, +10 system, +50 idle, +10 nice => 50/100 busy
        let u = cpu_usage([100, 100, 100, 100], [130, 110, 150, 110]);
        assert!((u - 0.5).abs() < 1e-6);
    }

    #[test]
    fn cpu_no_ticks_is_zero() {
        assert_eq!(cpu_usage([5, 5, 5, 5], [5, 5, 5, 5]), 0.0);
    }

    #[test]
    fn cpu_counter_wraparound() {
        let prev = [u32::MAX - 9, 0, u32::MAX - 9, 0];
        let cur = [10, 0, 10, 0]; // +20 user, +20 idle
        assert!((cpu_usage(prev, cur) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn cpu_fully_idle_and_fully_busy() {
        assert_eq!(cpu_usage([0; 4], [0, 0, 100, 0]), 0.0);
        assert_eq!(cpu_usage([0; 4], [60, 40, 0, 0]), 1.0);
    }

    #[test]
    fn mem_used_sums_active_wired_compressed() {
        let vm = VmStatistics64 {
            active_count: 10,
            wire_count: 5,
            compressor_page_count: 1,
            inactive_count: 999,
            ..Default::default()
        };
        assert_eq!(mem_used_bytes(&vm, 16384), 16 * 16384);
    }

    #[test]
    fn live_sample_is_sane() {
        let mut s = LoadSampler::new();
        s.reset();
        let x = s.sample();
        assert!(x.mem_total_bytes > 0);
        assert!(x.mem_used_bytes > 0 && x.mem_used_bytes <= x.mem_total_bytes);
        assert!((0.0..=1.0).contains(&x.cpu));
    }
}
