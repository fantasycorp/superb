# Quick start

Superb makes plugins and builds DAWs. Begin with the one you came for.

| path | you need | you end with |
|---|---|---|
| [Make a plugin](#make-a-plugin) | Rust 1.95 or newer and [Bun](https://bun.sh) | an effect with its own editor, in your DAW |
| [Build a DAW](#build-a-daw) | Rust and [Bun](https://bun.sh) | a DAW window: transport, timeline, mixer |
| [Play a session](#play-a-session) | Rust | the same DAW code with no window: two tracks, played and saved |

## Make a plugin

This path makes a React editor, which runs on macOS today. On Windows or
Linux, make [a plugin without one](plugin/index.md#without-a-react-editor).

Install the `superb` command, and set it up once per machine:

```sh
cargo install superb-cli
superb setup
```

Make an effect, and open its editor in a window:

```sh
superb plugin new "Tape Drive" --vendor "Acme Audio"
cd tape-drive
superb dev
```

A tone plays through the effect while the window is open. Change a colour
in `ui/editor.tsx` or a range in `src/lib.rs`, save, and the window
follows. For a synth instead of an effect, add `--instrument`.

Put it where your DAW looks:

```sh
superb install
```

Rescan plugins in your DAW and add Tape Drive to a track.

**Next:** [Make a plugin](plugin/index.md) walks through the files you just
made. [Command line](cli.md) has every command and option.

## Build a DAW

React draws the screen and your Rust program owns the session. This path
opens a native window, which is tested on macOS; on Windows, use
[Tauri](react/run.md#in-a-tauri-app).

Install the `superb` command, and set it up once per machine:

```sh
cargo install superb-cli
superb setup
```

Make a DAW, and open it:

```sh
superb daw new "My DAW"
cd my-daw
superb dev
```

`ui/app.tsx` is the screen. Change it, save, and the window follows:

```tsx
import { ThemeProvider, themes, View } from "@fantasycorp/superb";
import { Arrangement, createRoot, DeviceChain, Mixer, Transport, useSelection } from "@fantasycorp/superb/daw";

function App() {
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 gap-3 bg-background p-3">
        <Transport />
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {track !== null ? <DeviceChain track={track} /> : null}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
```

`src/main.rs` makes the session, opens the window and saves:

```rust,ignore
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut session = song()?;                       // ~/superb/My DAW, made on the first run
    if let Err(e) = devices::output(&mut session, None) {
        eprintln!("no sound: {e}");
    }

    // Opens the window, and gives the session back when it closes.
    let mut session = app(app_js!())
        .title("My DAW")
        .size(1100, 720)
        .run(session)?;
    session::save(&mut session)?;
    Ok(())
}
```

After a change to the Rust, close the window: it saves, and opens again
with the change.

Play, drag a fader, move a clip: each drag is one undo step.

**Next:** [React UI](react/index.md) covers the components, and
[Where a screen runs](react/run.md) has making an app to give to people,
Tauri and the browser.

## Play a session

Make a program and add Superb with sound card support:

```sh
cargo new my-daw
cd my-daw
cargo add superb --features daw,devices
```

On Debian or Ubuntu, first run `sudo apt install pkg-config libasound2-dev`.

Put this in `src/main.rs`:

```rust,no_run
use superb::daw::*;

fn main() -> Result<()> {
    // A session holds everything: tracks, clips, tempo, undo and the engine.
    let mut session = session::new()?;
    session::tempo(&mut session, 100.0)?;

    // A MIDI track, an instrument to play it, and a clip of notes.
    let bass = track::add(&mut session, "Bass", TrackKind::Midi)?;
    track::instrument(&mut session, bass, Instrument::Subtractive)?;
    let riff = sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?;   // each step is half a beat
    clip::add(&mut session, bass, riff, TimePosition::ZERO)?;

    // An audio track, with half a second of a tone made in code.
    let tone = track::add(&mut session, "Tone", TrackKind::Audio)?;
    let samples = PlanarBuffer::sine(440.0, 0.2, SampleRate::HZ_48K, 24_000);
    clip::add(&mut session, tone, samples, TimePosition::ZERO)?;

    // Mix it.
    track::volume(&mut session, tone, -12.0)?;                    // decibels
    track::pan(&mut session, tone, 0.5)?;                         // -1 is left, 1 is right
    insert::add(&mut session, bass, Effect::Compressor)?;

    // Hear it, around and around.
    transport::looping(&mut session, true)?;
    devices::output(&mut session, None)?;                         // the default output
    transport::start(&mut session)?;
    println!("Playing. Press Enter to stop.");
    let _ = std::io::stdin().read_line(&mut String::new());
    transport::stop(&mut session)?;

    session::save(&mut session)?;
    println!("Saved in {}", session.folder.display());
    Ok(())
}
```

```sh
cargo run
```

`session::new` works in a temporary folder. To keep a session, name its
folder with `session::create`, and open it again with `session::open`; the
[session page](daw/session.md) shows both.

**No sound card?** Leave out `devices`, replace the
`devices::output` line and the wait for Enter with
`session::steps::render_blocks(&mut session, 200)?`, and you get the audio
back as samples. That is how the examples run in tests.

**Next:** [Build a DAW](daw/index.md) explains how sessions work.
[Find a function](tasks.md) lists what else you can do.
