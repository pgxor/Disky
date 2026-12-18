//! Reading and managing the Recycle Bin directly.
//!
//! Each drive keeps deleted items in `X:\$Recycle.Bin\<user SID>\`. Every item
//! is a pair: `$Rxxxxxx.ext`, the file or folder itself, and `$Ixxxxxx.ext`, a
//! small record of its original path, size and deletion time. Restoring an
//! item moves `$R` back to its original path and removes `$I`, which is what
//! File Explorer does.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Item {
    /// The `$I` record.
    pub info: PathBuf,
    /// The `$R` file or folder.
    pub data: PathBuf,
    /// Where it was deleted from, e.g. `C:\Users\me\Downloads\setup.exe`.
    pub original: String,
    /// Size in bytes, as recorded when it was deleted (folders: everything inside).
    pub size: u64,
    /// When it was deleted, Unix seconds.
    pub deleted: i64,
    pub is_dir: bool,
}

/// Seconds between 1601-01-01 (FILETIME) and 1970-01-01 (Unix).
const EPOCH_GAP: i64 = 11_644_473_600;

/// Parses a `$I` record: (size, deletion time, original path).
///
/// Version 1 (Windows Vista to 8.1) has a fixed 260-character path.
/// Version 2 (Windows 10 and later) stores the path's length first.
pub fn parse_info(b: &[u8]) -> Option<(u64, i64, String)> {
    let u64_at =
        |i: usize| -> Option<u64> { Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?)) };
    let version = u64_at(0)?;
    let size = u64_at(8)?;
    let filetime = u64_at(16)? as i64;
    let deleted = filetime / 10_000_000 - EPOCH_GAP;
    let utf16 = |bytes: &[u8]| -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    };
    let path = match version {
        1 => utf16(b.get(24..24 + 520).or_else(|| b.get(24..))?),
        2 => {
            let chars = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
            utf16(b.get(28..28 + chars * 2)?)
        }
        _ => return None,
    };
    (!path.is_empty()).then_some((size, deleted, path))
}

/// Every item in the Recycle Bins of the given drives that belongs to the
/// user with this SID. Other users' deleted files are never listed.
pub fn list(letters: &[char], sid: &str) -> Vec<Item> {
    let mut out = Vec::new();
    for &l in letters {
        let dir = PathBuf::from(format!("{l}:\\$Recycle.Bin\\{sid}"));
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else {
                continue;
            };
            let data = dir.join(format!("$R{rest}"));
            let Ok(meta) = fs::symlink_metadata(&data) else {
                continue;
            };
            let Ok(bytes) = fs::read(e.path()) else {
                continue;
            };
            let Some((size, deleted, original)) = parse_info(&bytes) else {
                continue;
            };
            out.push(Item {
                info: e.path(),
                data,
                original,
                size,
                deleted,
                is_dir: meta.is_dir(),
            });
        }
    }
    out.sort_by_key(|i| std::cmp::Reverse(i.size));
    out
}

/// A free path for a restored item: the original, or "name (restored).ext",
/// "name (restored 2).ext" and so on if something already took its place.
fn free_path(original: &Path) -> PathBuf {
    if fs::symlink_metadata(original).is_err() {
        return original.to_path_buf();
    }
    let stem = original
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let ext = original
        .extension()
        .map_or_else(String::new, |e| format!(".{}", e.to_string_lossy()));
    for n in 1.. {
        let tag = if n == 1 {
            "restored".to_string()
        } else {
            format!("restored {n}")
        };
        let p = original.with_file_name(format!("{stem} ({tag}){ext}"));
        if fs::symlink_metadata(&p).is_err() {
            return p;
        }
    }
    unreachable!()
}

/// Top-level folders a restore never writes into.
const SYSTEM_DIRS: [&str; 12] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "system volume information",
    "recovery",
    "boot",
    "efi",
    "config.msi",
    "msocache",
    "perflogs",
    "windows.old",
];

