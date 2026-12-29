# Ship

Test the plugin, bundle it, sign it, and give it to people.

## Before the first release

These are saved in people's projects, so settle them now and never change
them:

- [ ] `Info`'s id, such as `com.acmeaudio.tape_drive`
- [ ] `Info::vendor`, your name in place of "Your Company"
- [ ] `Info::au`, your two Audio Unit codes
- [ ] an `.id("…")` on every parameter

[Sound](sound.md#name-and-codes) explains each one.

## Test

```sh
(cd ui && bun install && bun run build)    # once in a fresh checkout: the plugin embeds the editor
cargo test
```

## Bundle

For your own machine:

```sh
superb install
```

For other Mac users, one command builds for both kinds of Mac, signs,
notarizes and checks the result:

```sh
superb bundle --universal \
  --sign "Developer ID Application: Acme Audio (TEAMID)" \
  --notarize acme
```

The bundles are in `target/bundles`, ready to zip or put in an installer.
Hermes is inside each one, so the person using it installs nothing else.
They run on macOS 11 and later.

## Signing on macOS, the first time

macOS blocks downloaded plugins that are not signed and notarized. You need
a paid Apple Developer account.

1. In Xcode, or at developer.apple.com, make a **Developer ID Application**
   certificate.
2. Find its exact name:

   ```sh
   security find-identity -v -p codesigning
   ```

3. Save a notarization login as a profile, here called `acme`. It asks for
   an app-specific password:

   ```sh
   xcrun notarytool store-credentials acme --apple-id you@example.com --team-id TEAMID
   ```

4. Pass both to `superb bundle`, or set `SUPERB_SIGN_IDENTITY` and
   `SUPERB_NOTARY_PROFILE` once.

## Check

`superb bundle` already loads each VST3 and CLAP bundle and plays audio
through it. It runs a note effect but does not check the notes it sends. To
run the formats' own validators too:

```sh
superb validate "target/bundles/Tape Drive.vst3" "target/bundles/Tape Drive.clap"
```

[`superb validate`](../cli.md#superb-validate) says which ones it runs.
Then open the plugin in the DAWs your users have. A validator does not
replace that.

## Formats

| format | some DAWs that load it |
|---|---|
| VST3 | Ableton Live, Bitwig, Cubase, FL Studio, Reaper, Studio One |
| Audio Unit | GarageBand, Logic, MainStage, Ableton Live |
| CLAP | Bitwig, Reaper, Studio One |

## Size and start-up

| | with a React editor | without |
|---|---|---|
| bundle, both kinds of Mac | about 15 MB | under 1 MB |

A release bundle holds the editor as compiled bytecode, so it opens without
parsing any JavaScript. The compiled form cannot run `eval` or
`new Function`; an editor that uses them works only in debug builds.

`superb bundle` makes that bytecode. If you build with
`cargo build --release` yourself, run `superb bundle` once first.
