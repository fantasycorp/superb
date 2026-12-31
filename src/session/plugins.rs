//! The plugins of an open session: loading them, placing them in the
//! mixer, and keeping each instance across rebuilds.
//!
//! The memory holds a plugin insert as a reference, parameter values and
//! saved bytes (`Insert` with `Effect::Plugin`). This module holds what
//! cannot be saved: the loaded instance. An instance is made once, by the
//! session's [`PluginLoader`], and then lives in the running mixer. Each
//! rebuild puts a node in the new mixer that takes the instance over from
//! the old one at the swap (`PluginNode::adopting`), so its state and its
//! tails carry on. What the control side keeps is a [`LoadedPlugin`]: the
//! description, the parameters, the handle that reads values and saves
//! state while the instance processes, and the queue on which the instance
//! reports what it changed itself.

use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::primitives::plugins::{
    AudioPortLayout, HostedEditor, ParamChange, ParamInfo, PluginChange, PluginControl,
    PluginDescriptor, PluginFormat, PluginInstance, PluginNode,
};
use crate::primitives::realtime::spsc::Consumer;
use crate::primitives::session::{commands, Effect, Insert, Instrument, PluginRef, Track};
use crate::primitives::{InsertId, Result, SuperbError, TrackId};
use crate::session::warnings::{Warning, Warnings};
use crate::session::{MixerHandles, Session};

/// Turns a plugin reference into a loaded instance. A session starts with
/// [`default_loader`]; replace [`Session::plugin_loader`] to host a format
/// of your own or to load from somewhere else.
pub type PluginLoader = Box<dyn FnMut(&PluginRef) -> Result<Box<dyn PluginInstance>> + Send>;

/// The loader a session starts with: CLAP bundles from their path (feature
/// `clap`), VST3 bundles by class id (feature `vst3`) and processors
/// registered with [`plugin::processor`](crate::plugin::processor) by id. A
/// format whose feature is off is refused.
pub fn default_loader() -> PluginLoader {
    Box::new(|plugin: &PluginRef| match plugin.format {
        #[cfg(feature = "clap")]
        PluginFormat::Clap => {
            let bundle = crate::primitives::plugins::clap::ClapBundle::load(&plugin.path)?;
            Ok(Box::new(bundle.instantiate(&plugin.id)?) as Box<dyn PluginInstance>)
        }
        #[cfg(not(feature = "clap"))]
        PluginFormat::Clap => Err(SuperbError::Unsupported(
            "CLAP hosting is disabled (feature `clap`)".into(),
        )),
        #[cfg(feature = "vst3")]
        PluginFormat::Vst3 => {
            crate::primitives::plugins::vst3::load_class(&plugin.path, &plugin.id)
        }
        #[cfg(not(feature = "vst3"))]
        PluginFormat::Vst3 => Err(crate::primitives::plugins::vst3::unsupported()),
        PluginFormat::Processor => crate::dsp::hosted::load(&plugin.id),
    })
}

/// A plugin insert as the session holds it: loaded, or the reason it is not.
#[derive(Debug)]
pub enum PluginSlot {
    /// The plugin is loaded and placed at every rebuild.
    Loaded(Box<LoadedPlugin>),
    /// The plugin could not be loaded. Its insert stays in the memory, is
    /// saved as it was, and is left out of the mixer; it is not tried again
    /// until the session is opened again.
    Missing(SuperbError),
}

/// The control side of one loaded plugin.
pub struct LoadedPlugin {
    /// What the plugin says it is.
    pub descriptor: PluginDescriptor,
    /// Its parameters, in the plugin's order.
    pub params: Vec<ParamInfo>,
    ports: AudioPortLayout,
    /// The instance's latency after it was last prepared.
    latency: Arc<AtomicUsize>,
    /// Reads values and saves state while the instance processes.
    control: Option<Box<dyn PluginControl>>,
    /// The instance, until a rebuild places it in the mixer.
    waiting: Option<Box<dyn PluginInstance>>,
    /// The parameter values the instance has been given, to tell what a
    /// rebuild after an undo has to send again.
    sent: Vec<(u32, f64)>,
    /// Whether the rebuild in progress has placed it.
    placed: bool,
    /// Where the instance reports what it changed itself; there from the
    /// first time it is placed, for as long as it lives.
    changes: Option<Consumer<PluginChange>>,
    /// What it has reported that `plugin::changes` has not handed out yet.
    heard: Vec<PluginChange>,
}

impl core::fmt::Debug for LoadedPlugin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LoadedPlugin")
            .field("id", &self.descriptor.id)
            .field("params", &self.params.len())
            .field("in_mixer", &self.waiting.is_none())
            .finish()
    }
}

