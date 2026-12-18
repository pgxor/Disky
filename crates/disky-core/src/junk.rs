//! Junk Sweeper: finds and removes files that Windows and programs can do
//! without, such as caches, temporary files, logs and crash dumps.
//!
//! Rules use the winapp2.ini format (<https://github.com/MoscaDotTo/Winapp2>).
//! Three rule sets are built in, read in this order:
//! - `rules/windows.ini`: Disky's own Windows rules.
//! - `rules/bleachbit.ini`: BleachBit's Windows cleaners, converted by
//!   `tools/import_bleachbit.py`.
//! - `rules/winapp2.ini`: the Winapp2 community list (CC BY-SA 4.0).
//!
//! Only `FileKey` rules are used. Registry clean-up frees no space, and nothing
//! is shredded or wiped: files are deleted the normal way.
//!
//! Safety, beyond what the rules say:
//! - Reparse points (junctions, symbolic links, cloud placeholders) are never
//!   followed or deleted.
//! - A rule may not sweep a whole top-level folder (a drive, Windows, Program
//!   Files, a user's profile, Documents and so on). Such keys are skipped.
//! - A file is counted once even when several rules match it.

use std::collections::HashSet;
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;

pub const WINDOWS_RULES: &str = include_str!("../rules/windows.ini");
pub const BLEACHBIT_RULES: &str = include_str!("../rules/bleachbit.ini");
pub const WINAPP2_RULES: &str = include_str!("../rules/winapp2.ini");

const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Group {
    Windows,
    Browsers,
    Internet,
    Multimedia,
    Utilities,
    Applications,
    Games,
    Developer,
    Custom,
}

pub const GROUPS: [Group; 9] = [
    Group::Windows,
    Group::Browsers,
    Group::Internet,
    Group::Multimedia,
    Group::Utilities,
    Group::Applications,
    Group::Games,
    Group::Developer,
    Group::Custom,
];

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Windows => "Windows",
            Group::Browsers => "Web browsers",
            Group::Internet => "Internet",
            Group::Multimedia => "Multimedia",
            Group::Utilities => "Utilities",
            Group::Applications => "Applications",
            Group::Games => "Games",
            Group::Developer => "Developer tools",
            Group::Custom => "Your own rules",
        }
    }

    fn from_name(s: &str) -> Option<Group> {
        GROUPS
            .into_iter()
            .find(|g| g.name().eq_ignore_ascii_case(s))
    }

    /// Winapp2's LangSecRef numbers.
    fn from_langsecref(s: &str) -> Option<Group> {
        Some(match s.trim() {
            "3001" | "3005" | "3006" | "3026" | "3027" | "3028" | "3029" | "3033" | "3034" => {
                Group::Browsers
            }
            "3021" => Group::Applications,
            "3022" | "3030" => Group::Internet,
            "3023" => Group::Multimedia,
            "3024" => Group::Utilities,
            "3025" | "3031" => Group::Windows,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Disky,
    BleachBit,
    Winapp2,
    /// Rules the user wrote in Settings.
    Custom,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Disky => "Disky",
            Source::BleachBit => "BleachBit",
            Source::Winapp2 => "Winapp2",
            Source::Custom => "Yours",
        }
    }
}

/// One cleaner entry, such as "Google Chrome Caches".
#[derive(Debug)]
pub struct Rule<'a> {
    pub name: &'a str,
    pub group: Group,
    pub source: Source,
    /// Selected by default.
    pub recommended: bool,
    pub warning: Option<&'a str>,
    detect: Vec<&'a str>,
    detect_file: Vec<&'a str>,
    detect_os: Option<&'a str>,
    special: Option<&'a str>,
    files: Vec<&'a str>,
    excludes: Vec<&'a str>,
}

/// Words in a Winapp2 entry's name that mean it removes personal data,
/// settings or files needed later, rather than disposable files. Such entries are listed but not
/// selected by default.
const PERSONAL: [&str; 55] = [
    "cookie",
    "histor",
    "session",
    "password",
    "bookmark",
    "autofill",
    " form",
    "save",
    "sync",
    "backup",
    "setting",
    "preference",
    "recent",
    "mru",
    "download",
    "tabs",
    "login",
    "credential",
    "storage",
    "indexeddb",
    "database",
    "site data",
    "web data",
    "extension",
    "quota",
    "username",
    "privacy",
    "pinned",
    "search engine",
    "handler",
    "shopping",
    "insight",
    "permission",
    "profile",
    "account",
    "certificate",
    "wallet",
    "note",
    "mail",
    "message",
    "chat",
    "journal",
    "archive",
    "sandbox",
    "virtual",
    "snapshot",
    "config",
    "favorite",
    "playlist",
    "library",
    "web app",
    "security",
    // Not personal, but needed later: Windows' diagnostics and installers'
    // repair copies.
    "event log",
    "installation package",
    "installer cache",
];

