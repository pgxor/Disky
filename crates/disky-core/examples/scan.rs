//! Command-line scan, handy for testing the engine on its own.
//! Run from an administrator terminal:
//!     cargo run --release -p disky-core --example scan -- C

use std::time::Instant;

use disky_core::{ROOT, mft, units, volumes, walk};

fn main() {
    let letter = std::env::args().nth(1).and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
    let vols = volumes::list();
    let Some(vol) = vols.iter().find(|v| v.letter == letter) else {
        eprintln!("Drive {letter}: not found. Drives: {:?}", vols.iter().map(|v| v.letter).collect::<Vec<_>>());
        std::process::exit(1);
    };
    println!("Scanning {} [{}], {} used…", vol.title(), vol.fs, units::size(vol.used()));

    let t0 = Instant::now();
    let progress = |_p: f32| {};
    let (tree, method) = if vol.fs.eq_ignore_ascii_case("NTFS") {
        match mft::scan(letter, &progress) {
            Ok(t) => (t, "MFT"),
            Err(e) => {
                eprintln!("MFT read failed ({e}); falling back to a folder walk. Is this an administrator terminal?");
                (walk::scan(vol.root().as_ref(), &format!("{letter}:"), vol.cluster, vol.used(), &progress), "walk")
            }
        }
    } else {
        (walk::scan(vol.root().as_ref(), &format!("{letter}:"), vol.cluster, vol.used(), &progress), "walk")
    };
    let secs = t0.elapsed().as_secs_f64();

    let root = tree.node(ROOT);
    println!(
        "{method}: {} files, {} folders, {} on disk in {secs:.2} s. Tree memory: {}",
        units::count(tree.total_files),
        units::count(tree.total_dirs),
        units::size(root.size),
        units::size(tree.memory_bytes() as u64)
    );
    for c in tree.sorted_children(ROOT).into_iter().take(12) {
        let n = tree.node(c);
        println!("  {:>10}  {:>6}  {}", units::size(n.size), units::pct(n.size as f64 / root.size.max(1) as f64), tree.name(c));
    }
}
