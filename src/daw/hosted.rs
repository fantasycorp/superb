//! A [`Processor`] written in this program, hosted in a session the way a
//! plugin from disk is: as a track's instrument or an insert, with its
//! parameters, automation, state and undo, through
//! [`PluginInstance`]. `plugins::processor` registers a type here by its
//! `Info::id`; the session's loader finds it by that id
//! ([`PluginFormat::Processor`]).

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::audio::buffers::PlanarBuffer;
use crate::audio::graph::{ProcessContext, ProcessStatus};
use crate::audio::{Result, SampleRate, SuperbError};
use crate::daw::primitives::plugins::{
    AudioPortLayout, ParamInfo, PluginControl, PluginDescriptor, PluginFormat, PluginInstance,
    PluginParamId,
};
use crate::daw::primitives::session::PluginRef;
use crate::plugin::{sort_by_frame, Event, Kind, Param, Processor, Transport};

/// Makes a new processor of one registered type.
type Make = fn() -> Box<dyn Processor>;

/// Every registered processor type, by `Info::id`.
fn registry() -> &'static Mutex<HashMap<String, Make>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Make>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn make<P: Processor + Default + 'static>() -> Box<dyn Processor> {
    Box::new(P::default())
}

/// Registers `P` for this process and gives the reference a session stores
/// for it. Registering the same type again changes nothing.
pub(crate) fn register<P: Processor + Default + 'static>() -> PluginRef {
    let id = P::default().info().id.to_string();
    registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.clone(), make::<P>);
    PluginRef {
        format: PluginFormat::Processor,
        path: PathBuf::new(),
        id,
    }
}

/// A new instance of the processor registered as `id`.
pub(crate) fn load(id: &str) -> Result<Box<dyn PluginInstance>> {
    let made = registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(id)
        .copied()
        .ok_or_else(|| {
            SuperbError::Message(format!(
                "no processor {id} is registered in this program: call plugins::processor for it first"
            ))
        })?;
    Ok(Box::new(Hosted::new(made())))
}

/// Events a block can carry: parameter changes, then MIDI.
const EVENTS: usize = 1024;

/// What the control thread and the audio thread share: the parameter
/// values as the processor last had them, and values to load.
struct Shared {
    values: Box<[AtomicU32]>,
    load: Box<[AtomicU32]>,
    loading: AtomicBool,
    failed: AtomicBool,
}

/// A processor as a [`PluginInstance`].
pub(crate) struct Hosted {
    processor: Box<dyn Processor>,
    descriptor: PluginDescriptor,
    specs: &'static [Param],
    params: Vec<ParamInfo>,
    kind: Kind,
    active: bool,
    queued: Vec<Event>,
    events: Vec<Event>,
    shared: Arc<Shared>,
}