/// Parses all built-in rule sets, in order.
pub fn rules() -> Vec<Rule<'static>> {
    rules_from(true, true, true)
}

/// Parses the chosen built-in rule sets, in the usual order.
pub fn rules_from(disky: bool, bleachbit: bool, winapp2: bool) -> Vec<Rule<'static>> {
    let mut out = Vec::new();
    if disky {
        out.extend(parse(WINDOWS_RULES, Source::Disky));
    }
    if bleachbit {
        out.extend(parse(BLEACHBIT_RULES, Source::BleachBit));
    }
    if winapp2 {
        out.extend(parse(WINAPP2_RULES, Source::Winapp2));
    }
    out
}

/// Turns the user's own rules, one `folder|files|flags` line each (the part
/// after `FileKey1=` in winapp2.ini), into rule text for `parse` with
/// `Source::Custom`. Lines starting with `;` or `#` are comments.
pub fn custom_rules_text(lines: &[String]) -> String {
    let mut out = String::new();
    for l in lines {
        let l = l.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        let key = if l.contains('|') {
            l.to_string()
        } else {
            format!("{l}|*|RECURSE")
        };
        let dir = key.split('|').next().unwrap_or("").trim_end_matches('\\');
        let name = dir.rsplit('\\').next().unwrap_or(dir);
        out.push_str(&format!(
            "[{name} ({dir})]\nGroup=Your own rules\nDefault=True\nFileKey1={key}\n\n"
        ));
    }
    out
}

/// Parses rules in winapp2.ini format. Disky's own files may also give
/// `Group=` and `Default=True`.
pub fn parse(text: &str, source: Source) -> Vec<Rule<'_>> {
    struct Pending<'a> {
        rule: Rule<'a>,
        langsecref: Option<&'a str>,
        section: Option<&'a str>,
        group: Option<&'a str>,
        default: bool,
    }
    fn finish<'a>(p: Pending<'a>, out: &mut Vec<Rule<'a>>) {
        let mut r = p.rule;
        if r.files.is_empty() {
            return;
        }
        r.group = p
            .group
            .and_then(Group::from_name)
            .or_else(|| {
                p.section.and_then(|s| {
                    if s.eq_ignore_ascii_case("games") {
                        Some(Group::Games)
                    } else if s.to_ascii_lowercase().contains("web browser") {
                        Some(Group::Browsers)
                    } else {
                        None
                    }
                })
            })
            .or_else(|| p.langsecref.and_then(Group::from_langsecref))
            .unwrap_or(Group::Applications);
        r.recommended = match r.source {
            Source::Winapp2 => {
                let lower = r.name.to_ascii_lowercase();
                r.warning.is_none() && !PERSONAL.iter().any(|w| lower.contains(w))
            }
            _ => p.default,
        };
        out.push(r);
    }

    let mut out = Vec::new();
    let mut cur: Option<Pending> = None;
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if let Some(p) = cur.take() {
                finish(p, &mut out);
            }
            let name = name.trim();
            cur = Some(Pending {
                rule: Rule {
                    name: name.strip_suffix(" *").unwrap_or(name),
                    group: Group::Applications,
                    source,
                    recommended: false,
                    warning: None,
                    detect: Vec::new(),
                    detect_file: Vec::new(),
                    detect_os: None,
                    special: None,
                    files: Vec::new(),
                    excludes: Vec::new(),
                },
                langsecref: None,
                section: None,
                group: None,
                default: false,
            });
            continue;
        }
        let (Some(p), Some((key, value))) = (cur.as_mut(), line.split_once('=')) else {
            continue;
        };
        let key = key.trim().trim_end_matches(|c: char| c.is_ascii_digit());
        let value = value.trim();
        let r = &mut p.rule;
        match key.to_ascii_lowercase().as_str() {
            "filekey" => r.files.push(value),
            "excludekey" => r.excludes.push(value),
            "detect" => r.detect.push(value),
            "detectfile" => r.detect_file.push(value),
            "detectos" => r.detect_os = Some(value),
            "specialdetect" => r.special = Some(value),
            "warning" => r.warning = Some(value),
            "langsecref" => p.langsecref = Some(value),
            "section" => p.section = Some(value),
            "group" => p.group = Some(value),
            "default" => p.default = value.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    if let Some(p) = cur {
        finish(p, &mut out);
    }
    out
}

/// Where the rules' %variables% point, and the folders no rule may sweep.
pub struct Env {
    /// Lower-case name, then its values.
    vars: Vec<(String, Vec<String>)>,
    /// Lower-case paths without a trailing backslash.
    protected: Vec<String>,
    os: (u32, u32),
    now: u64,
    /// Lower-case folders whose files are never touched.
    keep: Vec<String>,
    /// Files changed more recently than this many seconds ago are skipped.
    min_age: u64,
}

