# superb-cli

The `superb` command: everything between writing a plugin and
loading it in a DAW.

```sh
cargo install superb-cli
superb setup                   # once per machine, for React editors
superb plugin new "My Plugin"  # a plugin with a React editor
cd my-plugin
superb dev                     # the editor in a window, reloading on save
superb dev --ableton           # ... or inside Ableton Live (macOS)
superb bundle                  # VST3, Audio Unit and CLAP bundles
superb install                 # copy them where DAWs look
```

`bundle` builds the editor and the library, lays out one bundle per
format, embeds Hermes, signs (`--sign`, `--notarize` for Developer ID
and notarization), then loads each bundle back and plays a tone through
it. `superb --help` lists every option.

The package is `superb-cli`. It installs two commands that do the same
thing: `superb`, and `cargo-superb`, which Cargo runs as `cargo superb`.
Both land in `~/.cargo/bin`, which the Rust installer puts on your PATH.

Dual-licensed Apache-2.0 OR MIT.
