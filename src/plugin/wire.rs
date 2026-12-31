//! What a plugin's editor receives ([`PluginSnapshot`]) and sends
//! ([`PluginCommand`]), as JSON: the plugin-editor twin of the session
//! bridge's wire format. The TypeScript types live in
//! `packages/react/generated`, written from these by ts-rs; a test fails
//! when they drift.

use serde::{Deserialize, Serialize};

/// Everything a plugin editor shows, at one revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bridge", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PluginSnapshot {
    /// Moves whenever a value or the preset changes.
    pub revision: u64,
    /// The plugin's name.
    pub name: String,
    /// Who makes it.
    pub vendor: String,
    /// Its version.
    pub version: String,
    /// `"effect"`, `"instrument"` or `"note-effect"`.
    pub kind: String,
    /// Its parameters, in declaration order.
    pub params: Vec<PluginParamState>,
    /// The names of its presets.
    pub presets: Vec<String>,
    /// The preset last loaded.
    pub preset: Option<u32>,
    /// The plugin's code panicked: it is silent until the host restarts it.
    pub panicked: bool,
}

/// One parameter, with its value now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bridge", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PluginParamState {
    /// Its place in the plugin's list: what commands name.
    pub index: u32,
    /// Its stable key ([`Param::id`](super::Param::id), else its name).
    pub key: String,
    /// Its name.
    pub name: String,
    /// Lowest value.
    pub min: f32,
    /// Highest value.
    pub max: f32,
    /// Its default.
    pub default: f32,
    /// The value now, in its unit.
    pub value: f32,
    /// The value now along its control, 0..1 (log for frequencies).
    pub normalized: f32,
    /// The unit (`"dB"`, `"ms"`, `"Hz"`, `""`).
    pub unit: String,
    /// Steps between min and max (0: continuous; 1: a switch).
    pub steps: u32,
    /// A name for each step (a switch's or a list's).
    pub labels: Vec<String>,
    /// The value as the plugin shows it (`"-6.00 dB"`, `"Saw"`).
    pub display: String,
}

/// What a plugin editor asks for. An edit is a gesture: `begin`, any
/// number of `set`s, `end`; the host records it as one automation pass.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bridge", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PluginCommand {
    /// The user took hold of a control.
    Begin {
        /// The parameter's index.
        index: u32,
    },
    /// The control moved to `value`, in the parameter's unit.
    Set {
        /// The parameter's index.
        index: u32,
        /// The new value.
        value: f32,
    },
    /// The control moved to `normalized` along its travel (0..1).
    SetNormalized {
        /// The parameter's index.
        index: u32,
        /// Where along the control.
        normalized: f32,
    },
    /// The user let go.
    End {
        /// The parameter's index.
        index: u32,
    },
    /// Back to its default, as one whole gesture.
    Reset {
        /// The parameter's index.
        index: u32,
    },
    /// Load a preset.
    Preset {
        /// The preset's index.
        index: u32,
    },
}