impl LoadedPlugin {
    /// Whether this loaded plugin provides a native editor view.
    pub fn has_editor(&self) -> bool {
        if let Some(c) = &self.control {
            return c.has_editor();
        }
        self.waiting.as_ref().is_some_and(|w| w.has_editor())
    }

    /// Creates a native editor view for this loaded plugin.
    pub fn create_editor(&self) -> Result<Box<dyn HostedEditor>> {
        if let Some(c) = &self.control {
            return c.create_editor();
        }
        if let Some(w) = &self.waiting {
            return w.create_editor();
        }
        Err(SuperbError::InvalidState {
            why: "plugin instance is not available",
        })
    }

    /// The value a parameter has right now, read from the plugin.
    pub fn value(&self, param: u32) -> Result<f64> {
        match (&self.waiting, &self.control) {
            (Some(instance), _) => instance.param_value(param),
            (None, Some(control)) => control.param_value(param),
            (None, None) => Err(SuperbError::Unsupported(format!(
                "{} gives no way to read a parameter while it runs",
                self.descriptor.name
            ))),
        }
    }

    /// The plugin's state as bytes, taken now.
    fn state(&mut self) -> Result<Vec<u8>> {
        match (&mut self.waiting, &self.control) {
            (Some(instance), _) => instance.save_state(),
            (None, Some(control)) => control.save_state(),
            (None, None) => Err(SuperbError::Unsupported(format!(
                "{} gives no way to save its state while it runs",
                self.descriptor.name
            ))),
        }
    }
}

/// Where a plugin sits, which decides the channels it must have.
#[derive(Clone, Copy)]
enum Role {
    /// An insert: as many inputs and outputs as the session has channels.
    Insert,
    /// A track's instrument: as many outputs as the session has channels;
    /// any inputs it has get silence.
    Instrument,
}

/// Loads a plugin and brings it to where the memory left it: the saved
/// bytes first, then the stored parameter values. A refused state is
/// handed to `refused` and the plugin starts from its defaults.
fn load_plugin(
    loader: &mut PluginLoader,
    plugin: &PluginRef,
    preset: &[u8],
    params: &[(u32, f64)],
    role: Role,
    channels: usize,
    refused: &mut dyn FnMut(SuperbError),
) -> Result<LoadedPlugin> {
    let mut instance = loader(plugin)?;
    let ports = instance.ports();
    let fits = match role {
        Role::Insert => ports.inputs == channels && ports.outputs == channels,
        Role::Instrument => ports.outputs == channels,
    };
    if !fits {
        let needs = match role {
            _ if instance.descriptor().is_note_effect() => {
                "it is a note effect, and a session does not take a plugin's notes yet".into()
            }
            Role::Insert => format!("an insert needs {channels} of each"),
            Role::Instrument => format!("an instrument needs {channels} outputs"),
        };
        return Err(SuperbError::Unsupported(format!(
            "{} has {} input and {} output channels; {needs}",
            instance.descriptor().name,
            ports.inputs,
            ports.outputs
        )));
    }
    if !preset.is_empty() {
        if let Err(error) = instance.load_state(preset) {
            log::warn!(
                "{}: its saved state was refused ({error}); it starts from its defaults",
                instance.descriptor().name
            );
            refused(error);
        }
    }
    for (param, value) in params {
        let _ = instance.set_param(*param, *value);
    }
    Ok(LoadedPlugin {
        descriptor: instance.descriptor().clone(),
        params: instance.params().to_vec(),
        ports,
        latency: Arc::new(AtomicUsize::new(instance.latency_frames())),
        control: instance.control(),
        sent: params.to_vec(),
        waiting: Some(instance),
        placed: false,
        changes: None,
        heard: Vec::new(),
    })
}

/// Loads the plugin an insert names, as the memory left it.
fn load(
    loader: &mut PluginLoader,
    insert: &Insert,
    channels: usize,
    warnings: &mut Warnings,
) -> Result<LoadedPlugin> {
    let Effect::Plugin(plugin) = &insert.effect else {
        return Err(SuperbError::InvalidArgument {
            what: "the insert is not a plugin",
        });
    };
    let id = insert.id();
    load_plugin(
        loader,
        plugin,
        &insert.preset,
        &insert.state.params,
        Role::Insert,
        channels,
        &mut |error| warnings.push(Warning::PluginStateRefused { insert: id, error }),
    )
}

/// Makes sure the session holds a slot for a plugin insert, loading the
/// plugin if this is the first time it is asked for.
pub(crate) fn ensure(
    plugins: &mut Vec<(InsertId, PluginSlot)>,
    loader: &mut PluginLoader,
    insert: &Insert,
    channels: usize,
    warnings: &mut Warnings,
) -> usize {
    if let Some(at) = plugins.iter().position(|(id, _)| *id == insert.id()) {
        return at;
    }
    let slot = match load(loader, insert, channels, warnings) {
        Ok(loaded) => PluginSlot::Loaded(Box::new(loaded)),
        Err(error) => {
            log::warn!("a plugin insert is left out of the mixer: {error}");
            warnings.push(Warning::PluginMissing {
                insert: insert.id(),
                error: error.clone(),
            });
            PluginSlot::Missing(error)
        }
    };
    plugins.push((insert.id(), slot));
    plugins.len() - 1
}

