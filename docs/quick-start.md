# Quick start

Three short paths. Each stands alone, so begin with the one you came for.

| path | you need | you end with |
|---|---|---|
| [Play a session](#play-a-session) | Rust 1.95 or newer | a program that plays two tracks and saves them |
| [Make a plugin](#make-a-plugin) | Rust and [Bun](https://bun.sh) | an effect with its own editor, in your DAW |
| [Add a screen](#add-a-screen) | Rust and [Bun](https://bun.sh) | a DAW window: transport, timeline, mixer |

## Play a session

Make a program and add Superb with sound card support:

```sh
cargo new my-daw
cd my-daw
cargo add superb --features devices
```

On Debian or Ubuntu, first run `sudo apt install pkg-config libasound2-dev`.

Put this in `src/main.rs`:

```rust,no_run
use superb::prelude::*;
use superb::primitives::transport::LoopRange;
use superb::sequence;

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
    let whole = LoopRange::new(TimePosition::ZERO, session.memory.end_position())?;
    session::loop_range(&mut session, Some(whole))?;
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
[session page](flows/session.md) shows both.

**No sound card?** Leave out `--features devices`, replace the
`devices::output` line and the wait for Enter with
`session::steps::render_blocks(&mut session, 200)?`, and you get the audio
back as samples. That is how the examples run in tests.

**Next:** [Flows](flows.md) explains how sessions work.
[Find a function](tasks.md) lists what else you can do.

## Make a plugin

This path makes a React editor, which runs on macOS today. On Windows or
Linux, make [a plugin without one](plugins/index.md#without-a-react-editor).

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

**Next:** [Plugins](plugins/index.md) walks through the files you just
made. [Command line](cli.md) has every command and option.

## Add a screen

React draws the screen and your Rust program owns the session. This path
opens a native window, which is tested on macOS; on Windows, use
[Tauri](react/run.md#in-a-tauri-app).

Start with a folder that holds both:

```sh
cargo install superb-cli
superb setup
cargo new my-daw
cd my-daw
cargo add superb --features devices,ui,bridge
mkdir ui
cd ui
bun add @fantasycorp/superb react
bun add --dev typescript @types/react
```

`ui/tsconfig.json`, so your code editor understands the screen:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "skipLibCheck": true,
    "noEmit": true
  }
}
```

`ui/app.tsx`, the screen:

```tsx
import { Arrangement, createRoot, Mixer, ThemeProvider, themes, Transport, View } from "@fantasycorp/superb";

function App() {
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 gap-3 bg-background p-3">
        <Transport />
        <Arrangement className="flex-1" />
        <Mixer height={110} />
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
```

`src/main.rs`, the session and the window:

```rust,ignore
use superb::prelude::*;
use superb::sequence;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut session = session::new()?;
    let bass = track::add(&mut session, "Bass", TrackKind::Midi)?;
    track::instrument(&mut session, bass, Instrument::Subtractive)?;
    clip::add(&mut session, bass, sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?, TimePosition::ZERO)?;
    devices::output(&mut session, None)?;

    // Opens the window, and gives the session back when it closes.
    let mut session = superb::ui::app(superb::app_js!())
        .title("My DAW")
        .size(1100, 720)
        .run(session)?;
    session::save(&mut session)?;
    Ok(())
}
```

Build the screen, then run the program:

```sh
bunx superb-editor build app.tsx --out dist/app.js
cd ..
cargo run
```

Play, drag a fader, move a clip: each drag is one undo step.

**Next:** [React UI](react/index.md) covers the components, and
[Where a screen runs](react/run.md) has reloading on save, Tauri and the
browser.
