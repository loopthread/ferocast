// Unstable builds embed a version like `0.2.0-unstable.20261209.42` without
// editing Cargo.toml. Stable builds leave the variable unset and fall back to
// the crate version.
fn main() {
    println!("cargo:rerun-if-env-changed=FEROCAST_BUILD_VERSION");
    if let Ok(version) = std::env::var("FEROCAST_BUILD_VERSION") {
        println!("cargo:rustc-env=FEROCAST_BUILD_VERSION={version}");
    }
}
