# Find a function

Every job Superb does for you, and the function that does it.

Each link goes to the reference: signature, arguments, errors and undo. The
[flow pages](flows.md) have whole programs.

## Sessions and files

| to | call |
|---|---|
| start a session you will not keep | [`session::new`](flows/session.ref.md) |
| make, open or save one | [`session::create`, `open`, `save`](flows/session.ref.md) |
| bring in an audio file | [`session::import_audio`](flows/session.ref.md), then `clip::add` with what it returns |
| undo or redo | [`session::undo`, `redo`](flows/session.ref.md) |
| set the tempo, change it later on, or glide to another | [`session::tempo`, `tempo_change`](flows/session.ref.md) |
| set the time signature | [`session::meter_change`](flows/session.ref.md) |
| remember mute, solo, arm and the playhead | [`session::state_file`](flows/session.ref.md) |
| find out what went wrong quietly | [`session::warnings`](flows/session.ref.md) |
| know where files go | [`session::layout`](flows/session.ref.md) |

## Tracks and mixing

| to | call |
|---|---|
| add a track (audio, MIDI or bus) | [`track::add`](flows/track.ref.md) |
| set volume or pan, or read the meter | [`track::volume`, `pan`, `peak`](flows/track.ref.md) |
| mute or solo | [`track::mute`, `solo`](flows/track.ref.md) |
| send a track through a bus | [`track::route`](flows/track.ref.md) |
| send a copy to a bus, for a shared reverb | [`send::add`, `level`, `on`](flows/send.ref.md) |
| rename, reorder or colour | [`track::rename`, `move_to`, `color`](flows/track.ref.md) |
| take a track away, and bring it back | [`track::archive`, `restore`](flows/track.ref.md) |
| work on the master | the `track` functions, with `session.memory.master().id()` |

## Clips, notes and markers

| to | call |
|---|---|
| put audio or notes on a track | [`clip::add`](flows/clip.ref.md) |
| write notes as text | [`sequence::notes("C2 . Eb2+G2 -", 0.5)`](flows/clip.md#notes-as-text) |
| move, split or trim | [`clip::move_to`, `split`, `trim`](flows/clip.ref.md) |
| fade, or change the gain | [`clip::fade_in`, `fade_out`, `gain`](flows/clip.ref.md) |
| edit notes | [`clip::add_note`, `change_note`, `remove_note`](flows/clip.ref.md) |
| place by bar or beat | pass `At::bar(5)` or `BeatPosition::new(16.0)` wherever a function takes `at` |
| name a place on the timeline | [`marker::add`, `move_to`, `rename`, `remove`](flows/marker.ref.md) |

## Playing

| to | call |
|---|---|
| play and stop | [`transport::start`, `stop`](flows/transport.ref.md) |
| move the playhead, or read it | [`transport::seek`, `rewind`, `playhead`](flows/transport.ref.md) |
| loop the whole session | [`transport::looping`](flows/transport.ref.md) |
| loop part of it | the same, after [`session::loop_range`](flows/session.ref.md) |
| turn the click on | [`metronome::on`, `level`](flows/metronome.ref.md) |
| hear it through the speakers | [`devices::output`](flows/devices.ref.md) |
| get the audio with no sound card | [`session::steps::render_blocks`](flows/session.md#steps) |

## Instruments, effects and plugins

| to | call |
|---|---|
| choose what plays a MIDI track | [`track::instrument`](flows/track.ref.md) |
| add a compressor, limiter, gate, de-esser or leveler | [`insert::add`, `param`, `bypass`](flows/insert.ref.md) |
| find installed plugins | [`plugin::scan`](flows/plugin.ref.md) |
| use one as an effect | `insert::add` with `Effect::Plugin` ([example](flows/plugin.md#example)) |
| use one as an instrument | `track::instrument` with `Instrument::Plugin` ([example](flows/plugin.md#an-instrument-plugin)) |
| open a plugin's window | [`plugin::create_editor`](flows/plugin.md#open-a-plugins-window) |
| use a sound you wrote | [`plugin::processor`](plugins/sound.md#use-it-in-a-session) |

## MIDI and recording

| to | call |
|---|---|
| play a note from code | [`midi::play_note`, `release_note`](flows/midi.ref.md) |
| connect a keyboard | [`devices::midi_inputs`](flows/devices.ref.md), then [`midi::connect_input`](flows/midi.ref.md) |
| hear a track's input | [`track::monitor`](flows/track.ref.md) |
| record | [`track::arm`](flows/track.ref.md), then [`record::start`, `stop`](flows/record.ref.md) |
| count in first | [`metronome::count_in`](flows/metronome.ref.md) |
| record only part of it | [`record::punch_in`, `punch_out`](flows/record.ref.md) |
| recover after a crash | [`record::unfinished`, `recover`](flows/record.ref.md) |

## Exporting

| to | call |
|---|---|
| bounce a mix to WAV | [`export::bounce`](flows/export.ref.md) |
| bounce each track to its own file | [`export::stems`](flows/export.ref.md) |
| show progress, or cancel | pass a `Progress` ([example](flows/export.md#example)) |

## Making plugins and screens

| to | use |
|---|---|
| make a plugin | [`superb plugin new`](plugins/index.md) |
| write an effect or an instrument | [`dsp::Effect`, `dsp::Voice`](plugins/sound.md) |
| write a plugin that sends notes | [`dsp::NoteEffect`](plugins/sound.md#a-note-effect) |
| export VST3, Audio Unit and CLAP | [`export_plugin!`](plugins/sound.md#an-effect) and [`superb bundle`](cli.md#superb-bundle) |
| make an app with a window | [`superb app new`](quick-start.md#add-a-screen) |
| show a session in React | [`superb::ui::app`, or Tauri](react/run.md) |
| give that app to people | [`superb bundle`](react/run.md#give-it-to-people) |
| show it in another Rust UI | [`superb::state`](react/index.md#another-ui-toolkit) |

## Only in the primitives

A session does not do these for you yet; call them yourself.

| to | use |
|---|---|
| automate a parameter over time | [`primitives::automation`](primitives/automation.md) |
| measure loudness and true peak | [`primitives::analysis::meter`](primitives/analysis.md) (`export::stems` measures its files for you) |
| line two recordings up | [`primitives::analysis::offset`](primitives/analysis.md) |
| find silence | [`primitives::analysis::silence`](primitives/analysis.md) |