/// Loads a plugin for an insert that is about to be added, so a plugin
/// that cannot be loaded is refused there and then.
pub(crate) fn load_new(session: &mut Session, insert: &Insert) -> Result<()> {
    let loaded = load(
        &mut session.plugin_loader,
        insert,
        session.channels,
        &mut session.warnings,
    )?;
    session
        .plugins
        .push((insert.id(), PluginSlot::Loaded(Box::new(loaded))));
    Ok(())
}

/// The node for a plugin insert in the mixer being built: one that owns
/// the instance the first time, and afterwards one that takes the instance
/// over from the running mixer at the swap. `None` for a plugin that is
/// missing.
pub(crate) fn place(
    plugins: &mut Vec<(InsertId, PluginSlot)>,
    loader: &mut PluginLoader,
    insert: &Insert,
    channels: usize,
    warnings: &mut Warnings,
) -> Option<PluginNode> {
    let at = ensure(plugins, loader, insert, channels, warnings);
    let PluginSlot::Loaded(plugin) = &mut plugins[at].1 else {
        return None;
    };
    plugin.placed = true;
    let key = insert.id().raw();
    let node = match plugin.waiting.take() {
        Some(instance) => {
            let mut node = PluginNode::new(instance).carried_as(key);
            plugin.latency = node.latency_handle();
            plugin.changes = node.take_change_receiver();
            node
        }
        None => PluginNode::adopting(
            key,
            plugin.descriptor.name.clone(),
            plugin.ports,
            plugin.latency.load(Ordering::Relaxed),
        ),
    };
    node.bypass_handle()
        .store(insert.state.bypass, Ordering::Relaxed);
    Some(node)
}

/// The node for a plugin insert in a mixer built beside the running one (a
/// bounce): a second instance of the plugin, brought to the state the
/// running one has now. `None` for a plugin that is missing or cannot be
/// loaded twice.
pub(crate) fn place_copy(
    plugins: &mut Vec<(InsertId, PluginSlot)>,
    loader: &mut PluginLoader,
    insert: &Insert,
    channels: usize,
    warnings: &mut Warnings,
) -> Option<PluginNode> {
    let Effect::Plugin(plugin) = &insert.effect else {
        return None;
    };
    let at = ensure(plugins, loader, insert, channels, warnings);
    let PluginSlot::Loaded(running) = &mut plugins[at].1 else {
        return None;
    };
    let state = running.state().unwrap_or_else(|_| insert.preset.clone());
    let mut copy = match loader(plugin) {
        Ok(copy) => copy,
        Err(error) => {
            log::warn!(
                "{} is left out of the bounce: {error}",
                running.descriptor.name
            );
            warnings.push(Warning::PluginLeftOutOfBounce {
                insert: insert.id(),
                error,
            });
            return None;
        }
    };
    if !state.is_empty() {
        let _ = copy.load_state(&state);
    }
    for (param, value) in &insert.state.params {
        let _ = copy.set_param(*param, *value);
    }
    let node = PluginNode::new(copy);
    node.bypass_handle()
        .store(insert.state.bypass, Ordering::Relaxed);
    Some(node)
}

/// Before a build: nothing is placed yet.
pub(crate) fn begin_build(session: &mut Session) {
    let instruments = session.instrument_plugins.iter_mut().map(|s| &mut s.slot);
    for slot in session
        .plugins
        .iter_mut()
        .map(|(_, s)| s)
        .chain(instruments)
    {
        if let PluginSlot::Loaded(plugin) = slot {
            plugin.placed = false;
        }
    }
}

/// After a build, before the new mixer is published: sends each placed
/// plugin the parameter values the memory holds that it has not been given
/// (an undo took a value back, a redo brought one), and lets go of every
/// plugin the build did not place (its insert was removed, its track
/// archived), keeping its state in the memory first so it comes back as it
/// was.
pub(crate) fn finish_build(session: &mut Session, handles: &mut MixerHandles) {
    for (id, slot) in &mut session.plugins {
        let PluginSlot::Loaded(plugin) = slot else {
            continue;
        };
        let Ok(insert) = session.memory.insert(*id) else {
            continue;
        };
        if !plugin.placed {
            continue;
        }
        let Some(live) = handles.plugin_mut(*id) else {
            continue;
        };
        send_diff(plugin, &insert.state.params, &mut live.params);
    }
    finish_instruments(session, handles);
    let mut at = 0;
    while at < session.plugins.len() {
        let (id, slot) = &mut session.plugins[at];
        let gone = match slot {
            PluginSlot::Loaded(plugin) if !plugin.placed => {
                if let (Ok(state), Ok(insert)) = (plugin.state(), session.memory.insert_mut(*id)) {
                    insert.preset = state;
                }
                true
            }
            PluginSlot::Loaded(_) => false,
            PluginSlot::Missing(_) => session.memory.insert(*id).is_err(),
        };
        if gone {
            session.plugins.remove(at);
        } else {
            at += 1;
        }
    }
}

