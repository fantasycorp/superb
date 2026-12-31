# plugins

Use other people's plugins in your DAW: find them, put them on tracks, set their parameters, open their windows.

CLAP comes with `daw`; add the `vst3` feature for VST3. To make a plugin of
your own, see [Make a plugin](../plugin/index.md): that is `superb::plugin`,
without the s.

## Example

```rust,no_run
use superb::daw::primitives::plugins::PluginChange;
use superb::daw::primitives::session::{Effect, PluginRef, TrackKind};
use superb::audio::Result;
use superb::daw::{insert, plugins, session, track, transport};

fn main() -> Result<()> {
    let mut session = session::new()?;   // a scratch folder, 48 kHz
    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;

    let found = plugins::scan(None)?;                                // every plugin installed
    let Some(reverb) = found.iter().find(|p| p.is_audio_effect()) else {
        println!("no effect is installed");
        return Ok(());
    };
    println!("{} by {}", reverb.name, reverb.vendor);

    // A plugin is an insert. It is loaded here, once.
    let verb = insert::add(&mut session, vox, Effect::Plugin(PluginRef::from(reverb)))?;
    for p in plugins::params(&mut session, verb)? {
        println!("  {:>4}  {}  {}..{} (default {})", p.id, p.name, p.min, p.max, p.default);
    }
    if let Some(first) = plugins::params(&mut session, verb)?.first().cloned() {
        plugins::param(&mut session, verb, first.id, first.max)?;    // heard at once; one undo step per drag
        println!("{} is now {}", first.name, plugins::value(&mut session, verb, first.id)?);
    }

    transport::start(&mut session)?;
    // While a control for the plugin is on screen: what it changed itself.
    for change in plugins::changes(&mut session, verb)? {
        match change {
            PluginChange::Touched { id } => println!("{id} is held in the plugin's own view"),
            PluginChange::Value { id, value } => println!("{id} moved to {value}"),
            PluginChange::Released { id } => println!("{id} was let go"),
        }
    }
    track::add(&mut session, "gtr", TrackKind::Audio)?;             // rebuilds the mixer; the plugin keeps running
    insert::bypass(&mut session, verb, true)?;                      // state; the plugin stays loaded
    session::save(&mut session)?;                                   // its state goes to plugins/<insert id>.state
    insert::remove(&mut session, verb)?;
    session::undo(&mut session)?;                                   // loaded again, as it was
    Ok(())
}
```

## An instrument plugin

An effect is an insert. An instrument goes on a MIDI track and plays its
notes:

```rust,no_run
use superb::daw::*;
use superb::daw::primitives::session::PluginRef;
use superb::daw::sequence;

fn main() -> Result<()> {
    let mut session = session::new()?;
    let keys = track::add(&mut session, "Keys", TrackKind::Midi)?;

    let found = plugins::scan(None)?;
    let Some(synth) = found.iter().find(|p| p.is_instrument()) else {
        println!("no instrument is installed");
        return Ok(());
    };
    track::instrument(&mut session, keys, Instrument::Plugin(PluginRef::from(synth)))?;
    clip::add(&mut session, keys, sequence::notes("C4+E4+G4 - - -", 1.0)?, TimePosition::ZERO)?;

    // Its parameters are read and set with the track, not an insert.
    for p in track::instrument_plugin_params(&mut session, keys)? {
        println!("{}  {}  {}..{}", p.id, p.name, p.min, p.max);
    }
    Ok(())
}
```

## Open a plugin's window

For CLAP and VST3 plugins. Your UI makes a window and hands over its native
handle:

```rust,ignore
use superb::daw::primitives::plugins::EditorParent;

if plugins::has_editor(&mut session, reverb)? {
    let mut editor = plugins::create_editor(&mut session, reverb)?;
    let (width, height) = editor.size();
    // Make a window that size in your UI toolkit, then:
    editor.set_resize_callback(Box::new(|width, height| { /* the plugin wants this size */ }));
    editor.attach(EditorParent::ns_view(view))?;   // an NSView; EditorParent::hwnd on Windows
    // When the user resizes your window:
    editor.resize(width, height)?;
    // Before you close the window:
    editor.detach();
}
```

While the window is open, call these on your UI's timer, about 30 times a
second:

- `plugins::service`: some plugins only draw and answer the mouse when it runs.
- `plugins::changes`: a knob turned in that window reaches the session.

Sizes are in points on macOS and in pixels on Windows and Linux. On Linux the
window has to be an X11 one.

[`plugin_window`](../../examples/daw/flows/plugin_window.rs) is a whole program that
does this with winit: `cargo run --example plugin_window --features daw`.

## Verbs

| verb | does | undo |
|---|---|---|
| `scan(Option<&Progress>) -> Vec<PluginDescriptor>` | every plugin installed, plus those under `CLAP_PATH` and `VST3_PATH`; a `Progress` counts them and can cancel | |
| `insert::add(session, track, Effect::Plugin(PluginRef::from(&descriptor)))` | loads the plugin and puts it on the track | one |
| `insert::remove`, `move_to`, `bypass` | as for any insert | one, one, state |
| `params(session, insert) -> Vec<ParamInfo>` | id, name, range and default of each parameter | |
| `param(session, insert, id, value)` | heard at the plugin's next block | drag |
| `value(session, insert, id) -> f64` | read from the plugin, now | |
| `changes(session, insert) -> Vec<PluginChange>` | what the plugin changed itself since you last asked: `Touched`, `Value`, `Released` | drag, per value |
| `service(session) -> Vec<Serviced>` | does what plugins ask for: reloads one whose channels, latency or parameters changed | one, for values |
| `has_editor(session, insert) -> bool`, `create_editor(session, insert)` | the plugin's own window | |
| `missing(session) -> Vec<(InsertId, SuperbError)>` | plugins that could not be loaded, and why | |
| `processor::<P>() -> PluginRef` | a sound you wrote with `superb::plugin`, as a plugin with no bundle ([Sound](../plugin/sound.md#use-it-in-a-session)) | |

Every signature, argument, error and undo step: [plugin reference](plugins.ref.md).

## Notes

### On your UI's timer

- Call `service` for the session, and `changes` for each plugin whose
  controls are on screen. A value a plugin reports goes into the session,
  so it is saved and can be undone.

### Loading and saving

- A plugin is loaded once and keeps running while the mixer is rebuilt
  around it, so its tails and its state carry on.
- `session::save` writes each plugin's state to a file of its own,
  `plugins/<insert id>.state`. Undo, and restoring a track, bring a plugin
  back as it was.
- A plugin missing from this machine does not stop a session from opening.
  Its insert is kept, silent, and listed by `missing`. Adding one that
  cannot be loaded is an error.
- A processor from `plugins::processor` is saved by its `Info::id`. The
  program that opens the session must have called `plugins::processor` for
  that type first.
- A bounce runs a second copy of each plugin in the same state, so it does
  not disturb what is playing.

### Limits

- An effect needs as many inputs and outputs as the session (stereo). An
  instrument needs as many outputs.
- Side chains and extra outputs are not connected yet.
- A CLAP plugin has one window at a time, and it closes if `service` loads the
  plugin again. A CLAP plugin that can only open a window of its own, not one
  inside yours, has no editor here.
- To load plugins from somewhere else, or host another format, replace
  `session.plugin_loader`.
