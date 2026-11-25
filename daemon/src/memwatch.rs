//! Memory watch: make a leak name itself.
//!
//! On 2026-11-23 the installed daemon was holding 1.47 GB, nearly all of it in a
//! single 2 GiB anonymous mapping — one buffer that had doubled its way up and
//! never shrunk. It grew in a burst at some point in three days and then sat
//! flat, and reading the code did not find it. A profiler attached for a day
//! would; this is the same answer, always on (ADR 0053):
//!
//! - **Tripwire.** The global allocator wraps `System` and, for any single
//!   allocation or growing reallocation of `TRIPWIRE_BYTES` or more, writes a
//!   backtrace to stderr (the app tees it into `openkb-kvm.log`). A buffer that
//!   doubles to 2 GiB crosses 64, 128, … 2048 MiB, so it reports itself several
//!   times with the code that grew it. Allocations that size are rare, so the
//!   cost is one comparison per allocation.
//! - **Sampler.** Resident memory every minute: a line every 15 minutes, and a
//!   warning the minute it jumps by `JUMP_BYTES`, so a jump lines up with
//!   whatever else the log says happened then.
//!
//! Both are bounded: at most `MAX_REPORTS` backtraces per run.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tracing::{info, warn};

/// Single allocations at or above this size are reported with a backtrace.
pub const TRIPWIRE_BYTES: usize = 64 * 1024 * 1024;
/// Backtraces per process lifetime — enough for one buffer doubling to 2 GiB
/// several times over, few enough that a log can't fill with them.
pub const MAX_REPORTS: usize = 32;
/// Resident growth within one sample that is logged as a warning.
pub const JUMP_BYTES: u64 = 64 * 1024 * 1024;

const SAMPLE_EVERY: Duration = Duration::from_secs(60);
const LINE_EVERY_SAMPLES: u32 = 15;

static REPORTS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // Set while a report is being written: capturing and printing a backtrace
    // allocates, and those allocations must not report themselves.
    static REPORTING: Cell<bool> = const { Cell::new(false) };
}

/// The global allocator. `System`, plus the tripwire.
pub struct Tripwire;

/// Whether an allocation of `new` bytes (growing from `old`) should be reported.
pub fn crosses_tripwire(old: usize, new: usize) -> bool {
    new >= TRIPWIRE_BYTES && new > old
}

#[cold]
#[inline(never)]
fn report(kind: &str, old: usize, new: usize) {
    let entered = REPORTING
        .try_with(|r| {
            if r.get() {
                false
            } else {
                r.set(true);
                true
            }
        })
        .unwrap_or(false); // thread-local already torn down: stay quiet
    if !entered {
        return;
    }
    let n = REPORTS.fetch_add(1, Ordering::Relaxed);
    if n < MAX_REPORTS {
        let bt = std::backtrace::Backtrace::force_capture();
        let mut err = std::io::stderr().lock();
        let _ = writeln!(
            err,
            "[memwatch] large {kind}: {} MiB -> {} MiB (report {}/{MAX_REPORTS}, resident {} MiB)\n{bt}",
            old >> 20,
            new >> 20,
            n + 1,
            resident_bytes().map(|b| b >> 20).unwrap_or(0),
        );
    }
    let _ = REPORTING.try_with(|r| r.set(false));
}

unsafe impl GlobalAlloc for Tripwire {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if crosses_tripwire(0, layout.size()) {
            report("allocation", 0, layout.size());
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if crosses_tripwire(0, layout.size()) {
            report("zeroed allocation", 0, layout.size());
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if crosses_tripwire(layout.size(), new_size) {
            report("reallocation", layout.size(), new_size);
        }
        System.realloc(ptr, layout, new_size)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

/// `VmRSS` from a `/proc/<pid>/status` body, in bytes.
pub fn parse_vmrss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// This process's resident memory, where the platform makes it cheap to read.
#[cfg(target_os = "linux")]
pub fn resident_bytes() -> Option<u64> {
    parse_vmrss(&std::fs::read_to_string("/proc/self/status").ok()?)
}

#[cfg(not(target_os = "linux"))]
pub fn resident_bytes() -> Option<u64> {
    None // macOS/Windows: the tripwire still runs; the sampler is Linux-only for now.
}

/// Start the once-a-minute resident-memory sampler.
pub fn spawn_sampler() {
    let Some(first) = resident_bytes() else {
        return;
    };
    info!(
        "memwatch: resident {} MiB at start (tripwire {} MiB)",
        first >> 20,
        TRIPWIRE_BYTES >> 20
    );
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SAMPLE_EVERY);
        tick.tick().await;
        let (mut last, mut n) = (first, 0u32);
        loop {
            tick.tick().await;
            let Some(now) = resident_bytes() else {
                continue;
            };
            n += 1;
            if now >= last + JUMP_BYTES {
                warn!(
                    "memwatch: resident jumped {} MiB -> {} MiB in the last minute",
                    last >> 20,
                    now >> 20
                );
            } else if n % LINE_EVERY_SAMPLES == 0 {
                info!("memwatch: resident {} MiB", now >> 20);
            }
            last = now;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tripwire_fires_on_large_and_growing_only() {
        assert!(!crosses_tripwire(0, TRIPWIRE_BYTES - 1));
        assert!(crosses_tripwire(0, TRIPWIRE_BYTES));
        assert!(crosses_tripwire(TRIPWIRE_BYTES, 2 * TRIPWIRE_BYTES));
        // Shrinking or same-size reallocations are not growth.
        assert!(!crosses_tripwire(2 * TRIPWIRE_BYTES, TRIPWIRE_BYTES));
        assert!(!crosses_tripwire(TRIPWIRE_BYTES, TRIPWIRE_BYTES));
    }

    #[test]
    fn parses_vmrss() {
        let status = "Name:\tx\nVmPeak:\t 9 kB\nVmRSS:\t 1545372 kB\nThreads:\t29\n";
        assert_eq!(parse_vmrss(status), Some(1545372 * 1024));
        assert_eq!(parse_vmrss("Name:\tx\n"), None);
    }

    // Runs through the real global allocator: main.rs installs `Tripwire`, and
    // the bin's test harness is built from main.rs. Proves a large allocation
    // reports (and that reporting, which allocates, does not recurse or hang).
    #[test]
    fn a_large_allocation_is_reported() {
        let before = REPORTS.load(Ordering::Relaxed);
        let big = std::hint::black_box(vec![1u8; TRIPWIRE_BYTES + 1024]);
        assert!(REPORTS.load(Ordering::Relaxed) > before);
        drop(big);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_own_resident_memory() {
        assert!(resident_bytes().unwrap() > 0);
    }
}
