"""Converts BleachBit's Windows cleaner definitions (CleanerML XML) into
Disky's rule format, which is the winapp2.ini format plus `Group=` and
`Default=` lines.

Only plain file deletions are converted. BleachBit's other actions (SQLite
vacuuming, editing cookies, history or JSON, registry clean-up) change
privacy data rather than free disk space, so they're left out, as are
actions using regular expressions.

Usage:
    python tools/import_bleachbit.py <bleachbit source>/cleaners crates/disky-core/rules/bleachbit.ini

BleachBit is Copyright (c) 2008-2026 Andrew Ziem and licensed under the GNU
GPL version 3 or later, the same as Disky.
"""

import glob
import itertools
import os
import re
import sys
import xml.etree.ElementTree as ET

WINDOWS = (None, "windows")

# BleachBit variable spellings -> winapp2 variables Disky understands.
ENV = {
    "localappdata": "%LocalAppData%",
    "appdata": "%AppData%",
    "userprofile": "%UserProfile%",
    "commonappdata": "%ProgramData%",
    "programdata": "%ProgramData%",
    "allusersprofile": "%ProgramData%",
    "temp": "%Temp%",
    "tmp": "%Temp%",
    "windir": "%WinDir%",
    "systemroot": "%WinDir%",
    "programfiles": "%ProgramFiles%",
    "programfiles(x86)": "%ProgramFiles%",
    "programw6432": "%ProgramFiles%",
    "commonprogramfiles": "%CommonProgramFiles%",
    "localappdatalow": "%LocalLowAppData%",
    # Internet Explorer's per-user folder is the normal local app data folder.
    "ielocalappdata": "%LocalAppData%",
    "systemdrive": "%SystemDrive%",
    "public": "%Public%",
}

# Options that only hold disposable data, selected by default.
SAFE = {
    "cache", "temp", "temporary_files", "tmp", "logs", "log", "debug_logs",
    "thumbnails", "crash_reports", "installers", "gpu_cache", "code_cache",
}

BROWSERS = {
    "brave", "chromium", "firefox", "google_chrome", "helium", "internet_explorer",
    "librewolf", "microsoft_edge", "opera", "palemoon", "safari_windows",
    "seamonkey", "vivaldi", "waterfox", "zen",
}


def windows_values(elem):
    return [v for v in elem if v.tag == "value" and v.get("os") in WINDOWS]


def normalize(path):
    """Rewrites $Var, ${Var} and %Var% into winapp2 variables. Returns None for
    paths that aren't Windows paths or use an unknown variable."""
    if path.startswith("~") or path.startswith("/") or "$XDG" in path:
        return None

    def env(m):
        name = next(g for g in m.groups() if g).lower()
        return ENV.get(name, "\0")

    out = re.sub(
        r"\$\$([A-Za-z0-9_()]+)\$\$|\$\{([A-Za-z0-9_()]+)\}|\$([A-Za-z0-9_]+)|%([A-Za-z0-9_()]+)%", env, path
    )
    if "\0" in out or "\\" not in out:
        return None
    return out.replace("/", "\\")


def expand_vars(path, variables, depth=0):
    """Expands the cleaner's own multi-value $vars (like $profile), including
    vars whose values use other vars (like $base)."""
    # CleanerML writes its own variables as $$name$$; $name and ${name} also occur.
    names = sorted({n for n in re.findall(r"\$\$?\{?([A-Za-z0-9_]+)\}?(?:\$\$)?", path) if n in variables})
    if not names or depth > 4:
        return [path]
    out = []
    for combo in itertools.product(*(variables[n] for n in names)):
        p = path
        for n, v in zip(names, combo):
            p = re.sub(r"\$\$" + n + r"\$\$|\$\{" + n + r"\}|\$" + n + r"(?![A-Za-z0-9_])", lambda _m, v=v: v, p)
        out += expand_vars(p, variables, depth + 1)
    return out


def split(path):
    head, _, tail = path.rstrip("\\").rpartition("\\")
    return head, tail


def file_keys(action, variables):
    search = action.get("search")
    if action.get("regex") or action.get("nregex"):
        return []
    keys = []
    for raw in expand_vars(action.get("path"), variables):
        # %WindowsSystem% is both System32 and SysWOW64.
        for sysdir in ("System32", "SysWOW64") if "%WindowsSystem%" in raw else (None,):
            p = raw.replace("%WindowsSystem%", "%WinDir%\\" + sysdir) if sysdir else raw
            p = normalize(p)
            if not p:
                continue
            if search in ("file", "glob"):
                d, name = split(p)
                keys.append(f"{d}|{name}")
            elif search in ("walk.files", "walk.all"):
                keys.append(f"{p.rstrip(chr(92))}|*|RECURSE")
            elif search == "walk.top":
                keys.append(f"{p.rstrip(chr(92))}|*|REMOVESELF")
    return keys


def convert(path):
    root = ET.parse(path).getroot()
    if root.get("os") not in WINDOWS:
        return []
    cid = os.path.basename(path)[:-4]
    label = root.findtext("label", cid)
    variables = {}
    for var in root.findall("var"):
        # Keep the cleaner's own $vars unresolved inside values for expand_vars.
        vals = [v for v in (normalize(v.text or "") or (v.text or "") for v in windows_values(var)) if "\\" in v]
        if vals:
            variables[var.get("name")] = vals
    if cid.startswith("windows") or cid in ("paint", "wordpad"):
        group = "Windows"
    elif cid in BROWSERS:
        group = "Web browsers"
    else:
        group = "Applications"

    entries = []
    for opt in root.findall("option"):
        keys = []
        for a in opt.iter("action"):
            if a.get("command") == "delete" and a.get("os") in WINDOWS and a.get("path"):
                for k in file_keys(a, variables):
                    if k not in keys:
                        keys.append(k)
        if not keys:
            continue
        lines = [f"[{label}: {opt.findtext('label', opt.get('id'))}]", f"Group={group}"]
        if opt.get("id", "").lower() in SAFE and opt.find("warning") is None:
            lines.append("Default=True")
        warning = opt.findtext("warning")
        if warning:
            lines.append("Warning=" + " ".join(warning.split()))
        lines += [f"FileKey{i}={k}" for i, k in enumerate(keys, 1)]
        entries.append("\n".join(lines))
    return entries


def main():
    src, out = sys.argv[1], sys.argv[2]
    entries = []
    for f in sorted(glob.glob(os.path.join(src, "*.xml"))):
        entries += convert(f)
    header = (
        "; Converted from BleachBit's cleaner definitions (https://github.com/bleachbit/bleachbit)\n"
        "; by tools/import_bleachbit.py. Only file deletions are included.\n"
        "; BleachBit: Copyright (c) 2008-2026 Andrew Ziem, GNU GPL version 3 or later.\n"
        f"; Entries: {len(entries)}\n\n"
    )
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(header + "\n\n".join(entries) + "\n")
    print(f"{len(entries)} entries written to {out}")


if __name__ == "__main__":
    main()