impl Env {
    /// The variables of the current user and system.
    pub fn current() -> Env {
        let get = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
        let mut vars: Vec<(String, Vec<String>)> = Vec::new();
        let mut set = |name: &str, values: Vec<Option<String>>| {
            let mut vs: Vec<String> = Vec::new();
            for v in values.into_iter().flatten() {
                if !vs.iter().any(|x| x.eq_ignore_ascii_case(&v)) {
                    vs.push(v);
                }
            }
            if !vs.is_empty() {
                vars.push((name.to_ascii_lowercase(), vs));
            }
        };
        let profile = get("USERPROFILE");
        for n in [
            "LocalAppData",
            "AppData",
            "UserProfile",
            "ProgramData",
            "WinDir",
            "SystemDrive",
            "SystemRoot",
            "Public",
            "Temp",
            "Tmp",
            "UserName",
            "AllUsersProfile",
        ] {
            set(n, vec![get(n)]);
        }
        // Winapp2 means both Program Files folders by %ProgramFiles%.
        set(
            "ProgramFiles",
            vec![
                get("ProgramW6432").or_else(|| get("ProgramFiles")),
                get("ProgramFiles(x86)"),
            ],
        );
        set(
            "CommonProgramFiles",
            vec![
                get("CommonProgramW6432").or_else(|| get("CommonProgramFiles")),
                get("CommonProgramFiles(x86)"),
            ],
        );
        set(
            "LocalLowAppData",
            vec![profile.as_ref().map(|p| format!(r"{p}\AppData\LocalLow"))],
        );
        set(
            "Documents",
            vec![profile.as_ref().map(|p| format!(r"{p}\Documents"))],
        );

        let mut protected: Vec<String> = Vec::new();
        for n in [
            "windir",
            "userprofile",
            "appdata",
            "localappdata",
            "locallowappdata",
            "programdata",
            "programfiles",
            "commonprogramfiles",
            "public",
            "documents",
        ] {
            if let Some((_, vs)) = vars.iter().find(|(k, _)| k == n) {
                protected.extend(vs.iter().cloned());
            }
        }
        if let Some(w) = get("WINDIR") {
            protected.push(format!(r"{w}\System32"));
            protected.push(format!(r"{w}\SysWOW64"));
        }
        if let Some(p) = &profile {
            for sub in [
                "AppData",
                "Desktop",
                "Downloads",
                "Pictures",
                "Music",
                "Videos",
                "OneDrive",
                "Favorites",
                "Saved Games",
            ] {
                protected.push(format!(r"{p}\{sub}"));
            }
        }
        if let Some(d) = get("SystemDrive") {
            protected.push(format!(r"{d}\Users"));
        }
        Env::with(vars, protected, os_version())
    }

    /// An environment with the given variables and protected folders.
    pub fn with(vars: Vec<(String, Vec<String>)>, protected: Vec<String>, os: (u32, u32)) -> Env {
        let vars = vars
            .into_iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v))
            .collect();
        let mut prot: Vec<String> = Vec::new();
        for p in protected {
            let p = p.trim_end_matches('\\');
            prot.push(p.to_lowercase());
            if let Ok(c) = fs::canonicalize(p) {
                prot.push(display(&c).to_lowercase());
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Env {
            vars,
            protected: prot,
            os,
            now,
            keep: Vec::new(),
            min_age: 0,
        }
    }

    /// Never touches files in these folders (or the files themselves).
    pub fn with_keep(mut self, paths: &[String]) -> Env {
        self.keep = paths
            .iter()
            .map(|p| p.trim().trim_end_matches('\\'))
            .filter(|p| !p.is_empty())
            .flat_map(spellings)
            .collect();
        self
    }

    /// Skips every file changed less than `secs` seconds ago, on top of
    /// rules' own `AGE=`.
    pub fn with_min_age(mut self, secs: u64) -> Env {
        self.min_age = secs;
        self
    }

    fn is_kept(&self, lower_path: &str) -> bool {
        self.keep.iter().any(|k| {
            lower_path == k
                || (lower_path.len() > k.len()
                    && lower_path.starts_with(k.as_str())
                    && lower_path.as_bytes()[k.len()] == b'\\')
        })
    }

    /// Expands %variables%. A variable with two values (like %ProgramFiles%)
    /// gives two paths; an unknown variable gives none.
    pub fn expand(&self, s: &str) -> Vec<String> {
        let mut out = vec![String::new()];
        let mut rest = s;
        while let Some(start) = rest.find('%') {
            let Some(len) = rest[start + 1..].find('%') else {
                break;
            };
            let name = rest[start + 1..start + 1 + len].to_ascii_lowercase();
            let Some((_, values)) = self.vars.iter().find(|(k, _)| *k == name) else {
                return Vec::new();
            };
            let text = &rest[..start];
            out = out
                .iter()
                .flat_map(|o| values.iter().map(move |v| format!("{o}{text}{v}")))
                .collect();
            rest = &rest[start + len + 2..];
        }
        for o in &mut out {
            o.push_str(rest);
            *o = normalize(o);
        }
        out
    }

    fn is_protected(&self, dir: &str) -> bool {
        let d = dir.trim_end_matches('\\').to_lowercase();
        // A drive root.
        d.len() <= 2 || self.protected.contains(&d)
    }
}

