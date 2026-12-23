# Quick start

Which function to call. Each flow page opens with a full example; the
linked reference has every signature, argument, error and undo step.
[ARCHITECTURE.md](ARCHITECTURE.md) is the rules, [TERMINOLOGY.md](TERMINOLOGY.md)
the words.

## Do this

| you want | call | reference |
|---|---|---|
| a new session | `session::create` | [session](flows/session.ref.md) |
| open or save | `session::open`, `session::save` | [session](flows/session.ref.md) |
| where files go | `session::layout`, `Root`, `Layout` | [session](flows/session.ref.md) |
| bring in an audio file | `session::import_audio`, then `clip::add` with what it returned | [session](flows/session.ref.md), [clip](flows/clip.ref.md) |
| keep mute, solo, arm, the playhead | `session::state_file` | [session](flows/session.ref.md) |
| tempo, a tempo change or ramp, a meter | `session::tempo`, `tempo_change` (`TempoChange::Step` / `Ramp`), `meter_change` | [session](flows/session.ref.md) |
| a loop range | `session::loop_range`, then `transport::looping` | [session](flows/session.ref.md), [transport](flows/transport.ref.md) |
| undo or redo | `session::undo`, `session::redo` | [session](flows/session.ref.md) |
| a track | `track::add`; `archive` / `restore`; `rename`, `move_to`, `color` | [track](flows/track.ref.md) |
| mute, solo, arm, monitor, input | `track::mute`, `solo`, `arm`, `monitor`, `input`, `midi_channel` | [track](flows/track.ref.md) |
| volume, pan, route, a meter | `track::volume`, `pan`, `route`, `peak` | [track](flows/track.ref.md) |
| a clip | `clip::add`, `move_to`, `split`, `trim`, `gain`, `fade_in`, `fade_out`, `mute`, `rename`, `archive`, `restore` | [clip](flows/clip.ref.md) |
| place by bar or beat | any `at` takes `At::bar(5)`, a `BeatPosition` or a `Bbt` as well as a `TimePosition` (`clip`, `marker`, `transport::seek`) | [clip](flows/clip.ref.md) |
| samples you made, or a bounce, on a track | `clip::add` with the `PlanarBuffer` | [clip](flows/clip.ref.md) |
| notes from a line of text | `sequence::notes("C2 . Eb2+G2 -", 0.5)`, then `clip::add` | [clip](flows/clip.md#notes-as-text) |
| notes in a MIDI clip | `clip::add_note`, `remove_note`, `change_note` | [clip](flows/clip.ref.md) |
| a marker | `marker::add`, `move_to`, `rename`, `remove` | [marker](flows/marker.ref.md) |
| play, stop, locate | `transport::start`, `stop`, `seek`, `rewind`, `looping`, `playhead`, `state` | [transport](flows/transport.ref.md) |
| a send | `send::add`, `remove`, `level`, `on` | [send](flows/send.ref.md) |
| an effect on a track | `insert::add`, `remove`, `move_to`, `param`, `bypass`, `reduction` | [insert](flows/insert.ref.md) |
| a plugin on a track | `plugin::scan`, then `insert::add(.., Effect::Plugin(..))`; `plugin::params`, `param`, `value`, `missing` | [plugin](flows/plugin.ref.md) |
| an instrument plugin on a MIDI track | `track::instrument(.., Instrument::Plugin(..))`; `track::instrument_plugin_params` | [track](flows/track.ref.md) |
| a sound you wrote with `dsp` on a track | `plugin::processor::<Fx<MyEffect>>()` or `::<Poly<MyVoice, 8>>()`, then `insert::add` or `track::instrument` with it | [plugin](flows/plugin.ref.md) |
| a plugin to sell (VST3, AU, CLAP) | `export_plugin!` in its own crate; `superb plugin new`, `dev`, `bundle` | [plugins](react/plugins.md) |
| play notes from code | `midi::play_note`, `release_note`, `send` | [midi](flows/midi.ref.md) |
| a hardware keyboard | `devices::midi_inputs`, `midi::connect_input` | [devices](flows/devices.ref.md), [midi](flows/midi.ref.md) |
| record | `record::start`, `punch_in`, `punch_out`, `collect`, `stop` | [record](flows/record.ref.md) |
| a crash left files | `record::unfinished`, `record::recover` | [record](flows/record.ref.md) |
| the click, a count-in | `metronome::on`, `level`, `count_in` | [metronome](flows/metronome.ref.md) |
| a mix, or stems | `export::bounce`, `export::stems` | [export](flows/export.ref.md) |
| speakers and inputs | `devices::outputs`, `output`, `close_output`, `inputs`, `input`, `close_input` | [devices](flows/devices.ref.md) |
| hear with no sound card | `session::steps::render_blocks` | [session](flows/session.md#steps) |
| rebuild the mixer now | `session::steps::rebuild` | [session](flows/session.md#steps) |

State (mute, solo, arm, monitor, input, clip mute, send on/off, insert
bypass, looping,
the click, the count-in, the playhead) is heard at the next block, is not
an undo step, and is saved only after `session::state_file`. Volume, pan,
send level and the other drags are edits: calls within
`Session::COALESCE_WINDOW` (half a second) merge into one undo step.

## Not a flow

These exist in the crate. A session does not apply them for you.

| you want | call | heard when you use the flows? |
|---|---|---|
| automation | `primitives::automation`: `AutomationLane::apply_block`, `AutomationBank` | no. The memory does not own lanes |
| loudness, true peak, an offset, silence | `primitives::analysis::{meter, offset, silence}` | `export::stems` reports loudness of each file. The meters are yours to call |
| VST3 hosting without the `vst3` feature | `primitives::plugins::vst3` | `AVAILABLE` is `false`. Every call returns `unsupported()`; turn the feature on |

## Writing sound

Three traits in `superb::dsp`, from the most help to the least:

| you write | for | it becomes a processor with |
|---|---|---|
| `Voice`: one note, sample by sample | an instrument | `Poly<MyVoice, N>` (voices, notes, sustain, pitch bend) |
| `Effect`: a block of audio changed in place | an effect | `Fx<MyEffect>` |
| `Processor`: blocks and events, everything yourself | anything else | itself |

A processor goes three places, unchanged: a track in your own session
(`plugin::processor`), a plugin for every DAW (`export_plugin!`), and a
test (call `process` on it).

`Memory` is the data (`superb::primitives::session::Memory`). `Session` is
the open session (`session::Session`). Commands are `Command<Memory>`.
