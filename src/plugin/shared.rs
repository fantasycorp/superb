//! What every plugin wrapper (VST3, Audio Unit, CLAP) shares about one
//! instance: parameter values as atomics, the host's ids for them, the
//! saved-state format, presets, output peaks for an editor's meter, and the
//! guard that keeps a panicking processor from taking the host down.
//!
//! Internal to the wrappers; an editor reaches it through
//! [`EditorHost`](super::editor::EditorHost).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{Info, Param, Preset, Processor};

/// Saved state, version 1: values by position. Still read.
const STATE_V1: &[u8; 4] = b"SPB1";
/// Saved state, version 2: values by host id, so parameters may move.
const STATE_V2: &[u8; 4] = b"SPB2";
/// No preset chosen.
const NO_PRESET: u32 = u32::MAX;

/// Where a user's edit gesture goes: the host's automation recorder.
pub(crate) trait EditNotifier: Send + Sync {
    fn begin_edit(&self, id: u32);
    fn perform_edit(&self, id: u32, plain: f32, normalized: f64);
    fn end_edit(&self, id: u32);
    /// Many parameters changed at once (a preset): the host should read
    /// them all again. By default each is reported as an edit.
    fn rescan(&self, shared: &SharedParams) {
        for (index, param) in (0u32..).zip(shared.params) {
            if let Some(value) = shared.value(index) {
                self.begin_edit(index);
                self.perform_edit(index, value, f64::from(param.to_normalized(value)));
                self.end_edit(index);
            }
        }
    }
}

/// Parameter, revision, preset and meter state shared between a plugin's
/// audio thread, its host-facing controller, and any open editor.
pub(crate) struct SharedParams {
    pub info: Info,
    pub params: &'static [Param],
    pub presets: &'static [Preset],
    pub values: Box<[AtomicU32]>,
    /// `(host id, position)`, sorted by host id.
    by_host_id: Box<[(u32, u32)]>,
    /// Values changed outside the audio thread: hand them all over.
    pub stale: AtomicBool,
    pub revision: AtomicU64,
    pub peaks: [AtomicU32; 2],
    pub meter_names: &'static [&'static str],
    /// The plugin's own meters, as of its last block.
    pub meters: Box<[AtomicU32]>,
    /// Blocks run, wrapping.
    pub blocks: AtomicU32,
    /// The processor panicked; it stays silent until reactivated.
    pub panicked: AtomicBool,
    preset: AtomicU32,
    pub(crate) notifier: Mutex<Option<Arc<dyn EditNotifier>>>,
}

impl SharedParams {
    pub fn new(info: Info, params: &'static [Param], presets: &'static [Preset]) -> Self {
        let values = params
            .iter()
            .map(|p| AtomicU32::new(p.default.to_bits()))
            .collect();
        let mut by_host_id: Vec<(u32, u32)> = (0u32..)
            .zip(params)
            .map(|(i, p)| (p.host_id(), i))
            .collect();
        by_host_id.sort_unstable();
        Self {
            info,
            params,
            presets,
            values,
            by_host_id: by_host_id.into_boxed_slice(),
            stale: AtomicBool::new(true),
            revision: AtomicU64::new(0),
            peaks: [
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
            ],
            meter_names: &[],
            meters: Box::default(),
            blocks: AtomicU32::new(0),
            panicked: AtomicBool::new(false),
            preset: AtomicU32::new(NO_PRESET),
            notifier: Mutex::new(None),
        }
    }

