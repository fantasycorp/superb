//! Builds the VST3 plugins Superb's tests host, with cargo, once per test
//! binary, and lays each out as a `.vst3` bundle for this platform: the
//! test effect (`tests/fixtures/vst3-test-plugin`) and the website's
//! subtractive synth (`examples/plugins/subtractive`) and the drive effect
//! (`examples/plugins/drive`), which are `export_vst3!` end to end.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::bundle::Layout;

/// The test plugin's processor class id.
pub(crate) const CLASS: &str = "535550425654334741494E3100000001";

/// The test plugin's bundle, built on first use. Its folder holds nothing
/// else, so it can be scanned.
pub(crate) fn bundle() -> PathBuf {
    static BUNDLE: OnceLock<PathBuf> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            build(
                "tests/fixtures/vst3-test-plugin",
                "vst3-test-plugin",
                "superb_vst3_test_plugin",
                "SuperbTestGain",
            )
        })
        .clone()
}

/// `examples/plugins/subtractive` as `Sub.vst3`, built on first use.
pub(crate) fn sub_bundle() -> PathBuf {
    static BUNDLE: OnceLock<PathBuf> = OnceLock::new();
    BUNDLE
        .get_or_init(|| build("examples/plugins/subtractive", "plugins", "sub", "Sub"))
        .clone()
}

/// `examples/plugins/drive` as `Drive.vst3`, built on first use.
pub(crate) fn drive_bundle() -> PathBuf {
    static BUNDLE: OnceLock<PathBuf> = OnceLock::new();
    BUNDLE
        .get_or_init(|| build("examples/plugins/drive", "plugins", "drive", "Drive"))
        .clone()
}

fn build(crate_dir: &str, target_name: &str, library: &str, name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join(target_name);
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["build", "--quiet", "--manifest-path"])
        .arg(root.join(crate_dir).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building {crate_dir} failed");
    let library = target.join("debug").join(format!(
        "{}{library}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let bundle = target
        .join("bundles")
        .join(std::process::id().to_string())
        .join(format!("{name}.vst3"));
    let binary = match Layout::current() {
        Layout::MacOs => bundle.join(format!("Contents/MacOS/{name}")),
        Layout::Windows(arch) => bundle.join(format!("Contents/{arch}-win/{name}.vst3")),
        Layout::Linux(arch) => bundle.join(format!("Contents/{arch}-linux/{name}.so")),
    };
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    std::fs::copy(&library, &binary).unwrap();
    bundle
}
