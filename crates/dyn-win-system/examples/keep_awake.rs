//! Keep Awake on, then off, reading the system's execution state each time (it carries the
//! power requests of every process). Leaves nothing behind.
//! `cargo run -p dyn-win-system --example keep_awake [hold-secs]`
//!
//! While it holds, an elevated `powercfg /requests` lists "22nd Dynamic: Keep Awake" under
//! DISPLAY and SYSTEM.

#[cfg(not(windows))]
fn main() {
    eprintln!("dyn-win-system is Windows only");
}

#[cfg(windows)]
fn main() {
    use dyn_core::{Event, EventSink};
    use dyn_win_system::KeepAwake;
    use std::sync::Arc;
    use std::time::Duration;
    use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};

    fn state() -> u32 {
        let mut out = 0u32;
        // SAFETY: a 4-byte output buffer for SystemExecutionState.
        let st = unsafe {
            CallNtPowerInformation(SystemExecutionState, None, 0, Some((&mut out as *mut u32).cast()), 4)
        };
        if st.is_err() {
            eprintln!("CallNtPowerInformation: {st:?}");
        }
        out
    }
    let show = |label: &str| {
        let s = state();
        println!(
            "{label}: execution state {s:#x} (system required {}, display required {})",
            s & ES_SYSTEM_REQUIRED.0 != 0,
            s & ES_DISPLAY_REQUIRED.0 != 0
        );
    };

    let secs: u64 = std::env::args().skip(1).find_map(|a| a.parse().ok()).unwrap_or(3);
    let sink: EventSink = Arc::new(|e: Event| {
        if let Event::KeepAwake(k) = e {
            println!("event: KeepAwake on={} until={:?}", k.on, k.until);
        }
    });
    let mut k = KeepAwake::new(sink);
    show("before");
    k.set(true, Some(60));
    std::thread::sleep(Duration::from_millis(200));
    show("on (60 min)");
    std::thread::sleep(Duration::from_secs(secs));
    k.set(false, None);
    show("off");
}
