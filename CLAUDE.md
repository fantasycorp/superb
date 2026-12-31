# Superb

Open-source Rust SDK for making audio plugins and building a DAW: one
crate, `superb`. Dual-licensed Apache-2.0 OR MIT.

Read `CONTRIBUTING.md` for the checks and rules, `docs/ARCHITECTURE.md`
for the engine, `docs/daw/index.md` for the flow tier, and
`docs/TERMINOLOGY.md` for the words to use in code and docs.

## Layout

- Four modules, each using only the ones after it: `src/daw/` (feature
  `daw`), `src/plugin/`, `src/ui/`, `src/audio/`. `tests/layers.rs` holds
  them to it.
- `plugin` makes plugins (`Effect`, `Voice`, `NoteEffect`,
  `export_plugin!`; `plugin::react` is its editor). `daw::plugins`, with an
  s, loads other people's.
- `src/audio/` is the engine both stand on; `src/daw/primitives/`
  (`session`, `mixer`, `plugins`, `undo`, `automation`) is the DAW's part
  of it. Neither imports a flow or the `Session`.
- Flows (`session`, `track`, `clip`, `marker`, `transport`, `send`, `insert`, `plugins`, `midi`,
  `record`, `metronome`, `export`, `devices`) are free functions over the `Session`
  struct in `src/daw/session/mod.rs`; `session::steps` is its engine side.
  Verbs take `&mut Session`; steps take primitives; every verb doc ends
  with "Made of:". `use superb::daw::*;` brings them and the types they take.
- `src/daw/sequence.rs` writes notes from text; it knows no `Session` and no
  flow uses it.
- `packages/react/src/` splits the same way: shared at the root,
  `plugin/` and `daw/` (the package's `/plugin` and `/daw` entries), which
  never import each other.
- `examples/daw/`, `examples/audio/`, `examples/plugins/`, registered in
  `Cargo.toml` (the plugins are crates of their own).
- `docs/audio/<module>.md`, `docs/daw/primitives/<module>.md`, `docs/daw/<flow>.md` (short, by hand),
  `docs/daw/<flow>.ref.md` (generated: `python3 scripts/reference.py`,
  never edited), `docs/quick-start.md` (three first programs),
  `docs/tasks.md` (task index), `docs/plugin/` (making plugins),
  `docs/cli.md` (the `superb` command), `docs/react/`; the docs site
  (Fumadocs) lives in `docs/` too and renders that Markdown: `cd docs && bun dev`.

## Commands

```sh
cargo test --features daw,plugin                      # no hardware needed
cargo test --doc --features daw,plugin,hardware,files # every example in the Markdown
cargo clippy --all-targets --features daw -- -D warnings
cargo clippy --all-targets --features plugin -- -D warnings
cargo clippy --all-targets --features daw,hardware -- -D warnings
cargo fmt --all -- --check
cargo doc --no-deps --features daw,plugin
```

## Rules that must hold

- All code is original work for this repository. Never copy, port or
  paraphrase code from other projects, whatever their licence.
- Dependencies are permissive (Apache-2.0, MIT, ISC, BSD).
  MPL code stays behind the `files` feature and inside one file.
- `prepare` may allocate; `process` never does. New audio-path code gets a
  no-alloc test under `tests/`.
- No unsafe outside `audio::realtime::{alloc, spsc}`,
  `daw::primitives::plugins::{clap, vst3}`, the plugin exporters
  `plugin::{vst3, au, clap, editor, react}` and the renderer's
  `ui::{hermes, window}` (CONTRIBUTING.md "Unsafe code").
- Structural edits go through `session::structural` (rebuilds the mixer);
  state (mute, solo, arm, monitor, input, send on/off, insert bypass, looping) goes through
  `session::set_state`, never enters the undo history and is saved only
  where `session::state_file` says; level edits
  reach the memory and the live handle.
- Names follow CONTRIBUTING.md "Naming" and the one-word table in
  docs/TERMINOLOGY.md: session / memory / mixer / recording / clip,
  DAW words keep their DAW meaning (sync, advance, sample), setters are
  nouns without `set_`, state lives under `.state`, queries read as what
  they return, enums over bool parameters, no duplicate homes, no silent
  obligations, sugar only for controls a musician knows, plumbing
  `pub(crate)`.
- Files go where `session::Layout` says (`memory.json`, `state.json`,
  `audio/`, `plugins/<insert id>.state`, `bounces/`, `stems/<name>/`); sessions live under a
  `session::Root`, `~/superb` by default. No other code builds those paths.
- Every public item is documented; update the doc note and the example
  when an API changes.
