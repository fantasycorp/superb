//! The four modules stay apart: `audio` stands alone, `ui` uses `audio`,
//! `plugin` uses both, and only `daw` uses everything. So a plugin never
//! pulls in the DAW, and `daw::primitives` never calls a flow.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// Every `file:line` under `src/<module>` whose code or doc links name one
/// of `banned`.
fn uses(module: &str, banned: &[&str]) -> Vec<String> {
    let mut files = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    sources(&root.join("src").join(module), &mut files);
    assert!(!files.is_empty(), "no sources in src/{module}");
    let mut found = Vec::new();
    for file in files {
        for (i, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            let names = |path: &&str| {
                line.match_indices(*path).any(|(at, _)| {
                    let next = line[at + path.len()..].chars().next();
                    !next.is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            };
            if banned.iter().any(names) {
                let file = file.strip_prefix(root).unwrap().display();
                found.push(format!("{file}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    found
}

#[test]
fn audio_stands_alone() {
    let found = uses("audio", &["crate::daw", "crate::plugin", "crate::ui"]);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn ui_uses_only_audio() {
    let found = uses("ui", &["crate::daw", "crate::plugin"]);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn plugin_never_uses_daw() {
    let found = uses("plugin", &["crate::daw", "superb::daw"]);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn daw_primitives_never_use_a_flow() {
    let flows = [
        "clip",
        "devices",
        "export",
        "insert",
        "marker",
        "metronome",
        "midi",
        "plugins",
        "record",
        "send",
        "session",
        "track",
        "transport",
        "state",
        "bridge",
    ]
    .map(|flow| format!("crate::daw::{flow}"));
    let flows: Vec<&str> = flows.iter().map(String::as_str).collect();
    let mut found = uses("daw/primitives", &flows);
    // Docs may point a reader at the flow.
    found.retain(|line| !line.split_once(": ").unwrap().1.starts_with("//"));
    assert!(found.is_empty(), "{found:#?}");
}
