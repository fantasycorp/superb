//! A [`Processor`] as a graph node: how an instrument plays on a track.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use crate::dsp::{Event, Param, Processor};
use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::graph::nodes::ScheduledNoteEvent;
use crate::primitives::graph::{Node, NodeChannels, ProcessContext, ProcessStatus};
use crate::primitives::midi::MidiMessage;
use crate::primitives::SampleRate;

/// Most events one block can carry; more are dropped (and counted).
const EVENT_CAPACITY: usize = 1_024;

/// The live parameters of an instrument in the mixer: one value per
/// parameter, read by its [`InstrumentNode`] at the start of each block.
/// The control side sets them ([`track::instrument_param`](crate::track::instrument_param)
/// does); the node hands every value to its processor as an
/// [`Event::Param`] at frame 0 of the next block after a change.
#[derive(Debug)]
pub struct InstrumentControls {
    params: &'static [Param],
    values: Box<[AtomicU32]>,
    changed: AtomicBool,
}

impl InstrumentControls {
    /// Controls for `processor`'s parameters, at its current values.
    pub fn new(processor: &dyn Processor) -> Self {
        let params = processor.params();
        let values = params
            .iter()
            .zip(0u32..)
            .map(|(p, id)| AtomicU32::new(processor.param(id).unwrap_or(p.default).to_bits()))
            .collect();
        Self {
            params,
            values,
            changed: AtomicBool::new(false),
        }
    }

    /// The parameters, as the processor declares them.
    pub fn params(&self) -> &'static [Param] {
        self.params
    }

    /// Parameter `id`'s current plain value.
    pub fn get(&self, id: u32) -> Option<f32> {
        let value = self.values.get(id as usize)?;
        Some(f32::from_bits(value.load(Ordering::Relaxed)))
    }

    /// Sets parameter `id` (clamped to its range), heard from the next
    /// block. False for an unknown id.
    pub fn set(&self, id: u32, value: f32) -> bool {
        let (Some(param), Some(cell)) =
            (self.params.get(id as usize), self.values.get(id as usize))
        else {
            return false;
        };
        cell.store(param.clamp(value).to_bits(), Ordering::Relaxed);
        self.changed.store(true, Ordering::Release);
        true
    }
}

/// Plays a [`Processor`] (an instrument) from a track's scheduled clip notes
/// and from live MIDI (`ctx.midi`, e.g. a keyboard while monitoring).
///
/// Clip notes are sample-absolute ([`ScheduledNoteEvent`], sorted), fired
/// while the transport rolls. When it stops, or the loop wraps, every
/// sounding note is let go, so the voices release instead of hanging. The
/// processor renders one plane, which is copied to every output channel.
///
/// ```
/// use std::sync::Arc;
/// use superb::dsp::{InstrumentNode, Subtractive};
/// use superb::primitives::graph::nodes::ScheduledNoteEvent;
/// use superb::primitives::graph::Node;
///
/// let notes: Arc<[ScheduledNoteEvent]> = Arc::from([
///     ScheduledNoteEvent { sample: 0, on: true, note: 57, velocity: 100, channel: 0 },
///     ScheduledNoteEvent { sample: 4_800, on: false, note: 57, velocity: 0, channel: 0 },
/// ]);
/// let node = InstrumentNode::new(Box::new(Subtractive::new()), notes, 2);
/// assert_eq!(node.channels().outputs, 2);
/// ```
pub struct InstrumentNode {
    processor: Box<dyn Processor>,
    notes: Arc<[ScheduledNoteEvent]>,
    channels: usize,
    only_channel: Option<u8>,
    events: Vec<Event>,
    scratch: Vec<f32>,
    was_rolling: bool,
    dropped: u64,
    sounding: bool,
    controls: Option<Arc<InstrumentControls>>,
}

impl InstrumentNode {
    /// An instrument playing `notes` (sorted by sample) into `channels`
    /// outputs.
    pub fn new(
        processor: Box<dyn Processor>,
        notes: Arc<[ScheduledNoteEvent]>,
        channels: usize,
    ) -> Self {
        Self {
            processor,
            notes,
            channels,
            only_channel: None,
            events: Vec::with_capacity(EVENT_CAPACITY),
            scratch: Vec::new(),
            was_rolling: false,
            dropped: 0,
            sounding: false,
            controls: None,
        }
    }

    /// Takes live MIDI only from `channel` (0..=15); `None` takes every
    /// channel.
    pub fn midi_channel(mut self, channel: Option<u8>) -> Self {
        self.only_channel = channel;
        self
    }

