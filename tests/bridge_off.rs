//! The bridge costs nothing when it is off: the default build compiles no
//! `superb::bridge` and links none of its dependencies.

#[cfg(not(feature = "bridge"))]
#[test]
fn the_default_build_has_no_bridge() {
    let out = std::process::Command::new(env!("CARGO"))
        .args([
            "tree",
            "--offline",
            "-e",
            "normal",
            "--prefix",
            "none",
            "-p",
            "superb",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(tree.contains("serde_json"), "the tree was read: {tree}");
    assert!(
        !tree.contains("ts-rs"),
        "ts-rs is in the default build:\n{tree}"
    );
}

#[cfg(feature = "bridge")]
#[test]
fn the_bridge_is_there_when_asked_for() {
    let _ = superb::bridge::FRAME_VERSION;
}