    /// With room for the plugin's own meters.
    pub fn with_meters(mut self, names: &'static [&'static str]) -> Self {
        self.meter_names = names;
        self.meters = names.iter().map(|_| AtomicU32::new(0)).collect();
        self
    }

    /// Reads the processor's meters for an editor, after a block. No
    /// allocation. A processor that panicked reads 0.
    pub fn publish(&self, processor: &impl Processor) {
        for (index, cell) in self.meters.iter().enumerate() {
            let value = self.guard(0.0, || processor.meter(index));
            let value = if value.is_finite() { value } else { 0.0 };
            cell.store(value.to_bits(), Ordering::Relaxed);
        }
        self.blocks.fetch_add(1, Ordering::Relaxed);
    }

    /// Every meter at 0: the plugin is bypassed.
    #[cfg(all(feature = "au-export", target_os = "macos"))]
    pub fn clear_meters(&self) {
        for cell in self.meters.iter() {
            cell.store(0, Ordering::Relaxed);
        }
    }

    pub fn set_notifier(&self, notifier: Option<Arc<dyn EditNotifier>>) {
        if let Ok(mut slot) = self.notifier.lock() {
            *slot = notifier;
        }
    }

    pub fn notifier(&self) -> Option<Arc<dyn EditNotifier>> {
        self.notifier.lock().ok().and_then(|g| g.clone())
    }

    /// The parameter at position `index`.
    pub fn param(&self, index: u32) -> Option<&'static Param> {
        self.params.get(index as usize)
    }

    /// The position of the parameter hosts call `host_id`. No allocation.
    pub fn index_of(&self, host_id: u32) -> Option<u32> {
        self.by_host_id
            .binary_search_by_key(&host_id, |&(h, _)| h)
            .ok()
            .map(|at| self.by_host_id[at].1)
    }

    pub fn value(&self, index: u32) -> Option<f32> {
        self.values
            .get(index as usize)
            .map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
    }

    pub fn store(&self, index: u32, plain: f32) {
        if let (Some(param), Some(cell)) = (self.param(index), self.values.get(index as usize)) {
            let bits = param.clamp(plain).to_bits();
            if cell.swap(bits, Ordering::Relaxed) != bits {
                self.revision.fetch_add(1, Ordering::Release);
            }
        }
    }

    pub fn record_peak(&self, ch: usize, peak: f32) {
        let Some(cell) = self.peaks.get(ch) else {
            return;
        };
        let mut cur = cell.load(Ordering::Relaxed);
        while peak > f32::from_bits(cur) {
            match cell.compare_exchange_weak(
                cur,
                peak.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
    }

    /// The preset last chosen, if any.
    pub fn preset(&self) -> Option<usize> {
        match self.preset.load(Ordering::Relaxed) {
            NO_PRESET => None,
            i => Some(i as usize),
        }
    }

    /// Sets every parameter from preset `index`; false when there is none.
    pub fn load_preset(&self, index: usize) -> bool {
        let Some(preset) = self.presets.get(index) else {
            return false;
        };
        for (i, value) in (0u32..).zip(preset.values(self.params)) {
            self.store(i, value);
        }
        self.preset.store(index as u32, Ordering::Relaxed);
        self.stale.store(true, Ordering::Release);
        self.revision.fetch_add(1, Ordering::Release);
        true
    }

    /// The parameter values as bytes: `SPB2`, a count, then `(host id,
    /// value)` pairs, little-endian.
    pub fn state_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 + self.params.len() * 8);
        bytes.extend_from_slice(STATE_V2);
        bytes.extend_from_slice(&(self.params.len() as u32).to_le_bytes());
        for (index, param) in (0u32..).zip(self.params) {
            bytes.extend_from_slice(&param.host_id().to_le_bytes());
            bytes.extend_from_slice(&self.value(index).unwrap_or(param.default).to_le_bytes());
        }
        bytes
    }

    /// Loads [`state_bytes`](Self::state_bytes) (or the older by-position
    /// format). A parameter the state does not name, one added since it
    /// was saved, goes to its default; one the state names but the plugin
    /// no longer has is skipped. False when the bytes are not a state.
    pub fn load_state_bytes(&self, bytes: &[u8]) -> bool {
        let word = |at: usize| -> Option<[u8; 4]> { bytes.get(at..at + 4)?.try_into().ok() };
        let by_host_id = match bytes.get(..4) {
            Some(m) if m == STATE_V2 => true,
            Some(m) if m == STATE_V1 => false,
            _ => return false,
        };
        let Some(count) = word(4).map(u32::from_le_bytes) else {
            return false;
        };
        let mut pairs = Vec::with_capacity(count as usize);
        for i in 0..count as usize {
            let at = 8 + i * 8;
            let (Some(id), Some(value)) = (word(at), word(at + 4)) else {
                return false;
            };
            pairs.push((u32::from_le_bytes(id), f32::from_le_bytes(value)));
        }
        for (index, param) in (0u32..).zip(self.params) {
            self.store(index, param.default);
        }
        for (id, value) in pairs {
            let index = if by_host_id {
                self.index_of(id)
            } else {
                Some(id)
            };
            if let Some(index) = index {
                self.store(index, value);
            }
        }
        self.preset.store(NO_PRESET, Ordering::Relaxed);
        self.stale.store(true, Ordering::Release);
        true
    }

    /// Runs `f`, a call into the plugin author's code. If it panics, the
    /// instance is marked broken, so the wrappers keep it silent instead of
    /// unwinding into (and aborting) the host, and `fallback` is returned.
    /// A broken instance runs nothing until [`revive`](Self::revive).
    ///
    /// This only works with unwinding panics: a plugin built with
    /// `panic = "abort"` still takes its host down.
    pub fn guard<T>(&self, fallback: T, f: impl FnOnce() -> T) -> T {
        if self.panicked.load(Ordering::Relaxed) {
            return fallback;
        }
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(value) => value,
            Err(_) => {
                self.panicked.store(true, Ordering::Relaxed);
                log::error!(
                    "superb: {} panicked; it is silent until the host reactivates it",
                    self.info.name
                );
                fallback
            }
        }
    }

    /// Lets a broken instance run again (the host reactivated it).
    pub fn revive(&self) {
        self.panicked.store(false, Ordering::Relaxed);
    }
}

