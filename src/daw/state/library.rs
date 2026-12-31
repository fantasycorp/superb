//! What a browser lists, and what choosing an item does.

use crate::audio::{Result, SuperbError};
use crate::daw::primitives::plugins::PluginDescriptor;
use crate::daw::primitives::session::{Effect, Instrument, PluginRef, TrackKind};
use crate::daw::primitives::TrackId;
use crate::daw::session::Session;
use crate::daw::{insert, track};

use super::devices::effect_name;
use super::Selection;

/// A browser section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Instruments: a MIDI track's source.
    Instruments,
    /// Built-in audio effects.
    Effects,
    /// Plugins found by a scan.
    Plugins,
}

/// What an item puts on a track.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    /// An instrument.
    Instrument(Instrument),
    /// An insert.
    Effect(Effect),
}

/// One thing in the browser.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Its name.
    pub name: String,
    /// Its maker (empty for built-ins).
    pub vendor: String,
    /// Its section.
    pub section: Section,
    /// What it puts on a track.
    pub kind: ItemKind,
}

impl Item {
    /// Puts the item on the selected track and selects that track. An
    /// instrument goes on the selected MIDI track, or on a new MIDI track
    /// named after it; an effect is added as the selected track's last
    /// insert (an error when there are no tracks).
    pub fn apply(&self, session: &mut Session, selection: &mut Selection) -> Result<TrackId> {
        let selected = selection.track(session);
        let track = match &self.kind {
            ItemKind::Instrument(instrument) => {
                let midi = selected.filter(|t| {
                    session
                        .memory
                        .track(*t)
                        .is_ok_and(|t| t.kind == TrackKind::Midi)
                });
                let t = match midi {
                    Some(t) => t,
                    None => track::add(session, &self.name, TrackKind::Midi)?,
                };
                track::instrument(session, t, instrument.clone())?;
                t
            }
            ItemKind::Effect(effect) => {
                let t = selected.ok_or(SuperbError::InvalidArgument {
                    what: "add a track before an effect",
                })?;
                insert::add(session, t, effect.clone())?;
                t
            }
        };
        selection.select(track);
        Ok(track)
    }
}

/// The browser's items, in sections.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    /// Every item, instruments first, then effects, then plugins.
    pub items: Vec<Item>,
}

impl Library {
    /// The built-in instrument and effects.
    pub fn built_in() -> Library {
        let mut items = vec![Item {
            name: "Subtractive".into(),
            vendor: String::new(),
            section: Section::Instruments,
            kind: ItemKind::Instrument(Instrument::Subtractive),
        }];
        for effect in [
            Effect::Compressor,
            Effect::Limiter,
            Effect::Gate,
            Effect::DeEsser,
            Effect::Leveler,
        ] {
            items.push(Item {
                name: effect_name(&effect),
                vendor: String::new(),
                section: Section::Effects,
                kind: ItemKind::Effect(effect),
            });
        }
        Library { items }
    }

    /// Adds scanned plugins (from `plugins::scan`) as inserts. Plugin
    /// instruments are listed as inserts too until they are hosted.
    pub fn with_plugins(mut self, found: &[PluginDescriptor]) -> Library {
        self.items.extend(found.iter().map(|d| Item {
            name: d.name.clone(),
            vendor: d.vendor.clone(),
            section: Section::Plugins,
            kind: ItemKind::Effect(Effect::Plugin(PluginRef::from(d))),
        }));
        self
    }

    /// The items in one section.
    pub fn section(&self, section: Section) -> impl Iterator<Item = &Item> + '_ {
        self.items.iter().filter(move |i| i.section == section)
    }
}

/// Adds a track named after its number and kind (`"3 MIDI"`) and selects it.
pub fn add_track(
    session: &mut Session,
    kind: TrackKind,
    selection: &mut Selection,
) -> Result<TrackId> {
    let n = session.memory.tracks().len() + 1;
    let label = match kind {
        TrackKind::Midi => "MIDI",
        TrackKind::Audio => "Audio",
        TrackKind::Bus => "Bus",
    };
    let id = track::add(session, &format!("{n} {label}"), kind)?;
    selection.select(id);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SampleRate;
    use crate::daw::session;

    #[test]
    fn items_go_on_the_selected_track_or_a_new_one() {
        let mut set =
            session::create(session::scratch("library"), SampleRate::HZ_48K, 256).unwrap();
        let mut sel = Selection::default();
        let lib = Library::built_in();
        assert_eq!(lib.section(Section::Instruments).count(), 1);
        assert_eq!(lib.section(Section::Effects).count(), 5);
        let compressor = lib.section(Section::Effects).next().unwrap();
        assert!(
            compressor.apply(&mut set, &mut sel).is_err(),
            "no track yet"
        );

        let synth = lib.section(Section::Instruments).next().unwrap();
        let t = synth.apply(&mut set, &mut sel).unwrap();
        assert_eq!(set.memory.track(t).unwrap().name, "Subtractive");
        assert_eq!(sel.track(&set), Some(t));
        assert_eq!(compressor.apply(&mut set, &mut sel).unwrap(), t);
        assert_eq!(set.memory.track(t).unwrap().inserts().len(), 1);

        let audio = add_track(&mut set, TrackKind::Audio, &mut sel).unwrap();
        assert_eq!(set.memory.track(audio).unwrap().name, "2 Audio");
        let again = synth.apply(&mut set, &mut sel).unwrap();
        assert_ne!(again, audio, "an instrument does not go on an audio track");
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
