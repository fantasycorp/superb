//! Non-realtime MIDI hardware input, bridged into an RT-safe SPSC queue.
//!
//! This module wraps [`midir`] (feature `midir`) behind the crate's own
//! types: nothing outside this file knows midir exists. The bridge runs
//! midir's callback on its own (non-realtime) thread, parses each message
//! with [`MidiMessage::from_bytes`] and pushes a [`TimestampedMessage`] into
//! a [`spsc`] queue that the audio thread drains — the standard
//! "non-RT producer, RT consumer" pattern used throughout the SDK.
//!
//! Listing ports needs the `midi-io` feature. A missing backend is an
//! error, not a panic:
//!
//! ```ignore
//! match superb::primitives::midi::list_input_ports() {
//!     Ok(_ports) => {}
//!     Err(error) => assert!(matches!(error, superb::primitives::SuperbError::Device(_))),
//! }
//! ```

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::primitives::realtime::spsc::{self, Consumer};
use crate::primitives::{Result, SuperbError};
use midir::{Ignore, MidiInput, MidiInputConnection};

use crate::primitives::midi::event::TimestampedMessage;
use crate::primitives::midi::message::MidiMessage;

/// Which MIDI input port, as the system names it for good: the backend's
/// own port id (a CoreMIDI unique id, an ALSA `client:port`, a Windows
/// device path), not a place in a list. It survives other ports coming and
/// going, so an application can save it and connect to the same keyboard
/// next time; `to_string` and `From<String>` carry it through a settings
/// file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MidiInputId(String);

impl MidiInputId {
    /// The id as the backend wrote it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for MidiInputId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for MidiInputId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for MidiInputId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// Metadata about a MIDI input port visible to the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiPortInfo {
    /// The port's stable id, to pass to [`MidiInputBridge::connect`].
    pub id: MidiInputId,
    /// Human-readable port name (e.g. `"IAC Driver Bus 1"`).
    pub name: String,
}

/// Lists the MIDI input ports currently visible to the system.
///
/// # Errors
/// Returns [`SuperbError::Device`] if the underlying MIDI backend could not
/// be initialised (for example, no ALSA sequencer is available). This is
/// expected in headless CI environments.
pub fn list_input_ports() -> Result<Vec<MidiPortInfo>> {
    let midi_in = MidiInput::new("superb-midi-list").map_err(|e| {
        SuperbError::Device(format!("failed to initialise MIDI input backend: {e}"))
    })?;
    let ports = midi_in.ports();
    let mut out = Vec::with_capacity(ports.len());
    for (index, port) in ports.iter().enumerate() {
        let name = midi_in
            .port_name(port)
            .unwrap_or_else(|_| format!("port {index}"));
        out.push(MidiPortInfo {
            id: MidiInputId(port.id()),
            name,
        });
    }
    Ok(out)
}

/// A live connection to a hardware or software MIDI input port.
///
/// Owns the midir connection for as long as it is alive; dropping the
/// bridge (or calling [`MidiInputBridge::close`]) closes the connection and
/// stops the callback thread.
pub struct MidiInputBridge {
    connection: MidiInputConnection<()>,
    id: MidiInputId,
    port_name: String,
    dropped: Arc<AtomicUsize>,
}

impl MidiInputBridge {
    /// Connects to the input port `port` (an id from [`list_input_ports`])
    /// and returns the bridge together with the consuming half of a fresh
    /// SPSC queue of capacity `queue_capacity`.
    ///
    /// Every incoming MIDI message is parsed with [`MidiMessage::from_bytes`]
    /// on midir's callback thread. Messages that fail to parse (SysEx, MTC
    /// quarter frames, malformed data) are silently ignored. Messages that
    /// parse but arrive while the queue is full are dropped and counted by
    /// [`MidiInputBridge::dropped`] — the callback thread never blocks.
    ///
    /// # Errors
    /// Returns [`SuperbError::Device`] if the MIDI backend cannot be
    /// initialised or the port cannot be opened, or
    /// [`SuperbError::DeviceNotFound`] if no port has that id now.
    pub fn connect(
        port: &MidiInputId,
        queue_capacity: usize,
    ) -> Result<(MidiInputBridge, Consumer<TimestampedMessage>)> {
        let mut midi_in = MidiInput::new("superb-midi-input").map_err(|e| {
            SuperbError::Device(format!("failed to initialise MIDI input backend: {e}"))
        })?;
        midi_in.ignore(Ignore::None);

        let id = port.clone();
        let port =
            midi_in
                .find_port_by_id(id.as_str())
                .ok_or_else(|| SuperbError::DeviceNotFound {
                    name: format!("MIDI input {id}"),
                })?;
        let port_name = midi_in.port_name(&port).unwrap_or_else(|_| id.to_string());

        let (mut producer, consumer) = spsc::channel::<TimestampedMessage>(queue_capacity);
        let dropped = Arc::new(AtomicUsize::new(0));
        let dropped_in_callback = Arc::clone(&dropped);

        let connection = midi_in
            .connect(
                &port,
                "superb-midi-in",
                move |timestamp_us, bytes, _data: &mut ()| {
                    if let Ok(message) = MidiMessage::from_bytes(bytes) {
                        let event = TimestampedMessage {
                            timestamp_us,
                            message,
                        };
                        if producer.push(event).is_err() {
                            dropped_in_callback.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                },
                (),
            )
            .map_err(|e| {
                SuperbError::Device(format!("failed to connect to MIDI input port: {e}"))
            })?;

        Ok((
            MidiInputBridge {
                connection,
                id,
                port_name,
                dropped,
            },
            consumer,
        ))
    }

    /// The id of the connected port.
    pub fn id(&self) -> &MidiInputId {
        &self.id
    }

    /// Name of the connected port.
    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    /// Number of messages dropped so far because the SPSC queue was full.
    pub fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Closes the connection, stopping the callback thread.
    pub fn close(self) {
        let _ = self.connection.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_ports_tolerates_a_missing_backend() {
        // CI has no ALSA sequencer, so this must not panic either way; it
        // only has to report a sensible, human-readable error on failure.
        match list_input_ports() {
            Ok(_ports) => {}
            Err(e) => assert!(
                matches!(e, SuperbError::Device(_)),
                "unexpected error variant: {e:?}"
            ),
        }
    }

    #[test]
    #[ignore = "requires a real MIDI input device and backend, not available in CI"]
    fn connect_to_first_available_port() {
        let ports = list_input_ports().expect("MIDI backend available");
        assert!(!ports.is_empty(), "no MIDI input ports found");
        let (bridge, _consumer) =
            MidiInputBridge::connect(&ports[0].id, 64).expect("connect to first port");
        assert_eq!(bridge.id(), &ports[0].id);
        assert_eq!(bridge.dropped(), 0);
        assert!(!bridge.port_name().is_empty());
        bridge.close();
    }

    #[test]
    #[ignore = "requires a real MIDI input device and backend, not available in CI"]
    fn connect_rejects_an_unknown_port() {
        let err = MidiInputBridge::connect(&MidiInputId::from("no such port"), 8)
            .err()
            .unwrap();
        assert!(matches!(err, SuperbError::DeviceNotFound { .. }));
    }
}
