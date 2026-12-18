//! The Disk Map table's optional Owner column. Owners are looked up on a
//! worker thread, only for the rows shown, and kept for the current scan.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::ComponentHandle;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows_sys::Win32::Security::{
    GetLengthSid, LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SID_NAME_USE,
};

use crate::{App, AppWindow, with_app};

/// Owners found for nodes of scan number `.0`; an empty name while looking.
#[derive(Default)]
struct Known {
    scan: u64,
    names: HashMap<u32, String>,
    busy: bool,
}

thread_local! {
    static KNOWN: RefCell<Known> = RefCell::default();
}

/// The owner to show for node `id`, if found yet.
pub fn of(a: &App, id: u32) -> String {
    if !a.cfg.show_owner {
        return String::new();
    }
    KNOWN.with_borrow(|k| {
        if k.scan == a.scan_gen {
            k.names.get(&id).cloned().unwrap_or_default()
        } else {
            String::new()
        }
    })
}

/// Looks up owners of `ids` not known yet, then redraws the table.
pub fn want(ui: &AppWindow, a: &App, ids: &[u32]) {
    if !a.cfg.show_owner {
        return;
    }
    let Some(t) = &a.tree else { return };
    let todo: Vec<(u32, String)> = KNOWN.with_borrow_mut(|k| {
        if k.scan != a.scan_gen {
            *k = Known {
                scan: a.scan_gen,
                ..Known::default()
            };
        }
        if k.busy {
            return Vec::new();
        }
        let todo: Vec<(u32, String)> = ids
            .iter()
            .filter(|id| !k.names.contains_key(id) && t.is_alive(**id))
            .map(|&id| (id, crate::with_volume_root(t.path(id))))
            .collect();
        k.busy = !todo.is_empty();
        todo
    });
    if todo.is_empty() {
        return;
    }
    let scan = a.scan_gen;
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut sids: HashMap<Vec<u8>, String> = HashMap::new();
        let found: Vec<(u32, String)> = todo
            .into_iter()
            .map(|(id, path)| (id, lookup(&path, &mut sids)))
            .collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            KNOWN.with_borrow_mut(|k| {
                k.busy = false;
                if k.scan == scan {
                    k.names.extend(found);
                }
            });
            with_app(|a| {
                if a.scan_gen == scan {
                    crate::refresh_rows(&ui, a);
                }
            });
        });
    });
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// "DOMAIN\user" (or just "user" for this PC's own accounts and built-in
/// ones), "?" when it can't be read.
fn lookup(path: &str, names: &mut HashMap<Vec<u8>, String>) -> String {
    let p = wide(path);
    let mut sid: PSID = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: out-pointers are valid; `sd` is freed below, `sid` points into it.
    let r = unsafe {
        GetNamedSecurityInfoW(
            p.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut sid,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if r != 0 || sid.is_null() {
        if !sd.is_null() {
            unsafe { LocalFree(sd) };
        }
        return "?".into();
    }
    // SAFETY: `sid` is a valid SID inside `sd`.
    let key = unsafe { std::slice::from_raw_parts(sid as *const u8, GetLengthSid(sid) as usize) }
        .to_vec();
    let name = names.entry(key).or_insert_with(|| account(sid)).clone();
    // SAFETY: allocated by GetNamedSecurityInfoW.
    unsafe { LocalFree(sd) };
    name
}

fn account(sid: PSID) -> String {
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut nl, mut dl) = (name.len() as u32, domain.len() as u32);
    let mut kind: SID_NAME_USE = 0;
    // SAFETY: buffers and their lengths match.
    let ok = unsafe {
        LookupAccountSidW(
            std::ptr::null(),
            sid,
            name.as_mut_ptr(),
            &mut nl,
            domain.as_mut_ptr(),
            &mut dl,
            &mut kind,
        )
    };
    if ok == 0 {
        return "Unknown account".into();
    }
    let name = String::from_utf16_lossy(&name[..nl as usize]);
    let domain = String::from_utf16_lossy(&domain[..dl as usize]);
    let local = std::env::var("COMPUTERNAME").unwrap_or_default();
    if domain.is_empty()
        || domain.eq_ignore_ascii_case(&local)
        || domain.eq_ignore_ascii_case("NT AUTHORITY")
        || domain.eq_ignore_ascii_case("BUILTIN")
        || domain.eq_ignore_ascii_case("NT SERVICE")
    {
        name
    } else {
        format!("{domain}\\{name}")
    }
}
