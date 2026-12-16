//! [`PluginInstrumentNode`]: a plugin instrument as a track's sound source.

use core::any::Any;
use std::sync::Arc;

use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::graph::nodes::ScheduledNoteEvent;
use crate::primitives::graph::{Node, NodeChannels, ProcessContext, ProcessStatus};
use crate::primitives::midi::{MidiChannel, MidiEvent, MidiEventBuffer, MidiMessage};
use crate::primitives::SampleRate;

use super::PluginNode;

/// MIDI events one block can carry into the plugin; more are dropped.
const EVENT_CAPACITY: usize = 512;

/// A [`PluginNode`] that plays a track's notes: the clip notes scheduled for
/// the block (sorted by sample) merged
/// with the engine's live MIDI, handed to the plugin as the block's MIDI.
/// The plugin gets silence for any audio input it has; the node is a
/// generator in the graph.
///
/// When the transport stops or jumps back at the loop end, every note the
/// node started and has not ended gets its note-off at the start of the
/// block, so nothing hangs. Everything else (the carry key, parameters,
/// bypass, latency) is the inner node's.
pub struct PluginInstrumentNode {
    inner: PluginNode,
    notes: Arc<[ScheduledNoteEvent]>,
    outputs: usize,
    inputs: usize,
    only_channel: Option<u8>,
    midi: MidiEventBuffer,
    silence: PlanarBuffer,
    /// One bit per (channel, note) the node has started and not ended.
    held: [u128; 16],
    was_rolling: bool,
}

impl PluginInstrumentNode {
    /// Plays `notes` (sorted by sample) and live MIDI through `inner`.
    pub fn new(inner: PluginNode, notes: Arc<[ScheduledNoteEvent]>) -> Self {
        let channels = inner.channels();
        Self {
            inner,
            notes,
            outputs: channels.outputs,
            inputs: channels.inputs,
            only_channel: None,
            midi: MidiEventBuffer::with_capacity(EVENT_CAPACITY),
            silence: PlanarBuffer::new(channels.inputs, 0),
            held: [0; 16],
            was_rolling: false,
        }
    }

    /// Takes live MIDI only from `channel` (0..=15); `None` takes every
    /// channel. Clip notes always play.
    pub fn midi_channel(mut self, channel: Option<u8>) -> Self {
        self.only_channel = channel;
        self
    }

    /// The wrapped plugin node (take its parameter sender and handles here
    /// before the node goes into a graph).
    pub fn plugin(&mut self) -> &mut PluginNode {
        &mut self.inner
    }

    fn push(&mut self, frame: u32, on: bool, channel: u8, note: u8, velocity: u8) {
        let (Ok(ch), true) = (MidiChannel::new(channel), note < 128) else {
            return;
        };
        let bit = 1u128 << note;
        let slot = &mut self.held[usize::from(channel & 15)];
        let message = if on {
            *slot |= bit;
            MidiMessage::NoteOn {
                channel: ch,
                note,
                velocity: velocity.max(1),
            }
        } else {
            *slot &= !bit;
            MidiMessage::NoteOff {
                channel: ch,
                note,
                velocity,
            }
        };
        // A full buffer drops the event: nothing can be reported here.
        let _ = self.midi.push(MidiEvent { frame, message });
    }

    fn release_all(&mut self) {
        for channel in 0..16u8 {
            let mut bits = self.held[usize::from(channel)];
            while bits != 0 {
                let note = bits.trailing_zeros() as u8;
                bits &= bits - 1;
                self.push(0, false, channel, note, 0);
            }
        }
    }
}

impl Node for PluginInstrumentNode {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn channels(&self) -> NodeChannels {
        NodeChannels::generator(self.outputs)
    }

    fn prepare(&mut self, sample_rate: SampleRate, max_frames: usize) {
        self.silence = PlanarBuffer::new(self.inputs, max_frames.max(1));
        self.inner.prepare(sample_rate, max_frames);
    }

    fn reset(&mut self) {
        self.held = [0; 16];
        self.inner.reset();
    }

    fn carry(&mut self) -> Option<(u64, &mut Option<Box<dyn Any + Send>>)> {
        self.inner.carry()
    }

    fn process(
        &mut self,
        ctx: &ProcessContext<'_>,
        _input: &PlanarBuffer,
        output: &mut PlanarBuffer,
    ) -> ProcessStatus {
        let frames = ctx.frames;
        self.midi.clear();
        let rolling = ctx.time.rolling;
        if (self.was_rolling && !rolling) || (rolling && ctx.time.wrapped) {
            self.release_all();
        }
        self.was_rolling = rolling;

        // Merge the clip notes in this block with the live MIDI, by frame.
        let block_start = ctx.time.start.samples();
        let block_end = block_start + frames as i64;
        let (mut n, n_end) = if rolling && frames > 0 {
            (
                self.notes.partition_point(|e| e.sample < block_start),
                self.notes.partition_point(|e| e.sample < block_end),
            )
        } else {
            (0, 0)
        };
        let last = frames.saturating_sub(1) as u32;
        let mut live = ctx.midi.iter().peekable();
        loop {
            let note = (n < n_end).then(|| self.notes[n]);
            let note_frame = note.map(|e| (e.sample - block_start).clamp(0, last as i64) as u32);
            let live_frame = live.peek().map(|e| e.frame.min(last));
            match (note, note_frame, live_frame) {
                (None, _, None) => break,
                (Some(e), Some(at), live_at) if live_at.is_none_or(|l| at <= l) => {
                    self.push(at, e.on, e.channel, e.note, e.velocity);
                    n += 1;
                }
                (_, _, Some(at)) => {
                    let event = live.next().expect("peeked");
                    let (on, channel, note, velocity) = match event.message {
                        MidiMessage::NoteOn {
                            channel,
                            note,
                            velocity,
                        } => (velocity > 0, channel, note, velocity),
                        MidiMessage::NoteOff {
                            channel,
                            note,
                            velocity,
                        } => (false, channel, note, velocity),
                        _ => continue,
                    };
                    let channel = channel.index();
                    if self.only_channel.is_some_and(|only| only != channel) {
                        continue;
                    }
                    self.push(at, on, channel, note, velocity);
                }
                _ => break,
            }
        }

        let _ = self.silence.set_frames(frames.min(self.silence.capacity()));
        let inner_ctx = ProcessContext {
            midi: &self.midi,
            input_is_silent: true,
            input: None,
            ..*ctx
        };
        self.inner.process(&inner_ctx, &self.silence, output)
    }

