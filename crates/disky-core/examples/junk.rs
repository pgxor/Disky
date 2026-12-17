//! Measures what the Junk Sweeper would clean on this PC. It never deletes
//! anything.
//!
//! cargo run --release -p disky-core --example junk -- [all]
//!
//! Without admin rights some Windows folders can't be read, so their sizes
//! are smaller than the app shows.

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::time::Instant;

use disky_core::junk::{self, Env, GROUPS};
use disky_core::units;

fn main() {
    let all = std::env::args().any(|a| a == "all");
    let t = Instant::now();
    let rules = junk::rules();
    let parsed = t.elapsed();
    let env = Env::current();
    let progress = AtomicU32::new(0);
    let cancel = AtomicBool::new(false);
    let t = Instant::now();
    let s = junk::scan(&rules, &env, &progress, &cancel);
    let scanned = t.elapsed();

    println!(
        "{} rules parsed in {:.1?}; {} installed; scan took {:.2?}; memory {}",
        rules.len(),
        parsed,
        s.detected,
        scanned,
        units::size(private_working_set())
    );
    for g in GROUPS {
        let items: Vec<_> = s
            .found
            .iter()
            .filter(|f| rules[f.rule as usize].group == g)
            .collect();
        if items.is_empty() {
            continue;
        }
        let bytes: u64 = items.iter().map(|f| f.bytes).sum();
        let rec: u64 = items
            .iter()
            .filter(|f| rules[f.rule as usize].recommended)
            .map(|f| f.bytes)
            .sum();
        println!(
            "\n{} — {} ({} recommended)",
            g.name(),
            units::size(bytes),
            units::size(rec)
        );
        let mut items = items;
        items.sort_by_key(|f| std::cmp::Reverse(f.bytes));
        for f in items.iter().take(if all { usize::MAX } else { 12 }) {
            let r = &rules[f.rule as usize];
            println!(
                "  {} {:<44} {:>10} {:>8} files  [{}]  {}",
                if r.recommended { "x" } else { " " },
                r.name,
                units::size(f.bytes),
                f.files,
                r.source.name(),
                f.place
            );
        }
    }
    let total: u64 = s.found.iter().map(|f| f.bytes).sum();
    let rec: u64 = s
        .found
        .iter()
        .filter(|f| rules[f.rule as usize].recommended)
        .map(|f| f.bytes)
        .sum();
    println!(
        "\nTotal {} in {} items; recommended {}",
        units::size(total),
        s.found.len(),
        units::size(rec)
    );
}

/// The number Task Manager shows in its Memory column.
fn private_working_set() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed counters struct with its size set is valid input.
    let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) };
    c.PrivateWorkingSetSize as u64
}