/// Windows' version from the registry: (10, 0) on Windows 10 and 11.
fn os_version() -> (u32, u32) {
    let read = |name: &str| -> Option<u32> {
        use windows_sys::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
        };
        let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let value = wide(name);
        let mut data = 0u32;
        let mut size = 4u32;
        // SAFETY: valid null-terminated strings and a 4-byte output buffer.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut data).cast(),
                &mut size,
            )
        };
        (r == 0).then_some(data)
    };
    match (
        read("CurrentMajorVersionNumber"),
        read("CurrentMinorVersionNumber"),
    ) {
        (Some(a), Some(b)) => (a, b),
        _ => (6, 1),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Forward slashes become backslashes and doubled backslashes collapse.
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = if c == '/' { '\\' } else { c };
        if c == '\\' && out.ends_with('\\') {
            continue;
        }
        out.push(c);
    }
    out
}

/// `dir` in lower case, as written and as Windows really spells it. Files
/// are found under their real paths, so a folder to keep that is written
/// with a short name (`%TEMP%` can be `C:\Users\LONGNA~1\…`) or through a
/// junction would otherwise never match them. Only the part that exists and
/// has no wildcards can be looked up; the rest is kept as written.
fn spellings(dir: &str) -> Vec<String> {
    let mut out = vec![dir.to_lowercase()];
    let fixed = match dir.find(['*', '?']) {
        Some(i) => dir[..i].rfind('\\').map_or("", |i| &dir[..i]),
        None => dir,
    };
    // Needs a full path: "C:" alone means the current folder on C.
    for known in Path::new(fixed).ancestors().filter(|p| p.has_root()) {
        if let Ok(real) = fs::canonicalize(known) {
            let real = display(&real).to_lowercase();
            let known = known.to_string_lossy();
            let rest = dir[known.len()..].trim_start_matches('\\').to_lowercase();
            let real = real.trim_end_matches('\\');
            let full = if rest.is_empty() {
                real.to_string()
            } else {
                format!(r"{real}\{rest}")
            };
            if !out.contains(&full) {
                out.push(full);
            }
            break;
        }
    }
    out
}

/// A path without the `\\?\` prefix that `canonicalize` adds.
fn display(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn has_wild(s: &str) -> bool {
    s.contains(['*', '?'])
}

/// Matches `*` and `?` without regard to case. `*.*` matches every name, as
/// it does in Windows. `*` also matches backslashes, for full-path patterns.
pub fn wild(pattern: &str, name: &str) -> bool {
    if pattern == "*" || pattern == "*.*" {
        return true;
    }
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Paths matching a pattern with wildcards in any part, such as
/// `C:\Users\me\AppData\Local\Microsoft\Edge*\User Data\*\Cache`.
/// Reparse points never match.
fn glob(path: &str, dirs_only: bool) -> Vec<PathBuf> {
    let mut parts = path.split('\\').filter(|s| !s.is_empty());
    let Some(drive) = parts.next() else {
        return Vec::new();
    };
    if drive.len() != 2 || !drive.ends_with(':') {
        return Vec::new();
    }
    let parts: Vec<&str> = parts.collect();
    let mut cur = vec![PathBuf::from(format!("{drive}\\"))];
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        if has_wild(part) {
            for dir in &cur {
                let Ok(rd) = fs::read_dir(dir) else { continue };
                for e in rd.flatten() {
                    let Ok(md) = e.metadata() else { continue };
                    if md.file_attributes() & REPARSE_POINT != 0 {
                        continue;
                    }
                    if (!last || dirs_only) && !md.is_dir() {
                        continue;
                    }
                    if wild(part, &e.file_name().to_string_lossy()) {
                        next.push(e.path());
                    }
                }
            }
        } else {
            next = cur.iter().map(|d| d.join(part)).collect();
        }
        cur = next;
        if cur.is_empty() {
            return cur;
        }
    }
    cur.retain(|p| if dirs_only { p.is_dir() } else { p.exists() });
    cur
}

fn registry_key_exists(key: &str) -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ,
        KEY_WOW64_32KEY, KEY_WOW64_64KEY, RegCloseKey, RegOpenKeyExW,
    };
    let (hive, sub) = key.split_once('\\').unwrap_or((key, ""));
    let hive = match hive.to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        _ => return false,
    };
    let sub = wide(sub.trim_end_matches('\\'));
    // A 32-bit program's HKLM\Software key is only in the 32-bit view.
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let mut h: HKEY = std::ptr::null_mut();
        // SAFETY: valid null-terminated string and output handle.
        let r = unsafe { RegOpenKeyExW(hive, sub.as_ptr(), 0, KEY_READ | view, &mut h) };
        if r == 0 {
            // SAFETY: h was opened above.
            unsafe { RegCloseKey(h) };
            return true;
        }
        // 2: not found. Anything else (access denied) means it exists.
        if r != 2 {
            return true;
        }
    }
    false
}

