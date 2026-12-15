//! Builds Superb's own VST3 test plugin (`tests/fixtures/vst3-test-plugin`)
//! with cargo, once per test binary, and lays it out as a `.vst3` bundle
//! for this platform.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::bundle::Layout;

/// The test plugin's processor class id.
pub(crate) const CLASS: &str = "535550425654334741494E3100000001";

/// The test plugin's bundle, built on first use. Its folder holds nothing
/// else, so it can be scanned.
pub(crate) fn bundle() -> PathBuf {
    static BUNDLE: OnceLock<PathBuf> = OnceLock::new();
    BUNDLE.get_or_init(build).clone()
}

fn build() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join("vst3-test-plugin");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["build", "--quiet", "--manifest-path"])
        .arg(root.join("tests/fixtures/vst3-test-plugin/Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(
        status.success(),
        "building tests/fixtures/vst3-test-plugin failed"
    );
    let library = target.join("debug").join(format!(
        "{}superb_vst3_test_plugin{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let bundle = target
        .join("bundles")
        .join(std::process::id().to_string())
        .join("SuperbTestGain.vst3");
    let binary = match Layout::current() {
        Layout::MacOs => bundle.join("Contents/MacOS/SuperbTestGain"),
        Layout::Windows(arch) => bundle.join(format!("Contents/{arch}-win/SuperbTestGain.vst3")),
        Layout::Linux(arch) => bundle.join(format!("Contents/{arch}-linux/SuperbTestGain.so")),
    };
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    std::fs::copy(&library, &binary).unwrap();
    bundle
}