/// Where a restore may write `original`, or why not.
///
/// The `$I` record lives in the user's own Recycle Bin folder, so any program
/// the user runs, even without administrator rights, could rewrite the path
/// in it. Disky runs as administrator, so it must not write anywhere the user
/// couldn't: only plain paths on the same drive as the bin, outside Windows,
/// program and system folders and other users' profiles, checked after
/// following any links in the folders that already exist.
pub fn restore_target(original: &str, bin: &Path, profile: Option<&Path>) -> io::Result<PathBuf> {
    let refuse = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, why.to_string());
    let bin_drive = bin
        .to_str()
        .map(|b| b.trim_start_matches(r"\\?\"))
        .and_then(|b| b.chars().next())
        .map(|c| c.to_ascii_uppercase());
    let b = original.as_bytes();
    if b.len() < 4
        || !b[0].is_ascii_alphabetic()
        || b[1] != b':'
        || b[2] != b'\\'
        || Some((b[0] as char).to_ascii_uppercase()) != bin_drive
    {
        return Err(refuse("not a path on this drive"));
    }
    let parts: Vec<&str> = original[3..].split(['\\', '/']).collect();
    if parts.iter().any(|p| {
        p.is_empty() || *p == "." || *p == ".." || p.contains(':') || p.ends_with(['.', ' '])
    }) {
        return Err(refuse("not a plain path"));
    }
    if parts.len() < 2 {
        return Err(refuse("Disky doesn't restore files into the drive's root"));
    }
    // Follow links in the part that exists, then check where it really leads.
    let mut real = PathBuf::from(&original[..3]);
    let mut rest = 0;
    for (i, p) in parts.iter().enumerate() {
        let next = real.join(p);
        if fs::symlink_metadata(&next).is_err() {
            break;
        }
        real = fs::canonicalize(&next)?;
        rest = i + 1;
    }
    let real_s = real
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let mut full = PathBuf::from(&real_s);
    for p in &parts[rest..] {
        full.push(p);
    }
    let full_s = full.to_string_lossy().to_lowercase();
    if full_s.as_bytes().first().map(|c| c.to_ascii_uppercase()) != bin_drive.map(|c| c as u8) {
        return Err(refuse("leads to another drive"));
    }
    let comps: Vec<&str> = full_s[3..].split('\\').filter(|c| !c.is_empty()).collect();
    let top = comps.first().copied().unwrap_or("");
    if top.starts_with('$') || SYSTEM_DIRS.contains(&top) {
        return Err(refuse("a Windows or program folder"));
    }
    if top == "users" {
        let own = profile
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_lowercase());
        match comps.get(1) {
            Some(&"public") => {}
            Some(u) if Some(u.to_string()) == own => {}
            _ => return Err(refuse("another user's folder")),
        }
        if comps.len() < 3 {
            return Err(refuse("not inside a profile folder"));
        }
    }
    Ok(full)
}

/// Moves an item back where it came from. Returns where it ended up.
pub fn restore(item: &Item) -> io::Result<PathBuf> {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let original = restore_target(&item.original, &item.info, profile.as_deref())?;
    let target = free_path(&original);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&item.data, &target)?;
    let _ = fs::remove_file(&item.info);
    Ok(target)
}

fn clear_readonly(p: &Path) {
    if let Ok(meta) = fs::symlink_metadata(p) {
        // Never through a link: that would change a file outside the bin.
        if meta.file_type().is_symlink() {
            return;
        }
        let mut perm = meta.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = fs::set_permissions(p, perm);
        }
        if meta.is_dir()
            && let Ok(entries) = fs::read_dir(p)
        {
            for e in entries.flatten() {
                clear_readonly(&e.path());
            }
        }
    }
}