fn parse_version(s: &str) -> Option<(u32, u32)> {
    let mut it = s.trim().split('.');
    let a = it.next()?.trim().parse().ok()?;
    let b = it
        .next()
        .map(|b| b.trim().parse().unwrap_or(0))
        .unwrap_or(0);
    Some((a, b))
}

impl Rule<'_> {
    /// Whether the program is installed, by Winapp2's logic: DetectOS must
    /// match; then any Detect, DetectFile or SpecialDetect that matches makes
    /// the rule active; a rule with none of them is always active.
    pub fn detected(&self, env: &Env) -> bool {
        if let Some(os) = self.detect_os {
            let (min, max) = os.split_once('|').unwrap_or((os, os));
            if let Some(v) = parse_version(min).filter(|_| !min.trim().is_empty())
                && env.os < v
            {
                return false;
            }
            if let Some(v) = parse_version(max).filter(|_| !max.trim().is_empty())
                && env.os > v
            {
                return false;
            }
        }
        if self.detect.is_empty() && self.detect_file.is_empty() && self.special.is_none() {
            return true;
        }
        if let Some(code) = self.special {
            let key = match code.trim() {
                "DET_CHROME" => r"HKCU\Software\Google\Chrome",
                "DET_MOZILLA" => r"HKCU\Software\Mozilla\Firefox",
                "DET_OPERA" => r"HKCU\Software\Opera Software",
                "DET_THUNDERBIRD" => r"HKLM\SOFTWARE\Clients\Mail\Mozilla Thunderbird",
                "DET_WINDOWS" => r"HKCU\Software\Microsoft",
                _ => "",
            };
            if !key.is_empty() && registry_key_exists(key) {
                return true;
            }
        }
        self.detect.iter().any(|k| registry_key_exists(k))
            || self
                .detect_file
                .iter()
                .any(|f| env.expand(f).iter().any(|p| !glob(p, false).is_empty()))
    }

    /// Full-path patterns, lower case, for the files this rule must keep.
    fn exclusions(&self, env: &Env) -> Vec<String> {
        let mut out = Vec::new();
        for ex in &self.excludes {
            let parts: Vec<&str> = ex.split('|').collect();
            if parts.len() < 2 || parts[0].eq_ignore_ascii_case("REG") {
                continue;
            }
            let path_kind = parts[0].eq_ignore_ascii_case("PATH");
            for p in env.expand(parts[1]) {
                for dir in spellings(p.trim_end_matches('\\')) {
                    if parts.len() >= 3 {
                        for f in parts[2].split(';').filter(|f| !f.is_empty()) {
                            out.push(format!(r"{dir}\{f}").to_lowercase());
                        }
                    } else {
                        if path_kind || p.ends_with('\\') {
                            out.push(format!(r"{dir}\*"));
                        }
                        out.push(dir);
                    }
                }
            }
        }
        out
    }

    /// Calls `file` for every file the rule matches, and `dir` for every
    /// folder that `REMOVESELF` should remove once empty, deepest first.
    fn walk(
        &self,
        env: &Env,
        cancel: &AtomicBool,
        file: &mut dyn FnMut(&Path, &str, &fs::Metadata),
        dir: &mut dyn FnMut(&Path),
    ) {
        let excludes = self.exclusions(env);
        for key in &self.files {
            let mut parts = key.split('|');
            let Some(dir_pat) = parts.next() else {
                continue;
            };
            let Some(names) = parts.next().filter(|n| !n.trim().is_empty()) else {
                continue;
            };
            let names: Vec<&str> = names
                .split(';')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .collect();
            let all = names.iter().any(|n| *n == "*" || *n == "*.*");
            let (mut recurse, mut remove_self, mut min_age) = (false, false, 0u64);
            for flag in parts {
                let flag = flag.trim();
                if flag.eq_ignore_ascii_case("RECURSE") {
                    recurse = true;
                } else if flag.eq_ignore_ascii_case("REMOVESELF") {
                    recurse = true;
                    remove_self = true;
                } else if let Some(d) = flag
                    .strip_prefix("AGE=")
                    .or_else(|| flag.strip_prefix("age="))
                {
                    min_age = d.parse::<u64>().unwrap_or(0) * 86_400;
                }
            }
            let min_age = min_age.max(env.min_age);
            let mut seen: HashSet<String> = HashSet::new();
            for expanded in env.expand(dir_pat) {
                for d in glob(&expanded, true) {
                    let Ok(canon) = fs::canonicalize(&d) else {
                        continue;
                    };
                    let shown = display(&canon);
                    // Only local drives, never a whole top-level folder.
                    if shown.starts_with('\\') || ((recurse || all) && env.is_protected(&shown)) {
                        continue;
                    }
                    if !seen.insert(shown.to_lowercase()) || env.is_kept(&shown.to_lowercase()) {
                        continue;
                    }
                    let mut dirs: Vec<PathBuf> = Vec::new();
                    let mut stack = vec![canon];
                    while let Some(cur) = stack.pop() {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let Ok(rd) = fs::read_dir(&cur) else { continue };
                        if remove_self {
                            dirs.push(cur.clone());
                        }
                        for e in rd.flatten() {
                            let Ok(md) = e.metadata() else { continue };
                            if md.file_attributes() & REPARSE_POINT != 0 {
                                continue;
                            }
                            if md.is_dir() {
                                if recurse
                                    && (env.keep.is_empty()
                                        || !env.is_kept(&display(&e.path()).to_lowercase()))
                                {
                                    stack.push(e.path());
                                }
                                continue;
                            }
                            let name = e.file_name();
                            let name = name.to_string_lossy();
                            if !all && !names.iter().any(|n| wild(n, &name)) {
                                continue;
                            }
                            if min_age > 0 {
                                let m = md
                                    .modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs())
                                    .unwrap_or(env.now);
                                if env.now.saturating_sub(m) < min_age {
                                    continue;
                                }
                            }
                            let path = e.path();
                            let shown = display(&path);
                            if !excludes.is_empty() || !env.keep.is_empty() {
                                let lower = shown.to_lowercase();
                                if excludes.iter().any(|x| wild(x, &lower)) || env.is_kept(&lower) {
                                    continue;
                                }
                            }
                            file(&path, &shown, &md);
                        }
                    }
                    for d in dirs.iter().rev() {
                        dir(d);
                    }
                }
            }
        }
    }
}

