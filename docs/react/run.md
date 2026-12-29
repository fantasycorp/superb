# Where a screen runs

One React file runs in a native window, a Tauri app, or a browser. Only the build command and the Rust side differ.

| place | build with | the session is in | needs |
|---|---|---|---|
| [a native window](#in-a-native-window) | `superb-editor build` | your program | [`superb setup`](../cli.md#superb-setup); macOS (Linux builds, less tested) |
| [a Tauri app](#in-a-tauri-app) | `superb-editor build --web` | the Tauri program | nothing more |
| [a browser](#in-a-browser) | `superb-editor build --web` | wherever you connect it to | nothing more |
| [a plugin](../plugins/editor.md) | `superb bundle` | the DAW | [`superb setup`](../cli.md#superb-setup) |

The examples use `ui/app.tsx` from the [quick start](index.md#quick-start).

## In a native window

There is no browser inside: the screen is drawn on the GPU. Start a new
app with one command, and open it with another:

```sh
superb app new "My DAW"
cd my-daw
superb dev
```

[Add a screen](../quick-start.md#add-a-screen) shows what it makes. To put
a screen on a program you already have:

```sh
cargo add superb --features devices,ui,bridge
cd ui
bunx superb-editor build app.tsx --out dist/app.js
```

```rust,ignore
use superb::prelude::*;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut session = session::new()?;
    track::add(&mut session, "Vox", TrackKind::Audio)?;
    devices::output(&mut session, None)?;

    let mut session = superb::ui::app(superb::app_js!())   // ui/dist/app.js, built into the program
        .title("My DAW")
        .size(1100, 720)
        .run(session)?;
    session::save(&mut session)?;
    Ok(())
}
```

`run` returns the session when the window closes. If the window cannot
open, the error still holds the session: `error.into_session()` gives it
back, so no work is lost.

**Reload on save:** `superb dev` opens the program, and reloads the screen
when you save a file in `ui/`. A release build uses only the copy inside it.

The whole program is [`react_window`](../../examples/ui/react_window.rs).

### Give it to people

macOS only so far. On Windows and Linux, use Tauri.

Name the app in `Cargo.toml` (`superb app new` fills in the name):

```toml
[package.metadata.superb]
name = "My DAW"
id = "com.you.my-daw"
icon = "icon.png"       # square, 1024 by 1024, or an .icns; optional
```

Then pack it:

```sh
superb bundle
open "target/bundles/My DAW.app"
```

`superb bundle` builds the screen and the program, and puts Hermes inside,
so the app runs on a Mac with nothing else installed. For other people's
Macs, build for both kinds, sign and notarize:

```sh
superb bundle --universal \
  --sign "Developer ID Application: Acme Audio (TEAMID)" \
  --notarize acme
```

[Signing, the first time](../plugins/ship.md#signing-on-macos-the-first-time)
is the same as for plugins.

Two things to know:

* **Quitting** (Cmd-Q, the Dock, logging out) closes the window, and `run`
  returns. What you do after it, such as saving, always happens.
* **Sessions:** `session::new()` makes one in a temporary folder. In an app
  people keep, use `session::create` or `open` on a folder from
  `session::Root`, which is `~/superb` unless you change it. An app from
  `superb app new` does.

## In a Tauri app

[`tauri-plugin-superb`](../../crates/tauri-plugin-superb/README.md)
connects the page to the session.

In `src-tauri`:

```sh
cargo add superb --features devices
cargo add tauri-plugin-superb
```

`src-tauri/src/main.rs`:

```rust,ignore
use superb::prelude::*;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut session = session::new()?;
    track::add(&mut session, "Vox", TrackKind::Audio)?;
    devices::output(&mut session, None)?;

    tauri::Builder::default()
        .plugin(tauri_plugin_superb::init(session))
        .run(tauri::generate_context!())?;
    Ok(())
}
```

`src-tauri/capabilities/default.json`, so the page is allowed to use it:

```json
{
  "identifier": "default",
  "windows": ["main"],
  "permissions": ["core:default", "superb:default"]
}
```

Build the page, and load it from an `index.html` in the folder Tauri
serves:

```sh
bunx superb-editor build app.tsx --web --out dist/app.js
```

```html
<!doctype html>
<html lang="en">
  <head><meta charset="utf-8" /><title>My DAW</title></head>
  <body><script type="module" src="./app.js"></script></body>
</html>
```

To reach the session from your own Tauri commands, import
`tauri_plugin_superb::SessionExt` and call
`app.superb().with(|session| session::save(session))`. What you change
shows on the page.

The whole app is [`examples/tauri`](../../examples/tauri/src/main.rs).

## In a browser

Build with `--web`, as for Tauri. A browser has no session of its own, so
give `createRoot` a `link`: three functions over whatever reaches your
engine. This one uses `fetch`; a WebSocket works too.

```tsx
import { createRoot, decodeFrame, type Link } from "@fantasycorp/superb";

async function call(name: string, body: unknown = null) {
  const reply = await fetch(`/session/${name}`, { method: "POST", body: JSON.stringify(body) });
  return reply.json();
}

const link: Link = {
  // The whole session, once at the start.
  snapshot: () => call("snapshot"),
  // What the person did: a press, a fader move.
  send: (command) => void call("command", command),
  // What changed since the last pull, and the meters and playhead now.
  pull: async () => {
    const { events, frame } = await call("pull");
    return { events, frame: decodeFrame(Uint8Array.from(frame)) };
  },
};

createRoot({ link }).render(<App />);
```

On the server, `superb::bridge` is the other half: `attach`, `snapshot`,
`events`, `apply` and `frame`
([docs.rs](https://docs.rs/superb/latest/superb/bridge/index.html)).

The page draws on a canvas that fills it. To use one of yours, pass
`createRoot({ canvas })`.
[`demo/browser.tsx`](../../packages/react/demo/browser.tsx) is a whole page,
with a made-up session.
