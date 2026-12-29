# Command line

The `superb` command makes plugins and apps: it scaffolds one, runs it while you work, and builds, signs and checks it.

## Install

```sh
cargo install superb-cli
superb setup
```

You need Rust, and [Bun](https://bun.sh) for React editors and screens.
Run the same two commands to update. `cargo superb` is the same program as
`superb`. `superb --help` prints this page in short, and
`superb --version` says which one you have.

## Commands

| command | does |
|---|---|
| [`superb setup`](#superb-setup) | gets the JavaScript engine React editors run on; once per machine |
| [`superb plugin new`](#superb-plugin-new) | makes a plugin crate with a React editor |
| [`superb app new`](#superb-app-new) | makes an app: a DAW with a React screen |
| [`superb dev`](#superb-dev) | opens the editor or the app, and reloads it as you save |
| [`superb bundle`](#superb-bundle) | builds the VST3, Audio Unit and CLAP bundles, or packs an app |
| [`superb install`](#superb-install) | bundles, then copies them where DAWs look |
| [`superb validate`](#superb-validate) | checks finished bundles |

`dev`, `bundle` and `install` work on the crate in the current folder, or
on the one you name: `superb bundle plugins/tape-drive`.

## `superb setup`

```sh
superb setup [--from-source] [--force]
```

Puts Hermes, the JavaScript engine that runs React editors, in
`~/.superb/hermes`. You need it for a React editor or the crate's `ui`
feature, and for nothing else.

- **macOS:** downloads it ready-made (7 MB, Apple silicon and Intel) and
  checks the file's SHA-256. If the download is not available, it builds
  Hermes instead.
- **Linux:** builds it, which takes a few minutes and needs Git, CMake and
  Ninja.

| option | does |
|---|---|
| `--from-source` | builds it on macOS too |
| `--force` | gets it again, even if it is already there |

Running it again when Hermes is up to date does nothing.

## `superb plugin new`

```sh
superb plugin new NAME [--instrument | --note-effect] [--vendor NAME] [--superb-path PATH]
```

```sh
superb plugin new "Tape Drive" --vendor "Acme Audio"        # an effect, in tape-drive/
superb plugin new "Glass Keys" --instrument                 # a synth, in glass-keys/
```

| option | does |
|---|---|
| `--instrument` | makes a synth that plays MIDI notes, not an effect |
| `--note-effect` | makes an arpeggiator that takes notes and sends notes |
| `--vendor NAME` | the maker's name DAWs show, and the start of the plugin's id; "Your Company" if you leave it out |
| `--superb-path PATH` | uses a local checkout of Superb, for working on Superb itself |

[Plugins](plugins/index.md#what-it-makes) explains the files it makes.

## `superb app new`

```sh
superb app new NAME [--superb-path PATH]
```

```sh
superb app new "My DAW"                                     # an app, in my-daw/
```

| file | holds |
|---|---|
| `src/main.rs` | the session, the sound card and the window |
| `ui/app.tsx` | the screen |
| `Cargo.toml` | the name `superb bundle` packs it under, and where its id and icon go |

The app keeps its session in `~/superb/NAME`: made on the first run, saved
when the window closes, opened again the next time. `--superb-path` uses a
local checkout of Superb, for working on Superb itself.

## `superb dev`

```sh
superb dev [DIR] [--ableton]
```

Opens the plugin's editor in a window, with a tone playing through an
effect or an arpeggio through an instrument.

| you save | what happens |
|---|---|
| a file in `ui/` | the editor reloads in place |
| a Rust file or `Cargo.toml` | the plugin is built again and the window reopens |
| something that does not build | the error is printed, and the window stays as it was (on Windows it closes until the next good build) |

Close the window to end the command.

In an app's crate it opens the app. Saving in `ui/` reloads the screen.
After a Rust change the window stays open, because it may hold work: close
it, and the app opens again with the change.

`--ableton` (macOS) tries the plugin inside Ableton Live instead. It
installs a debug build and opens Live; saving in `ui/` reloads the editor
there too. After a Rust change, quit Live and run the command again,
because Live keeps the first build it loaded until it quits.

## `superb bundle`

```sh
superb bundle [DIR] [OPTIONS]
```

Builds a release and lays out one bundle per format in `target/bundles`.
Then it loads each VST3 and CLAP bundle back and plays audio through it, so
a plugin that does not load or makes no sound fails here, not in a DAW.

```sh
superb bundle                              # every format, for this machine
superb bundle --format vst3,clap           # only these
superb bundle --universal \
  --sign "Developer ID Application: Acme Audio (TEAMID)" \
  --notarize acme                          # ready to give to other Mac users
```

| option | does |
|---|---|
| `--debug` | a debug build: faster to make, and its editor reloads from disk |
| `--format LIST` | any of `vst3`, `au`, `clap`, separated by commas; every format the crate exports by default |
| `--universal` | macOS: one binary for Apple silicon and Intel |
| `--sign IDENTITY` | macOS: signs with your Developer ID; without it, bundles are signed for local use only |
| `--notarize PROFILE` | macOS: has Apple notarize each bundle, with a `notarytool` profile |
| `--out DIR` | puts the bundles somewhere else |
| `--no-check` | skips loading them back |

[Ship a plugin](plugins/ship.md) covers signing step by step.

### An app

In the crate of a program that opens a window with `superb::ui::app`,
`superb bundle` makes `target/bundles/NAME.app` instead, with everything it
needs inside. macOS only so far.

```sh
superb bundle                              # for this machine
superb bundle --universal --sign "Developer ID Application: Acme Audio (TEAMID)" --notarize acme
```

The options are the same, without `--format`. It builds the screen in `ui/`
first: with the `build` script of `ui/package.json`, or from `ui/app.tsx`.

| in `Cargo.toml`, under `[package.metadata.superb]` | is | without it |
|---|---|---|
| `name` | the app's name | the package's: `my-daw` becomes My Daw |
| `id` | the bundle id, such as `com.you.my-daw`; never change it | a stand-in, refused by `--sign` |
| `icon` | a square picture, 1024 by 1024, or an `.icns` | a plain icon |

A crate with several programs names the app with `default-run` under
`[package]`. [Give it to people](react/run.md#give-it-to-people) is the
guide.

## `superb install`

```sh
superb install [DIR] [OPTIONS]
```

Does what `bundle` does, with the same options, then copies the bundles
into your user's plugin folders. On macOS it also runs Apple's `auval` on
an Audio Unit.

| | VST3 | Audio Unit | CLAP |
|---|---|---|---|
| macOS | `~/Library/Audio/Plug-Ins/VST3` | `~/Library/Audio/Plug-Ins/Components` | `~/Library/Audio/Plug-Ins/CLAP` |
| Windows | `%LOCALAPPDATA%\Programs\Common\VST3` | | `%LOCALAPPDATA%\Programs\Common\CLAP` |
| Linux | `~/.vst3` | | `~/.clap` |

## `superb validate`

```sh
superb validate BUNDLE...
```

```sh
superb validate "target/bundles/Tape Drive.vst3" "target/bundles/Tape Drive.clap"
```

Loads each VST3 and CLAP bundle and plays it, then runs the format's own
validator if you have it installed: `pluginval` for VST3 and Audio Unit,
`clap-validator` for CLAP. An Audio Unit is checked by `auval`, which only
sees installed ones, so run `superb install` first.

## Environment variables

| variable | does |
|---|---|
| `SUPERB_SIGN_IDENTITY` | the default for `--sign` |
| `SUPERB_NOTARY_PROFILE` | the default for `--notarize` |
| `SUPERB_HERMES_DIR` | where `setup` puts Hermes, in place of `~/.superb/hermes` |
| `HERMES_SRC`, `HERMES_BUILD` | the Hermes source and build folders a build uses; set both if you moved Hermes |

## `superb-editor`

The npm package has a command of its own, which `superb` runs for you in a
plugin. Run it yourself to build a screen for
[an app](react/run.md):

```sh
bunx superb-editor build app.tsx --out dist/app.js      # once, for shipping
bunx superb-editor dev app.tsx --out dist/app.js        # again on every save
```

| option | does |
|---|---|
| `--out FILE` | where the result goes; `dist/editor.js` by default |
| `--web` | builds for a browser or Tauri, not for a native window |
| `--css FILE` | your Tailwind CSS; `tailwind.css` beside the entry file is found by itself |
| `--external NAME` | leaves an import out of the bundle; repeatable |
