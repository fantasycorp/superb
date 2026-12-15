//! Lists MIDI inputs and returns if there are none. Otherwise it listens
//! for 10 seconds on the port whose id is the first argument, or the first
//! port, and prints how many messages a full 1024-deep queue dropped.
//!
//! ```text
//! cargo run --example midi_monitor --features midi-io -- [port_id]
//! ```

use std::time::{Duration, Instant};

use superb::primitives::midi::input::{list_input_ports, MidiInputBridge, MidiInputId};
use superb::primitives::midi::TimestampedMessage;
use superb::primitives::Result;

fn main() -> Result<()> {
    // Port names, then stop when the list is empty.
    let ports = list_input_ports()?;
    if ports.is_empty() {
        println!("no MIDI input ports found");
        return Ok(());
    }
    for p in &ports {
        println!("[{}] {}", p.id, p.name);
    }

    // First argument as a port id, otherwise the first port. The id is the
    // system's own, so the same argument finds the same port tomorrow.
    let port = std::env::args()
        .nth(1)
        .map(MidiInputId::from)
        .unwrap_or_else(|| ports[0].id.clone());

    // The callback pushes into a queue of 1024. This thread drains it
    // for 10 seconds, sleeping 5 ms whenever the queue is empty.
    let (bridge, mut rx) = MidiInputBridge::connect(&port, 1024)?;
    println!("listening on '{}' for 10 s ...", bridge.port_name());

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        while let Some(TimestampedMessage {
            timestamp_us,
            message,
        }) = rx.pop()
        {
            println!("{timestamp_us:>12} us  {message:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("dropped (queue full): {}", bridge.dropped());
    Ok(())
}
