//! A track's devices: its instrument and its inserts, with their controls.

use crate::audio::Result;
use crate::daw::primitives::plugins::PluginParamId;
use crate::daw::primitives::session::{Effect, EffectParam, Instrument};
use crate::daw::primitives::{InsertId, TrackId};
use crate::daw::session::Session;
use crate::daw::{insert, plugins, track};

/// What a [`Control`] changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Parameter `param` of a track's instrument: its place in the list for
    /// the built-in synth, the plugin's parameter id for a plugin.
    Instrument {
        /// The track.
        track: TrackId,
        /// The parameter's number.
        param: u32,
    },
    /// A built-in effect's parameter.
    Insert {
        /// The insert.
        insert: InsertId,
        /// The parameter.
        param: EffectParam,
    },
    /// A plugin's parameter.
    Plugin {
        /// The insert.
        insert: InsertId,
        /// The plugin's own parameter id.
        param: PluginParamId,
    },
}

/// One parameter of a device, as a knob or a slider needs it: its range,
/// its curve, its value now, the text to show, and how to set it.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    /// What it changes.
    pub target: Target,
    /// Its name.
    pub label: String,
    /// Smallest value, in the parameter's own unit.
    pub min: f32,
    /// Largest value.
    pub max: f32,
    /// The value now.
    pub value: f32,
    /// The unit's label (`"Hz"`, `"dB"`, `"ms"`, `":1"`, or empty).
    pub unit: String,
    /// Moves on a logarithmic curve (frequencies).
    pub log: bool,
}

impl Control {
    /// Where `value` sits on the control's curve, 0..1.
    pub fn normal_of(&self, value: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        let v = value.clamp(self.min, self.max);
        if self.log && self.min > 0.0 {
            (v / self.min).ln() / (self.max / self.min).ln()
        } else {
            (v - self.min) / (self.max - self.min)
        }
    }

    /// The current value's place on the curve, 0..1.
    pub fn normal(&self) -> f32 {
        self.normal_of(self.value)
    }

    /// The value at `x` (0..1) on the curve.
    pub fn from_normal(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if self.log && self.min > 0.0 {
            self.min * (self.max / self.min).powf(x)
        } else {
            self.min + x * (self.max - self.min)
        }
    }

    /// Sets the value in the parameter's unit. Consecutive changes to the
    /// same control (a drag) are one undo step.
    pub fn set(&self, session: &mut Session, value: f32) -> Result<()> {
        match self.target {
            Target::Instrument { track, param } => {
                track::instrument_param(session, track, param, value)
            }
            Target::Insert { insert, param } => insert::param(session, insert, param, value),
            Target::Plugin { insert, param } => {
                plugins::param(session, insert, param, f64::from(value))
            }
        }
    }

    /// Sets the value at `x` (0..1) on the curve.
    pub fn set_normal(&self, session: &mut Session, x: f32) -> Result<()> {
        self.set(session, self.from_normal(x))
    }

    /// `value` as text: `"1.20 kHz"`, `"-18.0 dB"`, `"250 ms"`, `"4.0:1"`.
    pub fn display_of(&self, value: f32) -> String {
        match self.unit.as_str() {
            "Hz" if value >= 1000.0 => format!("{:.2} kHz", value / 1000.0),
            "Hz" => format!("{value:.0} Hz"),
            "dB" => format!("{value:.1} dB"),
            "ms" => format!("{value:.0} ms"),
            ":1" => format!("{value:.1}:1"),
            "" => format!("{value:.2}"),
            unit => format!("{value:.2} {unit}"),
        }
    }

    /// The current value as text.
    pub fn display(&self) -> String {
        self.display_of(self.value)
    }
}

/// Which device it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DeviceKind {
    /// The track's instrument.
    Instrument {
        /// The track.
        track: TrackId,
    },
    /// An insert: a built-in effect or a plugin.
    Insert {
        /// The insert.
        insert: InsertId,
        /// It is a plugin.
        plugin: bool,
    },
}

/// One device in a track's chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Which it is.
    pub kind: DeviceKind,
    /// Its name.
    pub name: String,
    /// Not bypassed.
    pub on: bool,
    /// A line about it (the synth's signal path, or why a plugin has no
    /// controls), if any.
    pub detail: Option<String>,
    /// Its parameters. A plugin's hidden and read-only ones are left out, and
    /// so is a built-in effect's parameter before the mixer is built when it
    /// was never set (its value is not known yet).
    pub controls: Vec<Control>,
}

impl Device {
    /// Turns an insert on or off (one undo step). An instrument is always on.
    pub fn set_on(&self, session: &mut Session, on: bool) -> Result<()> {
        match self.kind {
            DeviceKind::Insert { insert, .. } => insert::bypass(session, insert, !on),
            DeviceKind::Instrument { .. } => Ok(()),
        }
    }
}

/// A plugin's bundle name, or for a processor registered in the program
/// (no bundle) the last part of its id.
fn plugin_name(plugin: &crate::daw::primitives::session::PluginRef) -> String {
    if let Some(stem) = plugin.path.file_stem() {
        return stem.to_string_lossy().into_owned();
    }
    match plugin
        .id
        .rsplit(['.', '/'])
        .next()
        .filter(|s| !s.is_empty())
    {
        Some(last) => last.to_string(),
        None => "Plugin".into(),
    }
}

/// The name a browser or a device shows for an effect.
pub(crate) fn effect_name(effect: &Effect) -> String {
    match effect {
        Effect::Compressor => "Compressor".into(),
        Effect::Limiter => "Limiter".into(),
        Effect::Gate => "Gate".into(),
        Effect::DeEsser => "De-esser".into(),
        Effect::Leveler => "Leveler".into(),
        Effect::Plugin(p) => plugin_name(p),
    }
}

