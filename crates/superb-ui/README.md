# superb-ui

Runs a plugin's React editor inside the plugin window. Your editor is
written with [`@fantasycorp/superb`](https://www.npmjs.com/package/@fantasycorp/superb) and Tailwind
classes; `superb-ui` runs that JavaScript on Hermes, lays it out with
taffy (flexbox) and parley (text), and draws it with vello on the GPU in
the window the DAW gives the plugin. No browser and no web view.

A plugin crate made by `superb plugin new` already depends on it:

```rust
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_ui::plugin::editor(host, superb_ui::editor_js!(), 420, 220)
}
```

Features: `vst3`, `au`, `clap` (the plugin formats the editor opens in),
`window` (a standalone window, used by `superb dev`), `hermes`, and
`wasm` (the same renderer on an HTML canvas in a browser).

The `hermes` feature (and `vst3`, `au` and `clap`, which turn it on)
links a Hermes build: run `superb setup` once (`cargo install
superb-cli`), which builds it into `~/.superb/hermes`, or point
`HERMES_SRC` and `HERMES_BUILD` at your own. On Linux the renderer needs
fontconfig (`libfontconfig1-dev` on Debian and Ubuntu).

Releases with [`superb`](https://crates.io/crates/superb) and
`superb-cli`: use the same version of all three.

Dual-licensed Apache-2.0 OR MIT.
