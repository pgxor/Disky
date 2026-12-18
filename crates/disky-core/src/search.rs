//! The Disk Map's search box: words, wildcards and filters.
//!
//! Every part must match (they're combined with AND):
//!
//! | Part              | Matches                                        |
//! |-------------------|------------------------------------------------|
//! | `report`          | names containing "report" (any case)            |
//! | `"two words"`     | names containing the phrase                     |
//! | `*.iso`, `IMG_??` | the whole name, `*` any text, `?` one character |
//! | `>1GB`, `<=10 MB` | size on disk (KB, MB, GB, TB; also KiB…)        |
//! | `ext:iso,img`     | these extensions                                |
//! | `older:1y`        | not changed for 1 year (d, w, m, y)             |
//! | `newer:7d`        | changed in the last 7 days                      |
//! | `type:folder`     | folders (or `type:file`)                        |
//! | `kind:video`      | a Kind page group (video, image, music…)        |
//!
//! Searching runs over every name in parallel.

use rayon::prelude::*;

use crate::{NONE, Tree, insights};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// Lower-case pieces every name must contain.
    words: Vec<String>,
    /// Lower-case whole-name patterns.
    globs: Vec<String>,
    min: Option<u64>,
    max: Option<u64>,
    exts: Vec<String>,
    /// Changed before / after this Unix time.
    before: Option<i64>,
    after: Option<i64>,
    dirs: Option<bool>,
    kind: Option<usize>,
    /// Parts that couldn't be understood (shown to the user).
    pub unknown: Vec<String>,
}

