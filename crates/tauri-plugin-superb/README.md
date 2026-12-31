# tauri-plugin-superb

A [Superb](https://github.com/fantasycorp/superb) session in a
[Tauri](https://tauri.app) app. Give the plugin the session, and a page
built with [`@fantasycorp/superb`](https://www.npmjs.com/package/@fantasycorp/superb)
shows it and changes it with no other setup.

```sh
cargo add superb --features daw,devices
cargo add tauri-plugin-superb
```

```rust,ignore
let folder = superb::daw::session::Root::default().folder("My Show");   // ~/superb/My Show
let session = superb::daw::session::open(folder, 256)?;
tauri::Builder::default()
    .plugin(tauri_plugin_superb::init(session))
    .run(tauri::generate_context!())?;
```

Allow it in `capabilities/default.json`:

```json
{ "permissions": ["core:default", "superb:default"] }
```

The page is ordinary `@fantasycorp/superb` React, built for the web:

```tsx
import { View } from "@fantasycorp/superb";
import { Arrangement, createRoot, Mixer, Transport } from "@fantasycorp/superb/daw";

createRoot().render(
  <View className="flex-1 gap-2 p-3 bg-background">
    <Transport />
    <Arrangement className="flex-1" />
    <Mixer height={110} />
  </View>,
);
```

```sh
bunx superb-editor build app.tsx --web --out dist/app.js
```

In the webview, `createRoot` finds the plugin, draws on a canvas filling
the page with Superb's renderer (WebAssembly, shipped in the npm package),
sends the page's commands to the session (with undo), and pulls what
changed, and the meters and playhead, on every animation frame. The Rust
side reaches the session with `app.superb().with(|session| …)`
(`SessionExt`).

[`examples/tauri`](https://github.com/fantasycorp/superb/tree/main/examples/tauri)
is a whole app, and [Where a screen runs](https://github.com/fantasycorp/superb/blob/main/docs/react/run.md#in-a-tauri-app)
is the guide, step by step.

## Licence

Apache-2.0 OR MIT, like Superb. This crate stays out of the superb
workspace because Tauri's own dependencies include MPL-2.0 crates; check
they suit your app.