    fn latency_frames(&self) -> usize {
        self.inner.latency_frames()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::graph::BlockTime;
    use crate::primitives::plugins::{
        AudioPortLayout, ParamInfo, PluginDescriptor, PluginFormat, PluginInstance,
    };
    use crate::primitives::{Result, TimePosition};
    use std::sync::Mutex;

    /// An instrument that writes down the MIDI of each block.
    struct Listener {
        desc: PluginDescriptor,
        heard: Arc<Mutex<Vec<(u32, bool, u8)>>>,
        active: bool,
    }

    impl PluginInstance for Listener {
        fn descriptor(&self) -> &PluginDescriptor {
            &self.desc
        }
        fn ports(&self) -> AudioPortLayout {
            AudioPortLayout {
                inputs: 0,
                outputs: 2,
            }
        }
        fn params(&self) -> &[ParamInfo] {
            &[]
        }
        fn param_value(&self, _: u32) -> Result<f64> {
            Ok(0.0)
        }
        fn set_param(&mut self, _: u32, _: f64) -> Result<()> {
            Ok(())
        }
        fn activate(&mut self, _: SampleRate, _: usize) -> Result<()> {
            self.active = true;
            Ok(())
        }
        fn deactivate(&mut self) {
            self.active = false;
        }
        fn is_active(&self) -> bool {
            self.active
        }
        fn reset(&mut self) {}
        fn process(
            &mut self,
            ctx: &ProcessContext<'_>,
            input: &PlanarBuffer,
            _: &mut PlanarBuffer,
        ) -> ProcessStatus {
            assert!(ctx.input_is_silent && input.is_silent());
            let mut heard = self.heard.lock().unwrap();
            for e in ctx.midi.iter() {
                match e.message {
                    MidiMessage::NoteOn { note, .. } => heard.push((e.frame, true, note)),
                    MidiMessage::NoteOff { note, .. } => heard.push((e.frame, false, note)),
                    _ => {}
                }
            }
            ProcessStatus::Normal
        }
        fn latency_frames(&self) -> usize {
            0
        }
        fn save_state(&mut self) -> Result<Vec<u8>> {
            Ok(Vec::new())
        }
        fn load_state(&mut self, _: &[u8]) -> Result<()> {
            Ok(())
        }
    }

    fn block(start: i64, rolling: bool, midi: &MidiEventBuffer) -> ProcessContext<'_> {
        ProcessContext {
            sample_rate: SampleRate::HZ_48K,
            frames: 16,
            time: BlockTime {
                rolling,
                start: TimePosition::from_samples(start),
                ..BlockTime::free_running()
            },
            midi,
            input_is_silent: true,
            input: None,
        }
    }

    #[test]
    fn clip_notes_and_live_midi_reach_the_plugin_and_stop_ends_them() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let listener = Listener {
            desc: PluginDescriptor::new(PluginFormat::Vst3, "listener", "Listener"),
            heard: heard.clone(),
            active: false,
        };
        let note = |sample, on, note| ScheduledNoteEvent {
            sample,
            on,
            note,
            velocity: 100,
            channel: 0,
        };
        let notes: Arc<[ScheduledNoteEvent]> =
            Arc::from(vec![note(4, true, 60), note(40, false, 60)]);
        let mut node = PluginInstrumentNode::new(PluginNode::new(Box::new(listener)), notes)
            .midi_channel(Some(0));
        assert_eq!(node.channels(), NodeChannels::generator(2));
        node.prepare(SampleRate::HZ_48K, 16);
        let mut out = PlanarBuffer::new(2, 16);
        let silent = PlanarBuffer::new(0, 16);

        // A live key on channel 1 and one on channel 2 (filtered out).
        let mut live = MidiEventBuffer::with_capacity(4);
        for (frame, channel, n) in [(2, 0, 64), (3, 1, 65)] {
            live.push(MidiEvent {
                frame,
                message: MidiMessage::NoteOn {
                    channel: MidiChannel::new(channel).unwrap(),
                    note: n,
                    velocity: 90,
                },
            })
            .unwrap();
        }
        node.process(&block(0, true, &live), &silent, &mut out);
        assert_eq!(*heard.lock().unwrap(), [(2, true, 64), (4, true, 60)]);

        // Stopped mid-note: both held notes end at the top of the block.
        heard.lock().unwrap().clear();
        let none = MidiEventBuffer::with_capacity(0);
        node.process(&block(16, false, &none), &silent, &mut out);
        let mut ended = heard.lock().unwrap().clone();
        ended.sort();
        assert_eq!(ended, [(0, false, 60), (0, false, 64)]);
        heard.lock().unwrap().clear();
        node.process(&block(16, false, &none), &silent, &mut out);
        assert!(heard.lock().unwrap().is_empty(), "ended once");
    }
}