/// Writes every loaded plugin's state into its insert in the memory, so
/// the memory can be saved, or an insert removed and brought back, with
/// the plugin as it is now. A plugin that cannot save keeps what the
/// memory had.
pub(crate) fn store_state(session: &mut Session, only: Option<InsertId>) {
    for (id, slot) in &mut session.plugins {
        if only.is_some_and(|only| only != *id) {
            continue;
        }
        let PluginSlot::Loaded(plugin) = slot else {
            continue;
        };
        if let (Ok(state), Ok(insert)) = (plugin.state(), session.memory.insert_mut(*id)) {
            insert.preset = state;
        }
    }
}

/// Takes in what every plugin has reported changing itself: each value
/// goes into the memory as an edit, as if `plugin::param` had set it (so
/// it is saved, and undo sends the old value back), and every change is
/// kept for `plugin::changes` to hand out.
pub(crate) fn hear(session: &mut Session) {
    hear_instruments(session);
    // The last value of each parameter is the one that stands.
    let mut moved: Vec<(InsertId, u32, f64)> = Vec::new();
    for (id, slot) in &mut session.plugins {
        let PluginSlot::Loaded(plugin) = slot else {
            continue;
        };
        let Some(changes) = plugin.changes.as_mut() else {
            continue;
        };
        while let Some(change) = changes.pop() {
            if let PluginChange::Value { id: param, value } = change {
                let param = param.raw();
                match moved.iter_mut().find(|(i, p, _)| i == id && *p == param) {
                    Some(entry) => entry.2 = value,
                    None => moved.push((*id, param, value)),
                }
            }
            plugin.heard.push(change);
        }
        // Nobody is asking: keep the newest.
        let extra = plugin
            .heard
            .len()
            .saturating_sub(PluginNode::CHANGE_QUEUE_CAPACITY);
        plugin.heard.drain(..extra);
    }
    for (insert, param, value) in moved {
        let edit = commands::set_insert_param(insert, param, value);
        if crate::session::edit(session, edit).is_ok() {
            // The plugin has the value already: nothing to send it.
            note_sent(session, insert, param, value);
        }
    }
}

/// What a plugin has reported changing itself since this was last asked.
pub(crate) fn take_heard(session: &mut Session, insert: InsertId) -> Result<Vec<PluginChange>> {
    match session.plugins.iter_mut().find(|(id, _)| *id == insert) {
        Some((_, PluginSlot::Loaded(plugin))) => Ok(std::mem::take(&mut plugin.heard)),
        Some((_, PluginSlot::Missing(error))) => Err(error.clone()),
        None => Err(SuperbError::NotFound {
            kind: "loaded plugin",
            id: insert.raw(),
        }),
    }
}

/// A loaded plugin, by its insert.
pub(crate) fn loaded(session: &Session, insert: InsertId) -> Result<&LoadedPlugin> {
    match session.plugins.iter().find(|(id, _)| *id == insert) {
        Some((_, PluginSlot::Loaded(plugin))) => Ok(plugin),
        Some((_, PluginSlot::Missing(error))) => Err(error.clone()),
        None => Err(SuperbError::NotFound {
            kind: "loaded plugin",
            id: insert.raw(),
        }),
    }
}

/// Notes a parameter value as given to the plugin.
pub(crate) fn note_sent(session: &mut Session, insert: InsertId, param: u32, value: f64) {
    if let Some((_, PluginSlot::Loaded(plugin))) =
        session.plugins.iter_mut().find(|(id, _)| *id == insert)
    {
        match plugin.sent.iter_mut().find(|(p, _)| *p == param) {
            Some(entry) => entry.1 = value,
            None => plugin.sent.push((param, value)),
        }
    }
}

/// A track's plugin instrument as the session holds it: which plugin, and
/// the instance (or why there is none).
#[derive(Debug)]
pub struct InstrumentSlot {
    /// The MIDI track it plays on.
    pub track: TrackId,
    /// The plugin the slot was loaded for; a track whose instrument is now
    /// another plugin gets a new slot.
    pub plugin: PluginRef,
    /// Loaded, or the reason it is not.
    pub slot: PluginSlot,
}

/// The carry key of a track's plugin instrument: apart from every insert's
/// (an insert's key is its id, which never has the top bit set).
pub(crate) fn instrument_key(track: TrackId) -> u64 {
    (1 << 63) | track.raw()
}

