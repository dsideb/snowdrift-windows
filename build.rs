//! Embeds snowdrift.manifest (themed controls, per-monitor DPI, Windows 10+)
//! into the exe with the MSVC linker. Nothing to do for other targets.

fn main() {
    println!("cargo:rerun-if-changed=snowdrift.manifest");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("windows-msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let manifest = std::path::Path::new(&dir).join("snowdrift.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