fn size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase().replace(' ', "");
    let digits = t
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(digits);
    let n: f64 = num.parse().ok()?;
    let mult: f64 = match unit {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// "7d", "2w", "3m", "1y" in seconds.
fn age(text: &str) -> Option<i64> {
    let t = text.trim().to_ascii_lowercase();
    let unit = t.chars().last()?;
    let n: i64 = t[..t.len() - 1].parse().ok()?;
    let day = 86_400;
    Some(
        n * match unit {
            'd' => day,
            'w' => 7 * day,
            'm' => 30 * day,
            'y' => 365 * day,
            _ => return None,
        },
    )
}

/// `*` and `?` over bytes of lower-case ASCII (other characters match only
/// themselves); the whole name must match.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let (mut star, mut mark) = (usize::MAX, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == name[n].to_ascii_lowercase()) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = p;
            mark = n;
            p += 1;
        } else if star != usize::MAX {
            p = star + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

impl Query {
    pub fn parse(text: &str, now: i64) -> Query {
        let mut q = Query::default();
        // Split on spaces, keeping "quoted phrases" and `>10 MB` together.
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        for c in text.chars() {
            match c {
                '"' => {
                    if quoted && !cur.is_empty() {
                        parts.push(format!("\"{cur}"));
                        cur.clear();
                    }
                    quoted = !quoted;
                }
                ' ' if !quoted => {
                    if !cur.is_empty() {
                        parts.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            }
        }
        if !cur.is_empty() {
            parts.push(if quoted { format!("\"{cur}") } else { cur });
        }
        // "> 10" "MB" → ">10MB"
        let mut merged: Vec<String> = Vec::new();
        for p in parts {
            let joins = merged.last().is_some_and(|l| {
                (l.starts_with(['<', '>']) && l.trim_start_matches(['<', '>', '=']).is_empty())
                    || (l.starts_with(['<', '>'])
                        && size(&p).is_none()
                        && size(&format!("1{p}")).is_some()
                        && l.chars().last().is_some_and(|c| c.is_ascii_digit()))
            });
            if joins {
                merged.last_mut().unwrap().push_str(&p);
            } else {
                merged.push(p);
            }
        }
        for p in merged {
            let lower = p.to_lowercase();
            if let Some(phrase) = p.strip_prefix('"') {
                q.words.push(phrase.to_lowercase());
            } else if let Some(rest) = lower.strip_prefix(">=") {
                size(rest).map_or_else(|| q.unknown.push(p.clone()), |s| q.min = Some(s));
            } else if let Some(rest) = lower.strip_prefix('>') {
                size(rest).map_or_else(
                    || q.unknown.push(p.clone()),
                    |s| q.min = Some(s.saturating_add(1)),
                );
            } else if let Some(rest) = lower.strip_prefix("<=") {
                size(rest).map_or_else(|| q.unknown.push(p.clone()), |s| q.max = Some(s));
            } else if let Some(rest) = lower.strip_prefix('<') {
                size(rest).map_or_else(
                    || q.unknown.push(p.clone()),
                    |s| q.max = Some(s.saturating_sub(1)),
                );
            } else if let Some(rest) = lower.strip_prefix("ext:") {
                q.exts.extend(
                    rest.split(',')
                        .map(|e| e.trim().trim_start_matches('.').to_string())
                        .filter(|e| !e.is_empty()),
                );
            } else if let Some(rest) = lower.strip_prefix("older:") {
                age(rest).map_or_else(|| q.unknown.push(p.clone()), |a| q.before = Some(now - a));
            } else if let Some(rest) = lower.strip_prefix("newer:") {
                age(rest).map_or_else(|| q.unknown.push(p.clone()), |a| q.after = Some(now - a));
            } else if let Some(rest) = lower.strip_prefix("type:") {
                match rest {
                    "folder" | "folders" | "dir" | "d" => q.dirs = Some(true),
                    "file" | "files" | "f" => q.dirs = Some(false),
                    _ => q.unknown.push(p.clone()),
                }
            } else if let Some(rest) = lower.strip_prefix("kind:") {
                let names = insights::Group::Kind.names();
                match names
                    .iter()
                    .position(|n| n.to_lowercase().starts_with(rest))
                {
                    Some(k) if !rest.is_empty() => q.kind = Some(k),
                    _ => q.unknown.push(p.clone()),
                }
            } else if lower.contains(['*', '?']) {
                q.globs.push(lower);
            } else {
                q.words.push(lower);
            }
        }
        q
    }

    /// Whether the query has anything to search for.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
            && self.globs.is_empty()
            && self.min.is_none()
            && self.max.is_none()
            && self.exts.is_empty()
            && self.before.is_none()
            && self.after.is_none()
            && self.dirs.is_none()
            && self.kind.is_none()
    }

    pub fn matches(&self, t: &Tree, i: u32) -> bool {
        let n = t.node(i);
        if self.dirs.is_some_and(|d| d != n.is_dir())
            || self.min.is_some_and(|m| n.size < m)
            || self.max.is_some_and(|m| n.size > m)
            || self
                .before
                .is_some_and(|b| n.mtime == 0 || i64::from(n.mtime) >= b)
            || self.after.is_some_and(|a| i64::from(n.mtime) < a)
        {
            return false;
        }
        let name = t.name(i);
        if !self.exts.is_empty() || self.kind.is_some() {
            if n.is_dir() {
                return false;
            }
            if !self.exts.is_empty() {
                let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
                if !self.exts.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
                    return false;
                }
            }
            if self.kind.is_some_and(|k| insights::kind_of(name) != k) {
                return false;
            }
        }
        if !self
            .globs
            .iter()
            .all(|g| glob(g.as_bytes(), name.as_bytes()))
        {
            return false;
        }
        self.words.iter().all(|w| {
            if w.is_ascii() {
                name.len() >= w.len()
                    && name
                        .as_bytes()
                        .windows(w.len())
                        .any(|x| x.eq_ignore_ascii_case(w.as_bytes()))
            } else {
                name.to_lowercase().contains(w.as_str())
            }
        })
    }

    /// Everything in the tree that matches (alive only), largest first, at
    /// most `limit`.
    pub fn run(&self, t: &Tree, limit: usize) -> Vec<u32> {
        let mut hits: Vec<u32> = (1..t.len() as u32)
            .into_par_iter()
            .filter(|&i| t.node(i).parent != NONE && self.matches(t, i) && t.is_alive(i))
            .collect();
        hits.par_sort_unstable_by_key(|&x| std::cmp::Reverse(t.node(x).size));
        hits.truncate(limit);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ROOT;

    #[test]
    fn parses_and_matches() {
        let mut t = Tree::new("C:");
        let users = t.add(ROOT, "Users", true, 0, 0, 0);
        let iso = t.add(users, "Ubuntu 24.04.iso", false, 5 << 30, 5 << 30, 1_000);
        let mp4 = t.add(
            users,
            "Holiday.MP4",
            false,
            200 << 20,
            200 << 20,
            1_700_000_000,
        );
        let txt = t.add(users, "notes report.txt", false, 4096, 10, 1_700_000_000);
        t.finish();
        let now = 1_700_100_000;
        let q = |s: &str| {
            let mut v = Query::parse(s, now).run(&t, 100);
            v.sort_unstable();
            v
        };
        assert_eq!(q("*.iso"), vec![iso]);
        // Folders match size filters too.
        assert_eq!(q(">1GB"), vec![users, iso]);
        assert_eq!(q("> 100 MB type:file"), vec![iso, mp4]);
        assert_eq!(q("<1MB"), vec![txt]);
        assert_eq!(q("ext:mp4,txt"), vec![mp4, txt]);
        assert_eq!(q("kind:video"), vec![mp4]);
        assert_eq!(q("older:1y"), vec![iso]);
        assert_eq!(q("newer:7d >1MB"), vec![users, mp4]);
        assert_eq!(q("newer:7d >1MB type:file"), vec![mp4]);
        assert_eq!(q("\"notes report\""), vec![txt]);
        assert_eq!(q("notes txt"), vec![txt]);
        assert_eq!(q("type:folder us"), vec![users]);
        assert_eq!(q("h?liday*"), vec![mp4]);
        assert!(Query::parse("size:big >huge", now).unknown.len() == 1);
    }

    #[test]
    fn wildcards() {
        assert!(glob(b"*.iso", b"A.ISO"));
        assert!(glob(b"a*b*c", b"aXXbYYc"));
        assert!(!glob(b"a*b*c", b"aXXbYY"));
        assert!(glob(b"???", b"abc"));
        assert!(!glob(b"???", b"ab"));
        assert!(glob(b"*", b""));
    }
}