/// The plugin a track plays through, if it has a plugin instrument.
pub(crate) fn plugin_instrument(track: &Track) -> Option<&PluginRef> {
    match track.instrument() {
        Some(Instrument::Plugin(plugin)) => Some(plugin),
        _ => None,
    }
}

fn load_instrument(
    loader: &mut PluginLoader,
    track: &Track,
    plugin: &PluginRef,
    channels: usize,
    warnings: &mut Warnings,
) -> Result<LoadedPlugin> {
    let id = track.id();
    load_plugin(
        loader,
        plugin,
        track.instrument_preset(),
        track.instrument_params(),
        Role::Instrument,
        channels,
        &mut |error| warnings.push(Warning::InstrumentStateRefused { track: id, error }),
    )
}

/// Makes sure the session holds a slot for a track's plugin instrument,
/// loading the plugin the first time (or when the track's instrument is
/// now another plugin). `None` for a track without a plugin instrument.
pub(crate) fn ensure_instrument(
    slots: &mut Vec<InstrumentSlot>,
    loader: &mut PluginLoader,
    track: &Track,
    channels: usize,
    warnings: &mut Warnings,
) -> Option<usize> {
    let plugin = plugin_instrument(track)?;
    if let Some(at) = slots.iter().position(|s| s.track == track.id()) {
        if slots[at].plugin == *plugin {
            return Some(at);
        }
        slots.remove(at);
    }
    let slot = match load_instrument(loader, track, plugin, channels, warnings) {
        Ok(loaded) => PluginSlot::Loaded(Box::new(loaded)),
        Err(error) => {
            log::warn!("a plugin instrument is left out of the mixer: {error}");
            warnings.push(Warning::InstrumentMissing {
                track: track.id(),
                error: error.clone(),
            });
            PluginSlot::Missing(error)
        }
    };
    slots.push(InstrumentSlot {
        track: track.id(),
        plugin: plugin.clone(),
        slot,
    });
    Some(slots.len() - 1)
}

/// Loads `plugin` for a track that is about to take it as its instrument,
/// from its defaults, so a plugin that cannot be loaded (or has the wrong
/// outputs) is refused there and then.
pub(crate) fn load_new_instrument(
    session: &mut Session,
    track: TrackId,
    plugin: &PluginRef,
) -> Result<()> {
    let loaded = load_plugin(
        &mut session.plugin_loader,
        plugin,
        &[],
        &[],
        Role::Instrument,
        session.channels,
        &mut |_| {},
    )?;
    if loaded.descriptor.is_audio_effect() && !loaded.descriptor.is_instrument() {
        return Err(SuperbError::InvalidArgument {
            what: "an effect plugin is not an instrument: add it with insert::add",
        });
    }
    session.instrument_plugins.retain(|s| s.track != track);
    session.instrument_plugins.push(InstrumentSlot {
        track,
        plugin: plugin.clone(),
        slot: PluginSlot::Loaded(Box::new(loaded)),
    });
    Ok(())
}

/// The node for a track's plugin instrument in the mixer being built (see
/// [`place`]). `None` for a track without one, or whose plugin is missing.
pub(crate) fn place_instrument(
    slots: &mut Vec<InstrumentSlot>,
    loader: &mut PluginLoader,
    track: &Track,
    channels: usize,
    warnings: &mut Warnings,
) -> Option<PluginNode> {
    let at = ensure_instrument(slots, loader, track, channels, warnings)?;
    let PluginSlot::Loaded(plugin) = &mut slots[at].slot else {
        return None;
    };
    plugin.placed = true;
    let key = instrument_key(track.id());
    Some(match plugin.waiting.take() {
        Some(instance) => {
            let mut node = PluginNode::new(instance).carried_as(key);
            plugin.latency = node.latency_handle();
            plugin.changes = node.take_change_receiver();
            node
        }
        None => PluginNode::adopting(
            key,
            plugin.descriptor.name.clone(),
            plugin.ports,
            plugin.latency.load(Ordering::Relaxed),
        ),
    })
}

/// A second instance of a track's plugin instrument for a mixer built
/// beside the running one (a bounce), at the running one's state.
pub(crate) fn place_instrument_copy(
    slots: &mut Vec<InstrumentSlot>,
    loader: &mut PluginLoader,
    track: &Track,
    channels: usize,
    warnings: &mut Warnings,
) -> Option<PluginNode> {
    let at = ensure_instrument(slots, loader, track, channels, warnings)?;
    let InstrumentSlot {
        plugin: which,
        slot,
        ..
    } = &mut slots[at];
    let PluginSlot::Loaded(running) = slot else {
        return None;
    };
    let state = running
        .state()
        .unwrap_or_else(|_| track.instrument_preset().to_vec());
    let mut copy = match loader(which) {
        Ok(copy) => copy,
        Err(error) => {
            log::warn!(
                "{} is left out of the bounce: {error}",
                running.descriptor.name
            );
            warnings.push(Warning::InstrumentLeftOutOfBounce {
                track: track.id(),
                error,
            });
            return None;
        }
    };
    if !state.is_empty() {
        let _ = copy.load_state(&state);
    }
    for (param, value) in track.instrument_params() {
        let _ = copy.set_param(*param, *value);
    }
    Some(PluginNode::new(copy))
}