/// What a rule found.
#[derive(Clone, Debug)]
pub struct Found {
    /// Index into `rules()`.
    pub rule: u32,
    pub files: u64,
    pub bytes: u64,
    /// The folder holding most of the bytes.
    pub place: String,
}

pub struct Scan {
    /// Rules with something to clean, in rule order.
    pub found: Vec<Found>,
    /// Rules whose program is installed.
    pub detected: u32,
}

/// One rule's matched files as (path hash, size), and its main folder.
type RuleFiles = (Vec<(u64, u64)>, String);

/// Measures what every installed program's rules would clean. A file matched
/// by several rules counts once, for the first of them.
pub fn scan(rules: &[Rule], env: &Env, progress: &AtomicU32, cancel: &AtomicBool) -> Scan {
    let detected = AtomicU32::new(0);
    let hasher = RandomState::new();
    // Each rule's files as (path hash, size), plus its main folder: merged in
    // rule order below, so the result doesn't depend on thread timing.
    let per_rule: Vec<Option<RuleFiles>> = rules
        .par_iter()
        .map(|r| {
            let out = if cancel.load(Ordering::Relaxed) || !r.detected(env) {
                None
            } else {
                detected.fetch_add(1, Ordering::Relaxed);
                let mut files = Vec::new();
                let mut places: Vec<(String, u64)> = Vec::new();
                r.walk(
                    env,
                    cancel,
                    &mut |_, shown, md| {
                        let mut h = hasher.build_hasher();
                        h.write(shown.to_lowercase().as_bytes());
                        files.push((h.finish(), md.len()));
                        let folder = shown.rsplit_once('\\').map_or(shown, |(d, _)| d);
                        if let Some(p) = places.iter_mut().find(|(p, _)| p == folder) {
                            p.1 += md.len();
                        } else if places.len() < 64 {
                            places.push((folder.to_string(), md.len()));
                        }
                    },
                    &mut |_| {},
                );
                let place = places
                    .into_iter()
                    .max_by_key(|p| p.1)
                    .map(|p| p.0)
                    .unwrap_or_default();
                (!files.is_empty()).then_some((files, place))
            };
            progress.fetch_add(1, Ordering::Relaxed);
            out
        })
        .collect();

    let mut seen: HashSet<u64> = HashSet::new();
    let mut found = Vec::new();
    for (i, r) in per_rule.into_iter().enumerate() {
        let Some((files, place)) = r else { continue };
        let (mut n, mut bytes) = (0, 0);
        for (h, len) in files {
            if seen.insert(h) {
                n += 1;
                bytes += len;
            }
        }
        if n > 0 {
            found.push(Found {
                rule: i as u32,
                files: n,
                bytes,
                place,
            });
        }
    }
    Scan {
        found,
        detected: detected.into_inner(),
    }
}

#[derive(Default, Debug)]
pub struct Cleaned {
    pub files: u64,
    pub bytes: u64,
    /// Files that couldn't be deleted, usually because a program has them open.
    pub failed: u64,
}

