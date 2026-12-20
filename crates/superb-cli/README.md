# superb-cli

The `cargo superb` command: everything between writing a plugin and
loading it in a DAW.

```sh
cargo install --git https://github.com/fantasycorp/superb superb-cli
cargo superb setup                 # once per machine, for React editors
cargo superb plugin new "My Plugin"  # a plugin with a React editor
cd my-plugin
cargo superb dev                   # the editor in a window, reloading on save
cargo superb bundle                # VST3, Audio Unit and CLAP bundles
cargo superb install               # copy them where DAWs look
```

`bundle` builds the editor and the library, lays out one bundle per
format, embeds Hermes, signs (`--sign`, `--notarize` for Developer ID
and notarization), then loads each bundle back and plays a tone through
it. `cargo superb --help` lists every option.

The package is `superb-cli`; the command it installs is `cargo-superb`,
which Cargo runs as `cargo superb`.

Dual-licensed Apache-2.0 OR MIT.