/// A track's loaded plugin instrument.
pub(crate) fn loaded_instrument(session: &Session, track: TrackId) -> Result<&LoadedPlugin> {
    match session.instrument_plugins.iter().find(|s| s.track == track) {
        Some(InstrumentSlot {
            slot: PluginSlot::Loaded(plugin),
            ..
        }) => Ok(plugin),
        Some(InstrumentSlot {
            slot: PluginSlot::Missing(error),
            ..
        }) => Err(error.clone()),
        None => Err(SuperbError::NotFound {
            kind: "loaded plugin instrument",
            id: track.raw(),
        }),
    }
}

/// Sets a parameter on a track's plugin instrument that is not in the
/// mixer yet (it is waiting for the next rebuild).
pub(crate) fn set_waiting_instrument_param(
    session: &mut Session,
    track: TrackId,
    param: u32,
    value: f64,
) -> bool {
    let Some(InstrumentSlot {
        slot: PluginSlot::Loaded(plugin),
        ..
    }) = session
        .instrument_plugins
        .iter_mut()
        .find(|s| s.track == track)
    else {
        return false;
    };
    let Some(instance) = plugin.waiting.as_mut() else {
        return false;
    };
    let _ = instance.set_param(param, value);
    match plugin.sent.iter_mut().find(|(p, _)| *p == param) {
        Some(entry) => entry.1 = value,
        None => plugin.sent.push((param, value)),
    }
    true
}

/// Notes a parameter value as given to a track's plugin instrument.
pub(crate) fn note_instrument_sent(session: &mut Session, track: TrackId, param: u32, value: f64) {
    if let Some(InstrumentSlot {
        slot: PluginSlot::Loaded(plugin),
        ..
    }) = session
        .instrument_plugins
        .iter_mut()
        .find(|s| s.track == track)
    {
        match plugin.sent.iter_mut().find(|(p, _)| *p == param) {
            Some(entry) => entry.1 = value,
            None => plugin.sent.push((param, value)),
        }
    }
}

/// Sends a placed plugin the values `wanted` holds that it has not been
/// given, and its default for every value `wanted` no longer holds.
fn send_diff(
    plugin: &mut LoadedPlugin,
    wanted: &[(u32, f64)],
    live: &mut crate::primitives::realtime::spsc::Producer<ParamChange>,
) {
    for (param, value) in wanted {
        if !plugin.sent.contains(&(*param, *value)) {
            let _ = live.push(ParamChange::new(*param, *value));
        }
    }
    for (param, _) in &plugin.sent {
        if !wanted.iter().any(|(p, _)| p == param) {
            // The stored value is gone: back to the plugin's default.
            if let Some(info) = plugin.params.iter().find(|i| i.id.raw() == *param) {
                let _ = live.push(ParamChange::new(*param, info.default));
            }
        }
    }
    plugin.sent = wanted.to_vec();
}

/// [`finish_build`] for plugin instruments.
fn finish_instruments(session: &mut Session, handles: &mut MixerHandles) {
    for InstrumentSlot { track, slot, .. } in &mut session.instrument_plugins {
        let PluginSlot::Loaded(plugin) = slot else {
            continue;
        };
        if !plugin.placed {
            continue;
        }
        let (Ok(t), Some(live)) = (
            session.memory.track(*track),
            handles.instrument_plugin_mut(*track),
        ) else {
            continue;
        };
        send_diff(plugin, t.instrument_params(), &mut live.params);
    }
    session.instrument_plugins.retain_mut(|s| {
        let still = session
            .memory
            .track(s.track)
            .ok()
            .and_then(plugin_instrument)
            == Some(&s.plugin);
        match &mut s.slot {
            PluginSlot::Loaded(plugin) if !plugin.placed => {
                // Archived, or no longer its instrument: keep its state if
                // the track still names it, then let it go.
                if still {
                    if let (Ok(state), Ok(t)) = (plugin.state(), session.memory.track_mut(s.track))
                    {
                        t.set_instrument_preset(state);
                    }
                }
                false
            }
            PluginSlot::Loaded(_) => true,
            PluginSlot::Missing(_) => still,
        }
    });
}