/// `track`'s devices, left to right: its instrument, then its inserts. Takes
/// `&mut Session` because a plugin's parameter list comes from the loaded
/// instance.
pub fn devices(session: &mut Session, track: TrackId) -> Result<Vec<Device>> {
    let t = session.memory.track(track)?;
    let instrument = t.instrument().cloned();
    let inserts: Vec<_> = t
        .inserts()
        .iter()
        .map(|i| (i.id, i.effect.clone(), !i.state.bypass))
        .collect();
    let mut out = Vec::new();
    if let Some(Instrument::Plugin(p)) = &instrument {
        let mut device = Device {
            kind: DeviceKind::Instrument { track },
            name: plugin_name(p),
            on: true,
            detail: None,
            controls: Vec::new(),
        };
        match track::instrument_plugin_params(session, track) {
            Ok(params) => {
                for p in params.iter().filter(|p| !p.hidden && !p.readonly) {
                    let param = p.id.raw();
                    let Some(value) = track::instrument_value(session, track, param) else {
                        continue;
                    };
                    device.controls.push(Control {
                        target: Target::Instrument { track, param },
                        label: p.name.clone(),
                        min: p.min as f32,
                        max: p.max as f32,
                        value,
                        unit: String::new(),
                        log: false,
                    });
                }
            }
            Err(e) => device.detail = Some(e.to_string()),
        }
        out.push(device);
    } else if let Some(instrument) = instrument {
        let (name, detail) = match &instrument {
            Instrument::Subtractive => ("Subtractive".to_string(), "saw → low-pass → amp"),
            Instrument::Plugin(p) => (plugin_name(p), ""),
        };
        let params = track::instrument_params(session, track).unwrap_or(&[]);
        let controls = (0u32..)
            .zip(params)
            .filter_map(|(n, p)| {
                Some(Control {
                    target: Target::Instrument { track, param: n },
                    label: p.name.to_string(),
                    min: p.min,
                    max: p.max,
                    value: track::instrument_value(session, track, n)?,
                    unit: p.unit.label().to_string(),
                    log: p.unit == crate::plugin::Unit::Hz,
                })
            })
            .collect();
        out.push(Device {
            kind: DeviceKind::Instrument { track },
            name,
            on: true,
            detail: Some(detail.to_string()),
            controls,
        });
    }
    for (id, effect, on) in inserts {
        let mut device = Device {
            kind: DeviceKind::Insert {
                insert: id,
                plugin: matches!(effect, Effect::Plugin(_)),
            },
            name: effect_name(&effect),
            on,
            detail: None,
            controls: Vec::new(),
        };
        if let Effect::Plugin(_) = effect {
            match plugins::params(session, id) {
                Ok(params) => {
                    for p in params.iter().filter(|p| !p.hidden && !p.readonly) {
                        let Ok(value) = plugins::value(session, id, p.id) else {
                            continue;
                        };
                        device.controls.push(Control {
                            target: Target::Plugin {
                                insert: id,
                                param: p.id,
                            },
                            label: p.name.clone(),
                            min: p.min as f32,
                            max: p.max as f32,
                            value: value as f32,
                            unit: String::new(),
                            log: false,
                        });
                    }
                }
                Err(e) => device.detail = Some(e.to_string()),
            }
        } else {
            for &param in effect.params() {
                let (range, unit) = param.range();
                let Some(value) = insert::value(session, id, param) else {
                    continue;
                };
                device.controls.push(Control {
                    target: Target::Insert { insert: id, param },
                    label: param.name().to_string(),
                    min: *range.start(),
                    max: *range.end(),
                    value,
                    unit: unit.to_string(),
                    log: false,
                });
            }
        }
        out.push(device);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::session;
    use crate::daw::state::tests::daw;

    #[test]
    fn a_tracks_devices_have_controls_that_set_and_undo() {
        let (mut set, bass, _) = daw();
        insert::add(&mut set, bass, Effect::Compressor).unwrap();
        crate::daw::session::steps::render_blocks(&mut set, 1).unwrap(); // builds the mixer
        let chain = devices(&mut set, bass).unwrap();
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].name, "Subtractive");
        assert_eq!(chain[1].name, "Compressor");
        let cutoff = &chain[0].controls[0];
        assert_eq!((cutoff.label.as_str(), cutoff.log), ("Cutoff", true));
        assert_eq!(cutoff.display_of(1200.0), "1.20 kHz");
        assert!((cutoff.from_normal(0.5) - (20.0f32 * 20_000.0).sqrt()).abs() < 0.5);
        assert!((cutoff.normal_of(cutoff.from_normal(0.3)) - 0.3).abs() < 1e-5);

        cutoff.set_normal(&mut set, 0.0).unwrap();
        cutoff.set_normal(&mut set, 0.1).unwrap(); // a drag: one undo step
        let now = &devices(&mut set, bass).unwrap()[0].controls[0];
        assert!((now.normal() - 0.1).abs() < 1e-4);
        session::undo(&mut set).unwrap();
        crate::daw::session::steps::render_blocks(&mut set, 1).unwrap(); // the rebuild after undo
        let back = &devices(&mut set, bass).unwrap()[0].controls[0];
        assert_eq!(back.display(), "1.20 kHz");

        let threshold = &chain[1].controls[0];
        assert_eq!(
            (
                threshold.unit.as_str(),
                threshold.display_of(-18.0).as_str()
            ),
            ("dB", "-18.0 dB")
        );
        threshold.set(&mut set, -30.0).unwrap();
        assert_eq!(devices(&mut set, bass).unwrap()[1].controls[0].value, -30.0);
        chain[1].set_on(&mut set, false).unwrap();
        assert!(!devices(&mut set, bass).unwrap()[1].on);
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
