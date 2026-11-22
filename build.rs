// Embeds the app icon in the exe.
fn main() {
    // Linux gets its icon from the .desktop file.
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    println!("cargo:rerun-if-changed=assets/icon.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".into());
    let obj = out.join("icon.o");
    let ok = std::process::Command::new(&windres)
        .args(["assets/icon.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        println!("cargo:warning=couldn't compile the icon resource with {windres}");
    }
}
