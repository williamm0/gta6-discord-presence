// Puts the icon, version information and manifest into the program, with the resource compiler
// that comes with the Windows SDK (which Rust needs on Windows anyway).
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=resources");
    if var("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let resources = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("resources");
    let out = PathBuf::from(var("OUT_DIR"));
    let numbers = format!("{}.0", var("CARGO_PKG_VERSION"));
    for name in ["app.manifest", "app.rc"] {
        let text = fs::read_to_string(resources.join(name))
            .unwrap()
            .replace("@NUMBERS@", &numbers)
            .replace("@COMMAS@", &numbers.replace('.', ","))
            .replace("@VERSION@", &var("CARGO_PKG_VERSION"))
            .replace("@LINK@", &var("CARGO_PKG_REPOSITORY"));
        fs::write(out.join(name), text).unwrap();
    }
    fs::copy(resources.join("icon.ico"), out.join("icon.ico")).unwrap();
    let compiler = resource_compiler().expect("rc.exe not found: install the Windows SDK");
    let done = Command::new(&compiler).args(["/nologo", "app.rc"]).current_dir(&out).status().unwrap();
    assert!(done.success(), "{} failed", compiler.display());
    println!("cargo::rustc-link-arg-bins={}", out.join("app.res").display());
}

fn var(name: &str) -> String {
    env::var(name).unwrap()
}

/// rc.exe of the newest Windows SDK that has one.
fn resource_compiler() -> Option<PathBuf> {
    let programs = env::var("ProgramFiles(x86)").ok()?;
    let mut versions: Vec<PathBuf> = fs::read_dir(Path::new(&programs).join(r"Windows Kits\10\bin"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    versions.sort();
    versions.into_iter().map(|v| v.join(r"x64\rc.exe")).rfind(|rc| rc.is_file())
}
