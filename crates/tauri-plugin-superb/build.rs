// Generates the plugin's permissions (allow-/deny- for each command) and
// its default set from permissions/default.toml.

const COMMANDS: &[&str] = &["snapshot", "command", "pull"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS).build();
}