    /// Takes parameter changes from `controls` (made for this node's
    /// processor) at the start of each block.
    pub fn controls(mut self, controls: Arc<InstrumentControls>) -> Self {
        self.controls = Some(controls);
        self
    }

    /// Events dropped because a block held more than the node can carry.
    pub fn dropped_events(&self) -> u64 {
        self.dropped
    }

    fn push(&mut self, event: Event) {
        if self.events.len() < self.events.capacity() {
            self.events.push(event);
        } else {
            self.dropped += 1;
        }
    }

    fn scheduled(&self, index: usize, block_start: i64, frames: usize) -> Option<Event> {
        let e = self.notes.get(index)?;
        let frame = (e.sample - block_start).clamp(0, frames as i64 - 1).max(0) as u32;
        Some(if e.on {
            Event::NoteOn {
                frame,
                pitch: e.note,
                velocity: f32::from(e.velocity) / 127.0,
                channel: e.channel,
            }
        } else {
            Event::NoteOff {
                frame,
                pitch: e.note,
                channel: e.channel,
            }
        })
    }

    fn live(&self, message: &MidiMessage, frame: u32) -> Option<Event> {
        let (event, channel) = match *message {
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
            } => (
                Event::NoteOn {
                    frame,
                    pitch: note,
                    velocity: f32::from(velocity) / 127.0,
                    channel: channel.index(),
                },
                channel.index(),
            ),
            MidiMessage::NoteOff { channel, note, .. } => (
                Event::NoteOff {
                    frame,
                    pitch: note,
                    channel: channel.index(),
                },
                channel.index(),
            ),
            _ => return None,
        };
        match self.only_channel {
            Some(only) if only != channel => None,
            _ => Some(event),
        }
    }
}

impl Node for InstrumentNode {
    fn name(&self) -> &str {
        "instrument"
    }

    fn channels(&self) -> NodeChannels {
        NodeChannels::generator(self.channels)
    }

    fn prepare(&mut self, sample_rate: SampleRate, max_frames: usize) {
        self.scratch = vec![0.0; max_frames.max(1)];
        if let Err(e) = self
            .processor
            .activate(sample_rate.as_f64() as f32, max_frames)
        {
            log::warn!(
                "instrument {} did not activate: {e}",
                self.processor.info().name
            );
        }
    }

    fn reset(&mut self) {
        self.processor.reset();
        self.sounding = false;
    }

    fn process(
        &mut self,
        ctx: &ProcessContext<'_>,
        _input: &PlanarBuffer,
        output: &mut PlanarBuffer,
    ) -> ProcessStatus {
        let frames = ctx.frames.min(self.scratch.len());
        self.events.clear();
        let rolling = ctx.time.rolling;
        if (self.was_rolling && !rolling) || (rolling && ctx.time.wrapped) {
            self.push(Event::AllNotesOff { frame: 0 });
        }
        self.was_rolling = rolling;
        if let Some(controls) = self.controls.clone() {
            if controls.changed.swap(false, Ordering::Acquire) {
                for (id, value) in (0u32..).zip(controls.values.iter()) {
                    self.push(Event::Param {
                        frame: 0,
                        id,
                        value: f32::from_bits(value.load(Ordering::Relaxed)),
                    });
                }
            }
        }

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
        let mut live = ctx.midi.iter().peekable();
        loop {
            let next_note = if n < n_end {
                self.scheduled(n, block_start, frames)
            } else {
                None
            };
            let next_live = live.peek().map(|e| e.frame);
            match (next_note, next_live) {
                (None, None) => break,
                (Some(note), Some(frame)) if frame < note.frame() => {
                    let e = live.next().expect("peeked");
                    if let Some(ev) = self.live(&e.message, frame.min(frames as u32)) {
                        self.push(ev);
                    }
                }
                (Some(note), _) => {
                    self.push(note);
                    n += 1;
                }
                (None, Some(frame)) => {
                    let e = live.next().expect("peeked");
                    if let Some(ev) = self.live(&e.message, frame.min(frames as u32)) {
                        self.push(ev);
                    }
                }
            }
        }

        if self.events.is_empty() && !self.sounding {
            return ProcessStatus::Silent;
        }
        let scratch = &mut self.scratch[..frames];
        self.processor.process(&mut [&mut *scratch], &self.events);
        let any = scratch.iter().any(|s| *s != 0.0);
        self.sounding = any || !self.events.is_empty();
        for plane in output.planes_mut() {
            let n = plane.len().min(frames);
            plane[..n].copy_from_slice(&scratch[..n]);
        }
        if any {
            ProcessStatus::Normal
        } else {
            ProcessStatus::Silent
        }
    }
}