/// Peak absolute sample value in a slice.
pub(crate) fn peak_of(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Kind;

    const OLD: &[Param] = &[
        Param::hz("Cutoff", 1_000.0).id("cutoff"),
        Param::ms("Release", 100.0).id("release"),
    ];
    const NEW: &[Param] = &[
        Param::toggle("Sync", false).id("sync"),
        Param::ms("Release Time", 100.0).id("release"),
        Param::hz("Cutoff", 1_000.0).id("cutoff"),
    ];
    const PRESETS: &[Preset] = &[Preset::new("Dark", &[("cutoff", 200.0)])];

    fn info() -> Info {
        Info::instrument("T", "dev.superb.test").kind(Kind::Instrument)
    }

    #[test]
    fn state_survives_reordered_and_added_parameters() {
        let old = SharedParams::new(info(), OLD, &[]);
        old.store(0, 400.0);
        old.store(1, 50.0);
        let saved = old.state_bytes();
        let new = SharedParams::new(info(), NEW, &[]);
        new.store(0, 1.0);
        assert!(new.load_state_bytes(&saved));
        assert_eq!(new.value(0), Some(0.0), "added since: back to its default");
        assert_eq!(new.value(1), Some(50.0));
        assert_eq!(new.value(2), Some(400.0));
        assert!(!new.load_state_bytes(b"nope"));
    }

    #[test]
    fn the_old_by_position_format_still_loads() {
        let mut v1 = b"SPB1".to_vec();
        v1.extend_from_slice(&1u32.to_le_bytes());
        v1.extend_from_slice(&1u32.to_le_bytes());
        v1.extend_from_slice(&75.0f32.to_le_bytes());
        let shared = SharedParams::new(info(), OLD, &[]);
        assert!(shared.load_state_bytes(&v1));
        assert_eq!(shared.value(1), Some(75.0));
    }

    #[test]
    fn host_ids_map_back_to_positions() {
        let shared = SharedParams::new(info(), NEW, PRESETS);
        for i in 0..3 {
            assert_eq!(shared.index_of(shared.param(i).unwrap().host_id()), Some(i));
        }
        assert_eq!(shared.index_of(12345), None);
        assert!(shared.load_preset(0));
        assert_eq!(shared.value(2), Some(200.0));
        assert_eq!(shared.preset(), Some(0));
        assert!(!shared.load_preset(1));
    }

    #[test]
    fn a_panic_is_caught_and_silences_the_instance() {
        let shared = SharedParams::new(info(), OLD, &[]);
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let out = shared.guard(0, || -> i32 { panic!("bug in the plugin") });
        std::panic::set_hook(hook);
        assert_eq!(out, 0);
        assert_eq!(shared.guard(0, || 7), 0, "stays silent");
        shared.revive();
        assert_eq!(shared.guard(0, || 7), 7);
    }
}
