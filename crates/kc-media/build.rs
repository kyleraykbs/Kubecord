//! Links rlottie (Lottie stickers) from the system, found with pkg-config.

fn main() {
    // The library built anew (a patch to it) is another path in here, which
    // nothing else tells Cargo: it kept the old one linked in.
    println!("cargo:rerun-if-env-changed=KUBECORD_WINDOWS_PC");
    if let Err(error) = pkg_config::Config::new().probe("rlottie") {
        panic!("rlottie not found (install rlottie / librlottie-dev): {error}");
    }
}