impl Hosted {
    fn new(processor: Box<dyn Processor>) -> Self {
        let info = processor.info();
        let specs = processor.params();
        let mut descriptor = PluginDescriptor::new(PluginFormat::Processor, info.id, info.name);
        descriptor.vendor = info.vendor.into();
        descriptor.version = info.version.into();
        descriptor.features = vec![
            match info.kind {
                Kind::Effect => "audio-effect",
                Kind::Instrument => "instrument",
                Kind::NoteEffect => "note-effect",
            }
            .into(),
            "stereo".into(),
        ];
        let params = specs
            .iter()
            .map(|p| ParamInfo {
                id: PluginParamId::new(p.host_id()),
                name: p.name.into(),
                module: String::new(),
                min: f64::from(p.min),
                max: f64::from(p.max),
                default: f64::from(p.default),
                automatable: true,
                stepped: p.is_stepped(),
                hidden: false,
                readonly: false,
                bypass: false,
            })
            .collect();
        let atomics = |v: &dyn Fn(usize) -> f32| -> Box<[AtomicU32]> {
            (0..specs.len())
                .map(|i| AtomicU32::new(v(i).to_bits()))
                .collect()
        };
        let shared = Arc::new(Shared {
            values: atomics(&|i| processor.param(i as u32).unwrap_or(specs[i].default)),
            load: atomics(&|i| specs[i].default),
            loading: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        Hosted {
            processor,
            descriptor,
            specs,
            params,
            kind: info.kind,
            active: false,
            queued: Vec::new(),
            events: Vec::new(),
            shared,
        }
    }

    /// The position in `PARAMS` of host id `id`.
    fn index(&self, id: u32) -> Result<usize> {
        index(self.specs, id)
    }

    fn mirror(&self) {
        for (i, value) in self.shared.values.iter().enumerate() {
            if let Some(v) = self.processor.param(i as u32) {
                value.store(v.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

fn index(specs: &[Param], id: u32) -> Result<usize> {
    specs
        .iter()
        .position(|p| p.host_id() == id)
        .ok_or(SuperbError::NotFound {
            kind: "parameter",
            id: u64::from(id),
        })
}

/// State: "SPH1", then per parameter its key's length (one byte), the
/// key, and its value (f32, little endian). By key, so a processor whose
/// parameters were reordered or added to still loads it.
fn save(specs: &[Param], value: impl Fn(usize) -> f32) -> Vec<u8> {
    let mut out = b"SPH1".to_vec();
    for (i, p) in specs.iter().enumerate() {
        let key = p.stable_key().as_bytes();
        out.push(key.len().min(255) as u8);
        out.extend_from_slice(&key[..key.len().min(255)]);
        out.extend_from_slice(&value(i).to_le_bytes());
    }
    out
}

fn parse(specs: &[Param], bytes: &[u8]) -> Result<Vec<(usize, f32)>> {
    let bad = || SuperbError::Message("not a Superb processor's state".into());
    let mut rest = bytes.strip_prefix(b"SPH1").ok_or_else(bad)?;
    let mut out = Vec::new();
    while let Some((&len, tail)) = rest.split_first() {
        let len = usize::from(len);
        if tail.len() < len + 4 {
            return Err(bad());
        }
        let key = &tail[..len];
        let value = f32::from_le_bytes(tail[len..len + 4].try_into().map_err(|_| bad())?);
        if let Some(i) = specs.iter().position(|p| p.stable_key().as_bytes() == key) {
            out.push((i, specs[i].clamp(value)));
        }
        rest = &tail[len + 4..];
    }
    Ok(out)
}

impl PluginInstance for Hosted {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.descriptor
    }

    fn ports(&self) -> AudioPortLayout {
        AudioPortLayout {
            inputs: if self.kind == Kind::Effect { 2 } else { 0 },
            // A note effect makes no sound, so a session has no place for it.
            outputs: if self.kind == Kind::NoteEffect { 0 } else { 2 },
        }
    }

    fn params(&self) -> &[ParamInfo] {
        &self.params
    }

    fn param_value(&self, id: u32) -> Result<f64> {
        let i = self.index(id)?;
        Ok(f64::from(
            self.processor
                .param(i as u32)
                .unwrap_or(self.specs[i].default),
        ))
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<()> {
        self.set_param_at(id, value, 0)
    }

    fn set_param_at(&mut self, id: u32, value: f64, frame: u32) -> Result<()> {
        let i = self.index(id)?;
        let value = self.specs[i].clamp(value as f32);
        if !self.active {
            self.processor.set_param(i as u32, value);
            self.shared.values[i].store(value.to_bits(), Ordering::Relaxed);
            return Ok(());
        }
        if self.queued.len() == self.queued.capacity() {
            return Err(SuperbError::CapacityExceeded {
                what: "parameter queue",
                capacity: self.queued.capacity(),
            });
        }
        self.queued.push(Event::Param {
            frame,
            id: i as u32,
            value,
        });
        Ok(())
    }

    fn activate(&mut self, sample_rate: SampleRate, max_frames: usize) -> Result<()> {
        self.processor
            .activate(sample_rate.hz() as f32, max_frames)?;
        self.queued = Vec::with_capacity(EVENTS / 2);
        self.events = Vec::with_capacity(EVENTS + self.specs.len());
        self.active = true;
        Ok(())
    }

    fn deactivate(&mut self) {
        self.active = false;
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn reset(&mut self) {
        self.processor.reset();
    }

    fn process(
        &mut self,
        ctx: &ProcessContext<'_>,
        input: &PlanarBuffer,
        output: &mut PlanarBuffer,
    ) -> ProcessStatus {
        let frames = ctx.frames;
        if frames == 0 || self.shared.failed.load(Ordering::Relaxed) {
            return ProcessStatus::Silent;
        }
        let last = frames as u32 - 1;
        self.events.clear();
        if self.shared.loading.swap(false, Ordering::Acquire) {
            for (i, value) in self.shared.load.iter().enumerate() {
                self.events.push(Event::Param {
                    frame: 0,
                    id: i as u32,
                    value: f32::from_bits(value.load(Ordering::Relaxed)),
                });
            }
        }
        for e in self.queued.drain(..) {
            if self.events.len() < self.events.capacity() {
                self.events.push(match e {
                    Event::Param { frame, id, value } => Event::Param {
                        frame: frame.min(last),
                        id,
                        value,
                    },
                    other => other,
                });
            }
        }
        for e in ctx.midi.iter() {
            let mut bytes = [0u8; 3];
            if e.message.to_bytes(&mut bytes) == 0 || self.events.len() == self.events.capacity() {
                continue;
            }
            if let Some(event) = Event::from_midi(e.frame.min(last), bytes[0], bytes[1], bytes[2]) {
                self.events.push(event);
            }
        }
        sort_by_frame(&mut self.events);
        let time = &ctx.time;
        self.processor.transport(Transport {
            playing: time.rolling,
            tempo: time.bpm,
            beat: time.beat_start.beats(),
            bar_start: time.bar_start.beats(),
            numerator: u32::from(time.signature.numerator()),
            denominator: u32::from(time.signature.denominator()),
            ..Transport::default()
        });

        let channels = output.channels();
        for ch in 0..channels {
            let out = &mut output.channel_mut(ch)[..frames];
            if self.kind == Kind::Effect && ch < input.channels() {
                out.copy_from_slice(&input.channel(ch)[..frames]);
            } else {
                out.fill(0.0);
            }
        }
        let processor = &mut self.processor;
        let events = &self.events;
        let mut planes = output.planes_mut();
        let ran = match (planes.next(), planes.next()) {
            (Some(l), Some(r)) => catch_unwind(AssertUnwindSafe(|| {
                processor.process(&mut [&mut l[..frames], &mut r[..frames]], events)
            })),
            (Some(mono), None) => catch_unwind(AssertUnwindSafe(|| {
                processor.process(&mut [&mut mono[..frames]], events)
            })),
            _ => Ok(()),
        };
        drop(planes);
        if ran.is_err() {
            // A bug in the processor: it stays silent from here on, and the
            // session keeps playing.
            self.shared.failed.store(true, Ordering::Relaxed);
            for ch in 0..channels {
                output.channel_mut(ch)[..frames].fill(0.0);
            }
            return ProcessStatus::Silent;
        }
        self.mirror();
        ProcessStatus::Normal
    }

    fn latency_frames(&self) -> usize {
        self.processor.latency() as usize
    }

    fn save_state(&mut self) -> Result<Vec<u8>> {
        let processor = &self.processor;
        let specs = self.specs;
        Ok(save(specs, |i| {
            processor.param(i as u32).unwrap_or(specs[i].default)
        }))
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<()> {
        for (i, value) in parse(self.specs, bytes)? {
            if self.active {
                self.set_param_at(self.specs[i].host_id(), f64::from(value), 0)?;
            } else {
                self.processor.set_param(i as u32, value);
            }
        }
        self.mirror();
        Ok(())
    }

    fn control(&self) -> Option<Box<dyn PluginControl>> {
        Some(Box::new(Control {
            specs: self.specs,
            shared: Arc::clone(&self.shared),
        }))
    }
}

/// The control thread's side of a hosted processor.
struct Control {
    specs: &'static [Param],
    shared: Arc<Shared>,
}

impl PluginControl for Control {
    fn param_value(&self, id: u32) -> Result<f64> {
        let i = index(self.specs, id)?;
        Ok(f64::from(f32::from_bits(
            self.shared.values[i].load(Ordering::Relaxed),
        )))
    }

    fn save_state(&self) -> Result<Vec<u8>> {
        Ok(save(self.specs, |i| {
            f32::from_bits(self.shared.values[i].load(Ordering::Relaxed))
        }))
    }

    fn load_state(&self, bytes: &[u8]) -> Result<()> {
        let parsed = parse(self.specs, bytes)?;
        for (i, slot) in self.shared.load.iter().enumerate() {
            let value = parsed.iter().find(|(at, _)| *at == i).map_or_else(
                || self.shared.values[i].load(Ordering::Relaxed),
                |(_, v)| v.to_bits(),
            );
            slot.store(value, Ordering::Relaxed);
        }
        self.shared.loading.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::daw::primitives::session::Effect as InsertEffect;
    use crate::plugin::{Compressor, DeEsser, Effect, Gate, Kind, Leveler, Limiter};

    /// The kit's built-ins are the insert chain's: same parameters, ranges
    /// and defaults, same sound.
    #[test]
    fn built_ins_match_the_inserts() {
        fn same<E: Effect>(effect: InsertEffect) {
            let names: Vec<_> = effect.params().iter().map(|p| p.name()).collect();
            let specs: Vec<_> = E::PARAMS.iter().map(|p| p.name).collect();
            assert_eq!(names.len(), specs.len(), "{effect:?}");
            for (spec, param) in E::PARAMS.iter().zip(effect.params()) {
                let (range, _) = param.range();
                assert_eq!(
                    (spec.min, spec.max),
                    (*range.start(), *range.end()),
                    "{effect:?} {param:?}"
                );
                assert!(
                    spec.name.eq_ignore_ascii_case(param.name()),
                    "{} / {}",
                    spec.name,
                    param.name()
                );
            }
            assert_eq!(E::info().kind, Kind::Effect);
        }
        same::<Compressor>(InsertEffect::Compressor);
        same::<Limiter>(InsertEffect::Limiter);
        same::<Gate>(InsertEffect::Gate);
        same::<DeEsser>(InsertEffect::DeEsser);
        same::<Leveler>(InsertEffect::Leveler);
    }
}
