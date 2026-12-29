# superb-cli

The `superb` command: everything between writing a plugin and
loading it in a DAW, or a DAW of your own and giving it to people.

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

```sh
superb app new "My DAW"        # an app: a DAW with a React screen
cd my-daw
superb dev                     # opens it, reloading the screen on save
superb bundle                  # packs My DAW.app (macOS)
```

Every command and option:
[Command line](https://github.com/fantasycorp/superb/blob/main/docs/cli.md), or `superb --help`. How to write a
plugin: [Plugins](https://github.com/fantasycorp/superb/blob/main/docs/plugins/index.md).

The package is `superb-cli`. It installs two commands that do the same
thing: `superb`, and `cargo-superb`, which Cargo runs as `cargo superb`.
Both land in `~/.cargo/bin`, which the Rust installer puts on your PATH.

Dual-licensed Apache-2.0 OR MIT.