/// Writes every loaded plugin instrument's state into its track, as
/// [`store_state`] does for inserts.
pub(crate) fn store_instrument_state(session: &mut Session, only: Option<TrackId>) {
    for InstrumentSlot {
        track,
        plugin,
        slot,
    } in &mut session.instrument_plugins
    {
        if only.is_some_and(|only| only != *track) {
            continue;
        }
        let PluginSlot::Loaded(loaded) = slot else {
            continue;
        };
        let Ok(t) = session.memory.track_mut(*track) else {
            continue;
        };
        if plugin_instrument(t) != Some(plugin) {
            continue;
        }
        if let Ok(state) = loaded.state() {
            t.set_instrument_preset(state);
        }
    }
}

/// Takes in what plugin instruments report changing themselves, as
/// [`hear`] does for inserts.
fn hear_instruments(session: &mut Session) {
    let mut moved: Vec<(TrackId, u32, f64)> = Vec::new();
    for InstrumentSlot { track, slot, .. } in &mut session.instrument_plugins {
        let PluginSlot::Loaded(plugin) = slot else {
            continue;
        };
        let Some(changes) = plugin.changes.as_mut() else {
            continue;
        };
        while let Some(change) = changes.pop() {
            if let PluginChange::Value { id: param, value } = change {
                let param = param.raw();
                match moved.iter_mut().find(|(t, p, _)| t == track && *p == param) {
                    Some(entry) => entry.2 = value,
                    None => moved.push((*track, param, value)),
                }
            }
            plugin.heard.push(change);
        }
        let extra = plugin
            .heard
            .len()
            .saturating_sub(PluginNode::CHANGE_QUEUE_CAPACITY);
        plugin.heard.drain(..extra);
    }
    for (track, param, value) in moved {
        let edit = commands::set_track_instrument_param(track, param, value);
        if crate::session::edit(session, edit).is_ok() {
            note_instrument_sent(session, track, param, value);
        }
    }
}

/// Which plugin of the session: an insert's, or a track's instrument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginAt {
    /// A plugin insert.
    Insert(InsertId),
    /// A MIDI track's plugin instrument.
    Instrument(TrackId),
}

/// What [`plugin::service`](crate::plugin::service) did for one plugin that
/// asked for something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serviced {
    /// The plugin.
    pub at: PluginAt,
    /// It was loaded again from its state (its channels, latency or
    /// parameter list changed); read its parameters again. A plugin that
    /// failed to load again is missing, with a `Warning::PluginReloadFailed`.
    pub reloaded: bool,
    /// How many parameter values it had moved itself, now in the memory.
    pub values: usize,
}

/// Acts on what every loaded plugin has asked for since the last call
/// ([`PluginControl::take_requests`]): a plugin whose channels, latency or
/// parameter list changed is loaded again from its saved state and the
/// mixer rebuilt; one whose values changed has them read into the memory
/// as one undo step. Before that every plugin gets its main-thread time
/// ([`PluginControl::service`]), and what plugins reported changing
/// ([`hear`]) is taken in.
pub(crate) fn service(session: &mut Session) -> Result<Vec<Serviced>> {
    let inserts = session.plugins.iter().map(|(_, slot)| slot);
    let instruments = session.instrument_plugins.iter().map(|s| &s.slot);
    for slot in inserts.chain(instruments) {
        if let PluginSlot::Loaded(plugin) = slot {
            if let Some(control) = &plugin.control {
                control.service();
            }
        }
    }
    hear(session);
    let mut asked = Vec::new();
    for (id, slot) in &session.plugins {
        if let PluginSlot::Loaded(plugin) = slot {
            if let Some(requests) = plugin.control.as_ref().map(|c| c.take_requests()) {
                if requests.any() {
                    asked.push((PluginAt::Insert(*id), requests));
                }
            }
        }
    }
    for s in &session.instrument_plugins {
        if let PluginSlot::Loaded(plugin) = &s.slot {
            if let Some(requests) = plugin.control.as_ref().map(|c| c.take_requests()) {
                if requests.any() {
                    asked.push((PluginAt::Instrument(s.track), requests));
                }
            }
        }
    }
    let mut done = Vec::with_capacity(asked.len());
    let mut rebuild = false;
    for (at, requests) in asked {
        let mut serviced = Serviced {
            at,
            reloaded: false,
            values: 0,
        };
        if requests.reload {
            rebuild = true;
            serviced.reloaded = reload(session, at);
        } else if requests.values {
            serviced.values = read_values(session, at)?;
        }
        done.push(serviced);
    }
    if rebuild {
        crate::session::changed_structure(session)?;
    }
    Ok(done)
}

