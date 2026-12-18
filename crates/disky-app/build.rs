use std::path::PathBuf;

fn main() {
    // Embed images (the window icon) in the program, so the .exe runs on its own.
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI failed to compile");

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Disky only runs as administrator: embed a manifest that makes Windows
        // ask for elevation (UAC) every time the program starts.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator'");
        // Disky runs as administrator, often from the Downloads folder: the
        // DLLs it imports must come from System32 only, never from a DLL
        // planted beside the exe (0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32).
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");

        // The icon and the version details File Explorer shows.
        println!("cargo:rerun-if-changed=assets/disky.ico");
        let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let ico = dir.join("assets").join("disky.ico");
        let version = std::env::var("CARGO_PKG_VERSION").unwrap();
        let mut parts: Vec<u32> = version
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        parts.resize(3, 0);
        let numbers = format!("{},{},{},0", parts[0], parts[1], parts[2]);
        let rc = format!(
            r#"1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Disky contributors"
            VALUE "FileDescription", "Disky - disk space analyzer and cleaner"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "Disky"
            VALUE "LegalCopyright", "Free software under the GNU GPL v3 or later"
            VALUE "OriginalFilename", "Disky.exe"
            VALUE "ProductName", "Disky"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
            ico = ico.display().to_string().replace('\\', "/"),
        );
        let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("disky.rc");
        std::fs::write(&out, rc).expect("couldn't write disky.rc");
        embed_resource::compile(&out, embed_resource::NONE)
            .manifest_optional()
            .expect("couldn't compile the icon and version resource");
    }
}
