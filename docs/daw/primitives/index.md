# DAW primitives

`superb::daw::primitives`: what the flows are made of, for when a flow is not quite what you want.

Every flow function's docs end with **Made of:**, the calls it performs in
order. Those calls are here and in the [audio engine](../../audio/index.md).

| page | in DAW terms | holds |
|---|---|---|
| [mixer](mixer.md) | the mixer | tracks, buses, sends, inserts, pan laws, meters |
| [automation](automation.md) | automation | envelopes; read, touch, latch and write |
| [undo](undo.md) | undo history | an undo stack with groups and merging |
| [session](session.md) | what a session remembers | `Memory`: tracks, clips, routing, tempo; saving and loading |
| [plugins](plugins.md) | the plugin host | CLAP and VST3 plugins as graph nodes |

The root holds the ids of what a session holds: `TrackId`, `BusId`,
`SendId`, `ClipId`, `MarkerId` and `InsertId`. `superb::audio::IdGenerator`
makes them.
