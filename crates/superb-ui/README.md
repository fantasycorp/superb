# superb-ui

Runs a plugin's React editor inside the plugin window. Your editor is
written with [`@fantasycorp/superb`](../../packages/react) and Tailwind
classes; `superb-ui` runs that JavaScript on Hermes, lays it out with
taffy (flexbox) and parley (text), and draws it with vello on the GPU in
the window the DAW gives the plugin. No browser and no web view.

A plugin crate made by `cargo superb plugin new` already depends on it:

```rust
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_ui::plugin::editor(host, superb_ui::editor_js!(), 420, 220)
}
```

Features: `vst3`, `au`, `clap` (the plugin formats the editor opens in),
`window` (a standalone window, used by `cargo superb dev`), `hermes`, and
`wasm` (the same renderer on an HTML canvas in a browser).

Not published to crates.io yet; depend on it from Git.

Dual-licensed Apache-2.0 OR MIT.
