//! The Hidden Space page: space Windows itself uses, which never shows up as
//! ordinary files — the hibernation and page files, restore points, the
//! component store, a previous Windows, update caches, crash dumps, reserved
//! storage — with what each is, how big it is, and the safe way to shrink it.
//!
//! Sizes come from the scan when the system drive is the one scanned (the
//! NTFS file table sees System Volume Information too); otherwise single
//! files are measured directly and folders ask for a scan. Actions run the
//! Windows tool made for the job, from System32 by full path, never Disky's
//! own deleting: these places are owned by Windows and need its own cleanup.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use disky_core::{units, volumes};
use slint::ComponentHandle;

use crate::{App, AppWindow, SpaceRow, model, with_app};

pub const PAGE: i32 = 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a row's button does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Do {
    None,
    /// Runs a System32 program, after the confirm dialog.
    Run(&'static str, &'static [&'static str], &'static str),
    /// Opens a System32 program or a Settings page, at once.
    Open(&'static str),
    /// Goes to another page of Disky.
    Page(i32),
}

struct Spot {
    id: &'static str,
    title: &'static str,
    /// `%SystemDrive%` is `{s}`, `%windir%` is `{w}`.
    paths: &'static [&'static str],
    desc: &'static str,
    button: &'static str,
    action: Do,
}

const SPOTS: &[Spot] = &[
    Spot {
        id: "hiberfil",
        title: "Hibernation file",
        paths: &[r"{s}\hiberfil.sys"],
        desc: "Holds the contents of memory while the PC hibernates; Fast Startup uses it too. Turning hibernation off deletes the file and turns off Fast Startup. You can turn it back on any time with \"powercfg /hibernate on\".",
        button: "Turn off hibernation",
        action: Do::Run(
            "powercfg.exe",
            &["/hibernate", "off"],
            "Turn off hibernation? The hibernation file is deleted at once, and Hibernate and Fast Startup stop working until you turn it back on (powercfg /hibernate on).",
        ),
    },
    Spot {
        id: "pagefile",
        title: "Page file and swap file",
        paths: &[r"{s}\pagefile.sys", r"{s}\swapfile.sys"],
        desc: "Windows' virtual memory, used when memory runs short. Windows sizes it itself; making it smaller can make programs crash. Change it under Advanced > Virtual memory.",
        button: "Open Performance Options",
        action: Do::Open("SystemPropertiesPerformance.exe"),
    },
    Spot {
        id: "restore",
        title: "System Restore and shadow copies",
        paths: &[r"{s}\System Volume Information"],
        desc: "Restore points and previous versions of files. Choose how much space they may use, or delete them, under System Protection > Configure.",
        button: "Open System Protection",
        action: Do::Open("SystemPropertiesProtection.exe"),
    },
    Spot {
        id: "winsxs",
        title: "Windows component store",
        paths: &[r"{w}\WinSxS"],
        desc: "Windows components kept for updates and repairs. Many of these files are also in System32 under another name (hard links), so cleaning frees less than shown. Cleanup removes components that updates replaced; it can take several minutes.",
        button: "Clean up",
        action: Do::Run(
            "Dism.exe",
            &[
                "/Online",
                "/Cleanup-Image",
                "/StartComponentCleanup",
                "/Quiet",
            ],
            "Clean up the Windows component store? Windows removes components that updates have replaced. This is safe and can take several minutes; afterwards those updates can't be uninstalled.",
        ),
    },
    Spot {
        id: "oldwin",
        title: "Previous Windows installation",
        paths: &[r"{s}\Windows.old", r"{s}\$Windows.~BT", r"{s}\$Windows.~WS"],
        desc: "Kept for about ten days after a Windows upgrade, so you can go back. Remove it in Settings under System > Storage > Temporary files > Previous Windows installation(s).",
        button: "Open Storage settings",
        action: Do::Open("ms-settings:storagesense"),
    },
    Spot {
        id: "delivery",
        title: "Delivery Optimization cache",
        paths: &[
            r"{w}\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache",
            r"{w}\SoftwareDistribution\DeliveryOptimization",
        ],
        desc: "Update files Windows shares with other PCs. Safe to delete: Windows downloads again whatever it still needs.",
        button: "Delete cache",
        action: Do::Run(
            "WindowsPowerShell\\v1.0\\powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Delete-DeliveryOptimizationCache -Force",
            ],
            "Delete the Delivery Optimization cache? Windows downloads again whatever it still needs.",
        ),
    },
    Spot {
        id: "updates",
        title: "Windows Update downloads",
        paths: &[r"{w}\SoftwareDistribution\Download"],
        desc: "Updates downloaded for installing. Windows deletes them itself some time after installing; the Junk Sweeper's Windows Update item cleans them now.",
        button: "Open Junk Sweeper",
        action: Do::Page(crate::junk_page::PAGE),
    },
    Spot {
        id: "dumps",
        title: "Crash dumps",
        paths: &[r"{w}\MEMORY.DMP", r"{w}\Minidump", r"{w}\LiveKernelReports"],
        desc: "Saved when Windows or a driver crashed; only useful for finding out why. The Junk Sweeper's crash dump items delete them.",
        button: "Open Junk Sweeper",
        action: Do::Page(crate::junk_page::PAGE),
    },
    Spot {
        id: "installer",
        title: "Windows Installer cache",
        paths: &[r"{w}\Installer"],
        desc: "Needed to repair, update and uninstall programs. Never delete files here by hand: programs could no longer be updated or removed.",
        button: "",
        action: Do::None,
    },
    Spot {
        id: "reserved",
        title: "Reserved storage",
        paths: &[],
        desc: "Space Windows keeps free so updates don't fail on a full disk, usually about 7 GB. It can be turned off only while no update is waiting to install.",
        button: "Turn off",
        action: Do::Run(
            "Dism.exe",
            &[
                "/Online",
                "/Set-ReservedStorageState",
                "/State:Disabled",
                "/Quiet",
            ],
            "Turn off reserved storage? Windows stops keeping space free for updates, so an update may fail when the disk is nearly full. Turn it back on with \"DISM /Online /Set-ReservedStorageState /State:Enabled\".",
        ),
    },
];

