//! Scans an NTFS drive, then follows its change journal and prints what it
//! applies to the tree, every two seconds. Needs an elevated terminal.
//! Usage: cargo run --release -p disky-core --example live -- C
//! Create, grow, rename or delete files on the drive to see them arrive.
//! Stops after 60 seconds.

use std::time::{Duration, Instant};

use disky_core::usn::{Change, Journal};
use disky_core::{ROOT, mft, units};

fn main() {
    let letter = std::env::args()
        .nth(1)
        .and_then(|s| s.chars().next())
        .unwrap_or('C')
        .to_ascii_uppercase();
    let mut journal = match Journal::open(letter) {
        Ok(j) => j,
        Err(e) => {
            eprintln!(
                "Can't open the change journal of {letter}: ({e}). Run from an elevated terminal."
            );
            return;
        }
    };
    let started = Instant::now();
    let mut tree = match mft::scan(letter, &|_| {}) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Can't read the file table: {e}");
            return;
        }
    };
    tree.spill_to_disk().expect("temp file");
    println!(
        "Scanned {letter}: {} in {} files, {:.1} s. Watching for 60 s…",
        units::size(tree.node(ROOT).size),
        units::count(tree.total_files),
        started.elapsed().as_secs_f64()
    );
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_secs(2));
        let changes = match journal.read() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Journal lost: {e}");
                return;
            }
        };
        let mut applied = 0;
        for c in &changes {
            let (what, done) = match c {
                Change::Gone { record } => {
                    let path = tree.record_node(*record).map(|n| tree.path(n));
                    let done = tree.live_remove(*record);
                    (format!("deleted {}", path.unwrap_or_default()), done)
                }
                Change::Upsert {
                    record,
                    parent,
                    name,
                    dir,
                    size,
                    logical,
                    mtime,
                } => {
                    let done = tree
                        .live_upsert(*record, *parent, name, *dir, *size, *logical, *mtime)
                        .expect("room for changes");
                    let path = tree
                        .record_node(*record)
                        .map_or_else(|| name.clone(), |n| tree.path(n));
                    (format!("{path}  {}", units::size(*logical)), done)
                }
            };
            if done {
                applied += 1;
                if applied <= 20 {
                    println!("  {what}");
                }
            }
        }
        if !changes.is_empty() {
            println!(
                "{} journal records, {applied} applied. {letter}: now {} in {} files.",
                changes.len(),
                units::size(tree.node(ROOT).size),
                units::count(tree.total_files)
            );
        }
    }
}
