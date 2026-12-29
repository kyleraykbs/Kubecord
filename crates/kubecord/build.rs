//! Gives the Windows program its icon and version. Does nothing elsewhere.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/windows");
    println!("cargo:rerun-if-changed={}", folder.display());
    let part = |name: &str| {
        std::env::var(format!("CARGO_PKG_VERSION_{name}")).unwrap_or_else(|_| "0".to_owned())
    };
    let numbers = format!("{},{},{},0", part("MAJOR"), part("MINOR"), part("PATCH"));
    let object = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"))
        .join("kubecord-resources.o");
    let script = std::fs::read_to_string(folder.join("kubecord.rc"))
        .expect("packaging/windows/kubecord.rc")
        .replace("VERSION_NUMBERS", &numbers)
        .replace(
            "VERSION_TEXT",
            &format!("\"{}\"", env!("CARGO_PKG_VERSION")),
        );
    let filled = object.with_extension("rc");
    std::fs::write(&filled, script).expect("writing the resource script");
    let made = Command::new("x86_64-w64-mingw32-windres")
        .current_dir(&folder)
        .arg("-I")
        .arg(&folder)
        .arg(&filled)
        .arg(&object)
        .status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "windres could not make the program's icon"
    );
    println!("cargo:rustc-link-arg-bins={}", object.display());
    // Windows gives the main thread 1 MB of stack, Linux 8.
    println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");
}