#[derive(Default)]
pub struct Space {
    /// The row waiting for the confirm dialog.
    pending: Option<&'static str>,
    /// The row whose tool is running.
    busy: Option<&'static str>,
    /// The last result per row.
    notes: Vec<(&'static str, String, bool)>,
    /// Reserved storage: Some(on) once DISM said.
    reserved: Option<bool>,
    asked_reserved: bool,
}

fn system32() -> PathBuf {
    let win = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(win).join("System32")
}

fn expand(p: &str) -> String {
    let s = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let w = std::env::var("SystemRoot").unwrap_or_else(|_| format!(r"{s}\Windows"));
    p.replace("{s}", &s).replace("{w}", &w)
}

/// The spot's size: from the scan, else by asking for single files. None
/// means it couldn't be measured without a scan of the system drive.
fn measure(a: &App, spot: &Spot) -> Option<u64> {
    let sys = std::env::var("SystemDrive")
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('C')
        .to_ascii_uppercase();
    if let Some(t) = a.tree.as_ref().filter(|_| a.tree_letter == sys) {
        return Some(
            spot.paths
                .iter()
                .filter_map(|p| t.find(&expand(p)))
                .map(|n| t.node(n).size)
                .sum(),
        );
    }
    let mut total = 0;
    for p in spot.paths {
        match std::fs::metadata(expand(p)) {
            Ok(m) if m.is_file() => total += m.len(),
            Ok(_) => return None,
            Err(_) => {}
        }
    }
    Some(total)
}

pub fn push(ui: &AppWindow, a: &mut App) {
    if !a.space.asked_reserved {
        a.space.asked_reserved = true;
        ask_reserved(ui);
    }
    let sizes: Vec<Option<u64>> = SPOTS.iter().map(|s| measure(a, s)).collect();
    let largest = sizes.iter().flatten().copied().max().unwrap_or(1).max(1);
    let mut order: Vec<usize> = (0..SPOTS.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i].unwrap_or(0)));
    let mut unmeasured = false;
    let rows: Vec<SpaceRow> = order
        .into_iter()
        .map(|i| {
            let spot = &SPOTS[i];
            let (size, share) = match (spot.id, sizes[i]) {
                ("reserved", _) => (
                    match a.space.reserved {
                        Some(true) => "On",
                        Some(false) => "Off",
                        None => "—",
                    }
                    .to_string(),
                    0.0,
                ),
                (_, Some(0)) => ("None".to_string(), 0.0),
                (_, Some(b)) => (units::size(b), b as f32 / largest as f32),
                (_, None) => {
                    unmeasured = true;
                    ("Scan to measure".to_string(), 0.0)
                }
            };
            let (note, warn) = a
                .space
                .notes
                .iter()
                .find(|n| n.0 == spot.id)
                .map_or((String::new(), false), |n| (n.1.clone(), n.2));
            let usable = match (spot.id, sizes[i]) {
                ("hiberfil", Some(0)) => false,
                ("reserved", _) => a.space.reserved != Some(false),
                _ => true,
            };
            SpaceRow {
                id: spot.id.into(),
                title: spot.title.into(),
                size: size.into(),
                share,
                desc: spot.desc.into(),
                paths: spot
                    .paths
                    .iter()
                    .map(|p| expand(p))
                    .collect::<Vec<_>>()
                    .join("  ·  ")
                    .into(),
                button: if usable { spot.button } else { "" }.into(),
                danger: matches!(spot.action, Do::Run(..)),
                busy: a.space.busy == Some(spot.id),
                note: note.into(),
                note_warn: warn,
            }
        })
        .collect();
    ui.set_space_rows(model(rows));
    ui.set_space_busy(a.space.busy.is_some());
    let measured: u64 = sizes.iter().flatten().sum();
    ui.set_space_sub(
        if unmeasured {
            format!(
                "Scan the system drive ({}) to measure the folders.",
                expand("{s}")
            )
        } else {
            format!(
                "{} used by Windows itself on {}, outside your own files.",
                units::size(measured),
                expand("{s}")
            )
        }
        .into(),
    );
}

