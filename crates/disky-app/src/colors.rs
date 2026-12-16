//! Colours for the treemap and table, per colour mode.

use slint::Color;

pub const fn hex(v: u32) -> Color {
    Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// A colour family for one top-level folder: pale tints for folder boxes
/// (by depth), a dark text colour for their titles, and strong leaf colours.
pub struct Family {
    pub tints: [u32; 3],
    pub text: u32,
    pub leaves: [u32; 3],
}

pub const FAMILIES: [Family; 10] = [
    Family {
        tints: [0xECE7FF, 0xDDD4FF, 0xCBBEFF],
        text: 0x3B2A8F,
        leaves: [0x6A4BEF, 0x5D41D6, 0x5539C7],
    }, // violet
    Family {
        tints: [0xD6F2EE, 0xC2EBE5, 0xA9E1D9],
        text: 0x0F5E57,
        leaves: [0x0F766E, 0x0D6B64, 0x115E59],
    }, // teal
    Family {
        tints: [0xDCE7FC, 0xC9DAFA, 0xB3CBF7],
        text: 0x1E3A8A,
        leaves: [0x2563EB, 0x1D4ED8, 0x1E40AF],
    }, // blue
    Family {
        tints: [0xFDEFD3, 0xFBE3B5, 0xF8D493],
        text: 0x7C3A06,
        leaves: [0xB45309, 0xA04A08, 0x92400E],
    }, // amber
    Family {
        tints: [0xFDE2E7, 0xFBCCD5, 0xF8B3C1],
        text: 0x881337,
        leaves: [0xBE123C, 0xA80F35, 0x9F1239],
    }, // rose
    Family {
        tints: [0xD9F3E5, 0xC3EBD5, 0xA8E0C2],
        text: 0x065F46,
        leaves: [0x047857, 0x05694C, 0x065F46],
    }, // emerald
    Family {
        tints: [0xF8E1F8, 0xF1CBF2, 0xE8B1EA],
        text: 0x701A75,
        leaves: [0xA21CAF, 0x8E1A99, 0x86198F],
    }, // fuchsia
    Family {
        tints: [0xDDF0FB, 0xC7E6F8, 0xABD9F3],
        text: 0x0C4A6E,
        leaves: [0x0369A1, 0x075985, 0x0C4A6E],
    }, // sky
    Family {
        tints: [0xFEE7D6, 0xFDD6BA, 0xFBC197],
        text: 0x7C2D12,
        leaves: [0xC2410C, 0xAE3A0B, 0x9A3412],
    }, // orange
    Family {
        tints: [0xE0E7FF, 0xC7D2FE, 0xA5B4FC],
        text: 0x312E81,
        leaves: [0x4F46E5, 0x4338CA, 0x3730A3],
    }, // indigo
];

/// Used for loose files at the top level and anything beyond the palette.
pub const SLATE: Family = Family {
    tints: [0xE5E8EE, 0xD7DCE4, 0xC6CDD8],
    text: 0x1E293B,
    leaves: [0x475569, 0x3F4B5C, 0x334155],
};

/// Folder boxes in the modes that colour by something other than folder.
pub const NEUTRAL_TINTS: [u32; 3] = [0xEEF0F4, 0xE3E6EC, 0xD7DBE3];
pub const NEUTRAL_TEXT: u32 = 0x374151;

pub const OTHER_BG: u32 = 0xCBD5E1;
pub const OTHER_FG: u32 = 0x334155;

/// Readable text colour (near-black or white) for a background.
pub fn fg_for(bg: Color) -> Color {
    let lin = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * lin(bg.red()) + 0.7152 * lin(bg.green()) + 0.0722 * lin(bg.blue());
    if l > 0.40 {
        hex(0x1A1F2B)
    } else {
        hex(0xFFFFFF)
    }
}

fn lerp(a: u32, b: u32, t: f32) -> Color {
    let ch = |v: u32, s: u32| ((v >> s) & 0xFF) as f32;
    let mix = |s| (ch(a, s) + (ch(b, s) - ch(a, s)) * t).round() as u8;
    Color::from_rgb_u8(mix(16), mix(8), mix(0))
}

/// Size heat: `t` from 0 (tiny share) to 1 (huge share).
pub fn heat(t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        lerp(0xDDD6FE, 0x8B5CF6, t * 2.0)
    } else {
        lerp(0x8B5CF6, 0xBE185D, (t - 0.5) * 2.0)
    }
}

/// Maps a share of the current view (0..1) onto the heat scale, logarithmically.
pub fn heat_for_share(share: f64) -> Color {
    let t = ((share * 1000.0).max(1.0).log10() / 3.0) as f32;
    heat(t)
}

pub const AGE_BUCKETS: [(&str, i64, u32); 6] = [
    ("This week", 7, 0x2563EB),
    ("This month", 30, 0x0E7490),
    ("Last 6 months", 182, 0x0F766E),
    ("This year", 365, 0xA16207),
    ("1–3 years", 1095, 0xC2410C),
    ("Older", i64::MAX, 0x9F1239),
];

pub fn age_color(age_days: i64) -> Color {
    for (_, max_days, c) in AGE_BUCKETS {
        if age_days <= max_days {
            return hex(c);
        }
    }
    hex(0x9F1239)
}

pub const KINDS: [(&str, u32); 8] = [
    ("Video", 0x7C3AED),
    ("Images", 0xDB2777),
    ("Audio", 0x0E7490),
    ("Documents", 0x2563EB),
    ("Archives", 0xB45309),
    ("Apps & libraries", 0x475569),
    ("Disk images & data", 0x0F766E),
    ("Other", 0x64748B),
];

pub const FOLDER_IN_KIND_MODE: u32 = 0x94A3B8;

pub fn kind_index(name: &str) -> usize {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return 7;
    };
    if ext.len() > 6 {
        return 7;
    }
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv" | "mts" | "m2ts" => 0,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "bmp" | "tif" | "tiff" | "raw"
        | "cr2" | "cr3" | "nef" | "arw" | "dng" | "psd" | "svg" | "avif" => 1,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" => 2,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "odt"
        | "csv" | "epub" => 3,
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "iso" | "cab" | "zst" | "tgz" => 4,
        "exe" | "dll" | "sys" | "msi" | "msix" | "appx" | "so" | "lib" | "pdb" | "node" | "jar"
        | "pyd" => 5,
        "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "img" | "pak" | "bin" | "dat" | "db"
        | "sqlite" | "ldf" | "mdf" | "edb" | "pst" | "ost" | "etl" | "log" | "dmp" => 6,
        _ => 7,
    }
}
