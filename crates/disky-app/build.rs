fn main() {
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");

    // Disky only runs as administrator: embed a manifest that makes Windows
    // ask for elevation (UAC) every time the program starts.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:level='requireAdministrator'");
    }
}