/// Asks DISM once whether reserved storage is on (English output only;
/// elsewhere the row just shows "—").
fn ask_reserved(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let out = Command::new(system32().join("Dism.exe"))
            .args(["/Online", "/Get-ReservedStorageState", "/English"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase())
            .unwrap_or_default();
        let state = if text.contains("reserved storage is enabled") {
            Some(true)
        } else if text.contains("reserved storage is disabled") {
            Some(false)
        } else {
            None
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.space.reserved = state;
                if a.page == PAGE {
                    push(&ui, a);
                }
            });
        });
    });
}

fn note(a: &mut App, id: &'static str, text: String, warn: bool) {
    a.space.notes.retain(|n| n.0 != id);
    a.space.notes.push((id, text, warn));
}

/// A row's button.
fn action(ui: &AppWindow, id: &str) {
    let Some(spot) = SPOTS.iter().find(|s| s.id == id) else {
        return;
    };
    match spot.action {
        Do::None => {}
        Do::Open(what) => {
            let target = if what.contains(':') {
                PathBuf::from(what)
            } else {
                system32().join(what)
            };
            crate::shell::open(&target.to_string_lossy());
        }
        Do::Page(p) => ui.set_page(p),
        Do::Run(_, _, question) => with_app(|a| {
            if a.space.busy.is_some() {
                return;
            }
            a.space.pending = Some(spot.id);
            ui.set_confirm_title(spot.title.into());
            ui.set_confirm_text(question.into());
            ui.set_confirm_button(spot.button.into());
            ui.set_confirm_open(true);
        }),
    }
}

/// The confirm dialog's button was pressed.
pub fn confirmed(ui: &AppWindow) {
    let Some(spot) = with_app(|a| {
        let id = a.space.pending.take()?;
        if a.space.busy.is_some() {
            return None;
        }
        a.space.busy = Some(id);
        note(a, id, "Working… this can take a while.".into(), false);
        push(ui, a);
        SPOTS.iter().find(|s| s.id == id)
    }) else {
        return;
    };
    let Do::Run(program, args, _) = spot.action else {
        return;
    };
    let weak = ui.as_weak();
    let id = spot.id;
    std::thread::spawn(move || {
        let out = Command::new(system32().join(program))
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let (text, warn) = match out {
            Ok(o) if o.status.success() => (
                "Done. Live updates show the space freed; otherwise rescan.".to_string(),
                false,
            ),
            Ok(o) => {
                let msg = String::from_utf8_lossy(&o.stdout).trim().to_string()
                    + String::from_utf8_lossy(&o.stderr).trim();
                let last = msg.lines().rev().find(|l| !l.trim().is_empty());
                (
                    format!(
                        "Windows refused (code {}){}",
                        o.status.code().unwrap_or(-1),
                        last.map_or_else(String::new, |l| format!(": {}", l.trim()))
                    ),
                    true,
                )
            }
            Err(e) => (format!("Couldn't start {program}: {e}"), true),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.space.busy = None;
                note(a, id, text, warn);
                if id == "reserved" {
                    a.space.asked_reserved = false;
                }
                // Free space changed.
                let letter = a.volumes.get(a.vol).map(|v| v.letter);
                a.volumes = volumes::list();
                a.vol = a
                    .volumes
                    .iter()
                    .position(|v| Some(v.letter) == letter)
                    .unwrap_or(0);
                crate::refresh_volumes(&ui, a);
                if a.page == PAGE {
                    push(&ui, a);
                }
            });
        });
    });
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_space_action(move |id| action(&w.unwrap(), &id));
    let w = ui.as_weak();
    ui.on_space_refresh(move || {
        let ui = w.unwrap();
        with_app(|a| {
            a.space.asked_reserved = false;
            push(&ui, a);
        });
    });
}
