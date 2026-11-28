//! Working set / private bytes of this process (what Task Manager → Details
//! shows as "Working set" and "Commit size").

use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Instant;

use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub working_set_mb: f64,
    pub private_mb: f64,
}

static START: OnceLock<Instant> = OnceLock::new();
static LOG: Mutex<Vec<(f64, String, Sample)>> = Mutex::new(Vec::new());

pub fn sample() -> Sample {
    // SAFETY: zeroed is valid for this plain-data struct; the size field is set
    // before the call, and GetCurrentProcess returns a pseudo-handle.
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            c.cb,
        );
        Sample {
            working_set_mb: c.WorkingSetSize as f64 / 1_048_576.0,
            private_mb: c.PrivateUsage as f64 / 1_048_576.0,
        }
    }
}

pub fn log(what: &str) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    let s = sample();
    println!(
        "{t:>7.1}s  {what:<28} working set {:>6.1} MB   private {:>6.1} MB",
        s.working_set_mb, s.private_mb
    );
    if let Ok(mut l) = LOG.lock() {
        l.push((t, what.to_owned(), s));
    }
}

pub fn print_summary() {
    let Ok(l) = LOG.lock() else { return };
    println!("\n== S2 summary (for docs/spikes/S2.md)");
    println!("| t (s) | state | working set (MB) | private (MB) |");
    println!("|---|---|---|---|");
    for (t, what, s) in l.iter().filter(|(_, w, _)| !w.starts_with("tick")) {
        println!(
            "| {t:.1} | {what} | {:.1} | {:.1} |",
            s.working_set_mb, s.private_mb
        );
    }
}