/// Deletes an item for good.
pub fn purge(item: &Item) -> io::Result<()> {
    let remove = |p: &Path| {
        if item.is_dir {
            fs::remove_dir_all(p)
        } else {
            fs::remove_file(p)
        }
    };
    if remove(&item.data).is_err() {
        // Read-only files can't be deleted until the flag is cleared.
        clear_readonly(&item.data);
        remove(&item.data)?;
    }
    let _ = fs::remove_file(&item.info);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: u64, size: u64, unix: i64, path: &str) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(version.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend((((unix + EPOCH_GAP) * 10_000_000) as u64).to_le_bytes());
        let units: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        if version == 2 {
            b.extend((units.len() as u32).to_le_bytes());
        }
        for u in &units {
            b.extend(u.to_le_bytes());
        }
        if version == 1 {
            b.resize(24 + 520, 0);
        }
        b
    }

    /// `$I` files are written by unelevated programs: any bytes must be
    /// refused or read safely, never panic.
    #[test]
    fn damaged_info_files_dont_panic() {
        let mut seed = 0xD1B5_4A32_D192_ED03_u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let good = [
            record(2, 1234, 1_700_000_000, r"C:\Users\me\a.txt"),
            record(1, 99, 1_600_000_000, r"D:\x\y.bin"),
        ];
        for i in 0..20_000 {
            let mut b = good[i % 2].clone();
            for _ in 0..(rand() % 8) {
                let at = (rand() as usize) % b.len();
                b[at] = rand() as u8;
            }
            // Lengths near u32::MAX in the v2 name count.
            if i % 5 == 0 && b.len() > 28 {
                b[24..28].copy_from_slice(&(u32::MAX - (rand() % 4) as u32).to_le_bytes());
            }
            let cut = (rand() as usize) % (b.len() + 1);
            let _ = parse_info(&b[..cut]);
        }
        let mut junk = vec![0u8; 4096];
        for _ in 0..2_000 {
            let n = (rand() as usize) % junk.len();
            junk[..n].iter_mut().for_each(|x| *x = rand() as u8);
            let _ = parse_info(&junk[..n]);
        }
    }

    #[test]
    fn reads_both_record_versions() {
        let p = r"C:\Users\me\Downloads\Résumé.pdf";
        assert_eq!(
            parse_info(&record(2, 1234, 1_700_000_000, p)),
            Some((1234, 1_700_000_000, p.to_string()))
        );
        assert_eq!(
            parse_info(&record(1, 99, 1_600_000_000, r"D:\a.txt")),
            Some((99, 1_600_000_000, r"D:\a.txt".to_string()))
        );
        assert_eq!(parse_info(&[1, 2, 3]), None);
        assert_eq!(parse_info(&record(7, 1, 1, "x")), None);
    }

    #[test]
    fn refuses_restores_a_planted_record_could_abuse() {
        let bin = Path::new(r"C:\$Recycle.Bin\S-1-5-21-1\$IABC.dll");
        let me = Some(Path::new(r"C:\Users\me"));
        let no = |p: &str| assert!(restore_target(p, bin, me).is_err(), "{p} was allowed");
        no(r"C:\Windows\System32\evil.dll");
        no(r"c:\program files\App\x.exe");
        no(r"C:\ProgramData\Microsoft\x.dll");
        no(r"C:\Users\other\Desktop\x.txt");
        no(r"C:\Users\me");
        no(r"C:\evil.dll");
        no(r"C:\Users\me\..\..\Windows\x.dll");
        no(r"C:\Users\me\doc.txt:stream");
        no(r"D:\Data\x.txt");
        no(r"\\server\share\x.txt");
        no(r"C:\$Recycle.Bin\x");
        no(r"C:\Windows.\x.dll");
        let ok = |p: &str| assert!(restore_target(p, bin, me).is_ok(), "{p} was refused");
        ok(r"C:\Users\me\Downloads\setup.exe");
        ok(r"C:\Users\Public\Documents\a.txt");
        ok(r"C:\Games\save.dat");
    }

    #[test]
    fn restores_beside_an_existing_file_and_purges() {
        let dir = crate::test_temp_dir().join(format!("disky-bin-{}", std::process::id()));
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let original = dir.join("docs").join("note.txt");
        let item = |n: &str| Item {
            info: bin.join(format!("$I{n}.txt")),
            data: bin.join(format!("$R{n}.txt")),
            original: original.to_string_lossy().into_owned(),
            size: 5,
            deleted: 0,
            is_dir: false,
        };
        for n in ["A", "B", "C"] {
            fs::write(item(n).data, n).unwrap();
            fs::write(item(n).info, "i").unwrap();
        }
        // The first goes back to its place (its folder is recreated), the second beside it.
        assert_eq!(restore(&item("A")).unwrap(), original);
        let second = restore(&item("B")).unwrap();
        assert_eq!(second.file_name().unwrap(), "note (restored).txt");
        assert_eq!(fs::read_to_string(&second).unwrap(), "B");
        assert!(!item("A").info.exists());
        purge(&item("C")).unwrap();
        assert!(!item("C").data.exists() && !item("C").info.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
