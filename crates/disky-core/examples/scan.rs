//! Command-line scan, handy for testing the engine on its own.
//! Run from an administrator terminal:
//!     cargo run --release -p disky-core --example scan -- C

use std::time::Instant;

use disky_core::{ROOT, mft, units, volumes, walk};

fn main() {
    let letter = std::env::args()
        .nth(1)
        .and_then(|s| s.chars().next())
        .unwrap_or('C')
        .to_ascii_uppercase();
    let vols = volumes::list();
    let Some(vol) = vols.iter().find(|v| v.letter == letter) else {
        eprintln!(
            "Drive {letter}: not found. Drives: {:?}",
            vols.iter().map(|v| v.letter).collect::<Vec<_>>()
        );
        std::process::exit(1);
    };
    println!(
        "Scanning {} [{}], {} used…",
        vol.title(),
        vol.fs,
        units::size(vol.used())
    );

    let t0 = Instant::now();
    let progress = |_p: f32| {};
    let (tree, method) = if vol.fs.eq_ignore_ascii_case("NTFS") {
        match mft::scan(letter, &progress) {
            Ok(t) => (t, "MFT"),
            Err(e) => {
                eprintln!(
                    "MFT read failed ({e}); falling back to a folder walk. Is this an administrator terminal?"
                );
                (
                    walk::scan(
                        vol.root().as_ref(),
                        &format!("{letter}:"),
                        vol.cluster,
                        vol.used(),
                        &progress,
                    ),
                    "walk",
                )
            }
        }
    } else {
        (
            walk::scan(
                vol.root().as_ref(),
                &format!("{letter}:"),
                vol.cluster,
                vol.used(),
                &progress,
            ),
            "walk",
        )
    };
    let secs = t0.elapsed().as_secs_f64();

    let root = *tree.node(ROOT);
    println!(
        "{method}: {} files, {} folders, {} on disk in {secs:.2} s. Tree memory: {}",
        units::count(tree.total_files),
        units::count(tree.total_dirs),
        units::size(root.size),
        units::size(tree.memory_bytes() as u64)
    );
    let before = private_working_set();
    let mut tree = tree;
    let spill = Instant::now();
    tree.spill_to_disk()
        .expect("could not create the mapped file");
    // Touch every node, like browsing the whole map would.
    let total: u64 = (0..tree.len() as u32)
        .map(|i| tree.node(i).files as u64)
        .sum();
    let after = private_working_set();
    println!(
        "Private working set (Task Manager's Memory column): {} with the tree in memory, {} after moving it to the mapped file ({:.2} s, checksum {total})",
        units::size(before),
        units::size(after),
        spill.elapsed().as_secs_f64()
    );
    let tiles = disky_core::treemap::layout(&tree, ROOT, 1100.0, 650.0, &Default::default());
    println!(
        "Treemap at 1100x650: {} tiles ({} folder boxes)",
        tiles.len(),
        tiles.iter().filter(|t| t.header).count()
    );
    for t in tiles.iter().take(8) {
        println!(
            "  tile {:>7.0} x {:<5.0} header={} other={} {}",
            t.rect.w,
            t.rect.h,
            t.header,
            t.other,
            tree.name(t.node)
        );
    }
    {
        use disky_core::insights::{Group, analyze};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        for g in [
            Group::Size,
            Group::Age,
            Group::Kind,
            Group::Size,
            Group::Age,
            Group::Kind,
        ] {
            let started = std::time::Instant::now();
            let ins = analyze(&tree, ROOT, g, None, &[], 500, now);
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            println!("{g:?} page: {ms:.0} ms");
            for (i, name) in g.names().iter().enumerate() {
                println!(
                    "  {:<20} {:>10} {:>9} files",
                    name,
                    units::size(ins.bytes[i]),
                    units::count(ins.files[i])
                );
            }
            if let Some(&f) = ins.top.first() {
                println!("  largest: {}", tree.path(f));
            }
        }
    }
    if let Some(users) = tree.children(ROOT).find(|&c| tree.name(c) == "Users") {
        use disky_core::insights::find_files;
        let found = find_files(&tree, users, &[], usize::MAX, |_, n| n.logical >= 1 << 20);
        let cands: Vec<disky_core::dupes::Candidate> = found
            .top
            .iter()
            .map(|&id| disky_core::dupes::Candidate {
                id,
                len: tree.node(id).logical,
                path: tree.path(id),
            })
            .collect();
        let n = cands.len();
        let started = Instant::now();
        let groups =
            disky_core::dupes::find(cands, &|_| {}, &std::sync::atomic::AtomicBool::new(false));
        let wasted: u64 = groups.iter().map(|g| g[0].len * (g.len() as u64 - 1)).sum();
        println!(
            "Duplicates in Users (files of 1 MB or more): {n} candidates, {} groups, {} wasted, {:.1} s",
            groups.len(),
            units::size(wasted),
            started.elapsed().as_secs_f64()
        );
        for g in groups.iter().take(3) {
            println!("  {} x {}: {}", g.len(), units::size(g[0].len), g[0].path);
        }
    }
    for c in tree.sorted_children(ROOT).into_iter().take(12) {
        let n = tree.node(c);
        println!(
            "  {:>10}  {:>6}  {}",
            units::size(n.size),
            units::pct(n.size as f64 / root.size.max(1) as f64),
            tree.name(c)
        );
    }
}

/// The number Task Manager shows in its Memory column.
fn private_working_set() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) };
    c.PrivateWorkingSetSize as u64
}