/// Deletes the files the chosen rules match. Files in use are skipped.
pub fn clean(
    rules: &[Rule],
    which: &[u32],
    env: &Env,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Cleaned {
    let files = AtomicU64::new(0);
    let bytes = AtomicU64::new(0);
    let failed = AtomicU64::new(0);
    which.par_iter().for_each(|&i| {
        let Some(r) = rules.get(i as usize) else {
            return;
        };
        if !cancel.load(Ordering::Relaxed) {
            r.walk(
                env,
                cancel,
                &mut |path, _, md| {
                    if delete_file(path) {
                        files.fetch_add(1, Ordering::Relaxed);
                        bytes.fetch_add(md.len(), Ordering::Relaxed);
                    } else if path.exists() {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                },
                // Only empty folders go: a full one can't be deleted.
                &mut |d| {
                    crate::safedel::delete_exact(d);
                },
            );
        }
        progress.fetch_add(1, Ordering::Relaxed);
    });
    Cleaned {
        files: files.into_inner(),
        bytes: bytes.into_inner(),
        failed: failed.into_inner(),
    }
}

/// Every file `rule` matches right now, as (path, length): for "Show files",
/// and for cleaning into the Recycle Bin.
pub fn files_of(rule: &Rule, env: &Env, cancel: &AtomicBool) -> Vec<(std::path::PathBuf, u64)> {
    let mut out = Vec::new();
    if rule.detected(env) {
        rule.walk(
            env,
            cancel,
            &mut |path, _, md| out.push((path.to_path_buf(), md.len())),
            &mut |_| {},
        );
    }
    out
}

/// `%LOCALAPPDATA%\Disky\rules.ini`: the user's own rules in winapp2.ini
/// format, read with the built-in ones (as "Your own rules").
pub fn user_rules_file() -> Option<std::path::PathBuf> {
    crate::settings::data_dir().map(|d| d.join("rules.ini"))
}

/// What a new rules file starts with.
pub const USER_RULES_TEMPLATE: &str = "; Your own Junk Sweeper rules, in winapp2.ini format.
; Disky reads this file at every Junk Sweeper scan. Each [section] is one item.
;
; FileKey1=folder|files|RECURSE    files to clean; RECURSE includes subfolders,
;                                  REMOVESELF also removes the emptied folders
; ExcludeKey1=FILE|folder|files    files to leave alone
; Detect=HKCU\\Software\\Vendor        show the item only if this registry key exists
; DetectFile=%ProgramFiles%\\App    or if this file or folder exists
; Group=Your own rules             the group it's listed under
; Default=True                     ticked after a scan
;
; Folders may use %LocalAppData%, %AppData%, %Temp%, %UserProfile%, %ProgramFiles%,
; %WinDir% and the other usual variables. For example:
;
; [My app's cache]
; Group=Your own rules
; Default=True
; FileKey1=%LocalAppData%\\MyApp\\Cache|*.*|RECURSE
";

/// Deletes one matched file, read-only or not, but only where it was found:
/// never through a folder swapped for a link since (see `safedel`).
fn delete_file(path: &Path) -> bool {
    crate::safedel::delete_exact(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wild("*.log", "Setup.LOG"));
        assert!(wild("*.*", "README"));
        assert!(wild("thumbcache_*.db", "thumbcache_1024.db"));
        assert!(!wild("thumbcache_*.db", "thumbcache_1024.dbx"));
        assert!(wild("~*.doc*", "~$report.docx"));
        assert!(wild("f?le", "file"));
        assert!(!wild("f?le", "fle"));
        assert!(wild(r"c:\a\*\b.txt", r"c:\a\x\y\b.txt"));
    }

    #[test]
    fn built_in_rules_parse() {
        let rules = rules();
        assert!(rules.len() > 3500, "{} rules", rules.len());
        assert!(rules.iter().all(|r| !r.files.is_empty()));
        assert!(
            rules
                .iter()
                .any(|r| r.source == Source::Disky && r.recommended)
        );
        let chrome = rules
            .iter()
            .find(|r| r.name == "Google Chrome Caches")
            .unwrap();
        assert_eq!(chrome.group, Group::Browsers);
        assert!(chrome.recommended);
        let passwords = rules.iter().find(|r| r.name.contains("Passwords")).unwrap();
        assert!(!passwords.recommended);
    }

    #[test]
    fn expands_variables() {
        let env = Env::with(
            vec![
                (
                    "ProgramFiles".into(),
                    vec![r"C:\Program Files".into(), r"C:\Program Files (x86)".into()],
                ),
                (
                    "AppData".into(),
                    vec![r"C:\Users\me\AppData\Roaming\".into()],
                ),
            ],
            vec![],
            (10, 0),
        );
        assert_eq!(
            env.expand(r"%programfiles%\App\Cache"),
            vec![
                r"C:\Program Files\App\Cache",
                r"C:\Program Files (x86)\App\Cache"
            ]
        );
        assert_eq!(
            env.expand(r"%AppData%\x"),
            vec![r"C:\Users\me\AppData\Roaming\x"]
        );
        assert!(env.expand(r"%Unknown%\x").is_empty());
    }

    #[test]
    fn spells_out_links_in_folders_to_keep() {
        let root = crate::test_temp_dir().join(format!("disky-spell-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (real, link) = (root.join("real"), root.join("link"));
        fs::create_dir_all(real.join("sub")).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            let low = |p: &Path, rest: &str| format!("{}{rest}", p.display()).to_lowercase();
            for rest in ["", r"\sub", r"\missing\x", r"\su*\x", r"\*"] {
                assert_eq!(
                    spellings(&format!("{}{rest}", link.display())),
                    [low(&link, rest), low(&real, rest)]
                );
            }
            fs::remove_dir(&link).unwrap();
        }
        assert_eq!(spellings("C:"), ["c:"]);
        assert_eq!(spellings("relative"), ["relative"]);
        fs::remove_dir_all(&root).unwrap();
    }

    // `temp_dir()` as it is, short name or not: excludes must work with both.
    #[test]
    fn scans_and_cleans() {
        let root = std::env::temp_dir().join(format!("disky-junk-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let app = root.join("app");
        fs::create_dir_all(app.join(r"cache\sub")).unwrap();
        fs::create_dir_all(app.join(r"tmp1\deep")).unwrap();
        fs::write(app.join(r"cache\a.bin"), [0u8; 1000]).unwrap();
        fs::write(app.join(r"cache\sub\b.bin"), [0u8; 500]).unwrap();
        fs::write(app.join(r"cache\keep.dat"), [0u8; 7]).unwrap();
        fs::write(app.join("run.log"), [0u8; 30]).unwrap();
        fs::write(app.join("settings.ini"), [0u8; 9]).unwrap();
        fs::write(app.join(r"tmp1\deep\c.tmp"), [0u8; 20]).unwrap();
        let ro = app.join(r"cache\readonly.bin");
        fs::write(&ro, [0u8; 4]).unwrap();
        let mut p = fs::metadata(&ro).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&ro, p).unwrap();

        let text = r"
[Test App *]
LangSecRef=3024
DetectFile=%Test%\app
FileKey1=%Test%\app\cache|*|RECURSE
FileKey2=%Test%\app|*.log
FileKey3=%Test%\app\tmp*|*|REMOVESELF
FileKey4=%Test%\app\cache|*.bin|RECURSE
ExcludeKey1=FILE|%Test%\app\cache\|keep.dat

[Not Installed *]
DetectFile=%Test%\missing
FileKey1=%Test%\app|*

[Too Broad]
FileKey1=%Test%|*.ini|RECURSE
";
        let rules = parse(text, Source::Winapp2);
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].group, Group::Utilities);
        let env = Env::with(
            vec![("Test".into(), vec![root.to_string_lossy().into_owned()])],
            vec![root.to_string_lossy().into_owned()],
            (10, 0),
        );
        let progress = AtomicU32::new(0);
        let cancel = AtomicBool::new(false);
        let s = scan(&rules, &env, &progress, &cancel);
        assert_eq!(s.detected, 2);
        assert_eq!(s.found.len(), 1, "{:?}", s.found);
        let f = &s.found[0];
        assert_eq!(f.rule, 0);
        // a.bin, b.bin, readonly.bin, run.log and c.tmp; FileKey4 repeats files.
        assert_eq!((f.files, f.bytes), (5, 1554));
        assert!(f.place.ends_with(r"app\cache"), "{}", f.place);

        let c = clean(&rules, &[0], &env, &progress, &cancel);
        assert_eq!((c.files, c.bytes, c.failed), (5, 1554, 0));
        assert!(app.join(r"cache\keep.dat").exists());
        assert!(app.join("settings.ini").exists());
        assert!(app.join(r"cache\sub").exists(), "RECURSE keeps folders");
        assert!(!app.join("tmp1").exists(), "REMOVESELF removes the folder");
        assert!(!ro.exists());

        // Protected folders and your own rules.
        fs::write(app.join(r"cache\a.bin"), [0u8; 10]).unwrap();
        fs::write(app.join(r"cache\sub\b.bin"), [0u8; 10]).unwrap();
        let custom = custom_rules_text(&[
            format!(r"{}\app\cache", root.display()),
            "; a comment".to_string(),
        ]);
        let mine = parse(&custom, Source::Custom);
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].group, Group::Custom);
        assert!(mine[0].recommended);
        let kept = Env::with(
            vec![("Test".into(), vec![root.to_string_lossy().into_owned()])],
            vec![],
            (10, 0),
        )
        .with_keep(&[format!(r"{}\app\cache\sub", root.display())]);
        let s = scan(&mine, &kept, &progress, &cancel);
        // keep.dat (7) and a.bin (10); b.bin is in the protected folder.
        assert_eq!((s.found[0].files, s.found[0].bytes), (2, 17));
        let young = Env::with(vec![], vec![], (10, 0)).with_min_age(3600);
        assert!(scan(&mine, &young, &progress, &cancel).found.is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}