/// The loaded plugin at `at`, if it is loaded.
fn loaded_mut(session: &mut Session, at: PluginAt) -> Option<&mut LoadedPlugin> {
    let slot = match at {
        PluginAt::Insert(insert) => session
            .plugins
            .iter_mut()
            .find(|(id, _)| *id == insert)
            .map(|(_, s)| s),
        PluginAt::Instrument(track) => session
            .instrument_plugins
            .iter_mut()
            .find(|s| s.track == track)
            .map(|s| &mut s.slot),
    }?;
    match slot {
        PluginSlot::Loaded(plugin) => Some(plugin),
        PluginSlot::Missing(_) => None,
    }
}

/// Saves the plugin at `at` into the memory, loads a new instance from
/// that state and puts it in the slot, to be placed at the next rebuild
/// (the old instance plays until then). `false` when it could not be
/// loaded again: the slot is then missing.
fn reload(session: &mut Session, at: PluginAt) -> bool {
    let (plugin, preset, params, role) = match at {
        PluginAt::Insert(insert) => {
            store_state(session, Some(insert));
            let Ok(i) = session.memory.insert(insert) else {
                return false;
            };
            let Effect::Plugin(plugin) = &i.effect else {
                return false;
            };
            (
                plugin.clone(),
                i.preset.clone(),
                i.state.params.clone(),
                Role::Insert,
            )
        }
        PluginAt::Instrument(track) => {
            store_instrument_state(session, Some(track));
            let Ok(t) = session.memory.track(track) else {
                return false;
            };
            let Some(plugin) = plugin_instrument(t) else {
                return false;
            };
            (
                plugin.clone(),
                t.instrument_preset().to_vec(),
                t.instrument_params().to_vec(),
                Role::Instrument,
            )
        }
    };
    let channels = session.channels;
    let was = loaded_mut(session, at).map(|p| p.descriptor.name.clone());
    let fresh = load_plugin(
        &mut session.plugin_loader,
        &plugin,
        &preset,
        &params,
        role,
        channels,
        &mut |_| {},
    );
    let slot = match fresh {
        Ok(loaded) => PluginSlot::Loaded(Box::new(loaded)),
        Err(error) => {
            let name = was.unwrap_or_else(|| plugin.id.clone());
            log::warn!("{name}: asked to be reloaded and could not be ({error})");
            session.warnings.push(Warning::PluginReloadFailed {
                plugin: name,
                error: error.clone(),
            });
            PluginSlot::Missing(error)
        }
    };
    let ok = matches!(slot, PluginSlot::Loaded(_));
    match at {
        PluginAt::Insert(insert) => {
            if let Some((_, s)) = session.plugins.iter_mut().find(|(id, _)| *id == insert) {
                *s = slot;
            }
        }
        PluginAt::Instrument(track) => {
            if let Some(s) = session
                .instrument_plugins
                .iter_mut()
                .find(|s| s.track == track)
            {
                s.slot = slot;
            }
        }
    }
    ok
}

/// Reads every parameter of the plugin at `at` and puts the ones that
/// differ from the memory into it, as one undo step. How many there were.
fn read_values(session: &mut Session, at: PluginAt) -> Result<usize> {
    let Some(plugin) = loaded_mut(session, at) else {
        return Ok(0);
    };
    let now: Vec<(u32, f64, f64)> = plugin
        .params
        .iter()
        .filter_map(|info| {
            let id = info.id.raw();
            plugin.value(id).ok().map(|v| (id, v, info.default))
        })
        .collect();
    let stored = |session: &Session, param: u32| -> Option<f64> {
        match at {
            PluginAt::Insert(insert) => session
                .memory
                .insert(insert)
                .ok()?
                .state
                .params
                .iter()
                .find(|(p, _)| *p == param)
                .map(|(_, v)| *v),
            PluginAt::Instrument(track) => {
                session.memory.track(track).ok()?.instrument_param(param)
            }
        }
    };
    let moved: Vec<(u32, f64)> = now
        .into_iter()
        .filter(|&(id, value, default)| {
            let was = stored(session, id).unwrap_or(default);
            (value - was).abs() > 1e-9 * was.abs().max(1.0)
        })
        .map(|(id, value, _)| (id, value))
        .collect();
    if moved.is_empty() {
        return Ok(0);
    }
    session.history.begin_group("Plugin values");
    for &(param, value) in &moved {
        let result = match at {
            PluginAt::Insert(insert) => {
                crate::session::edit(session, commands::set_insert_param(insert, param, value))
            }
            PluginAt::Instrument(track) => crate::session::edit(
                session,
                commands::set_track_instrument_param(track, param, value),
            ),
        };
        if let Err(error) = result {
            session.history.end_group();
            return Err(error);
        }
        if let Some(plugin) = loaded_mut(session, at) {
            // The plugin has the value already: nothing to send it.
            match plugin.sent.iter_mut().find(|(p, _)| *p == param) {
                Some(entry) => entry.1 = value,
                None => plugin.sent.push((param, value)),
            }
        }
    }
    session.history.end_group();
    Ok(moved.len())
}
