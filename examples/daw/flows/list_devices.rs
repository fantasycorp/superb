//! `devices` lists the machine's audio and MIDI ports.
//!
//! ```text
//! devices::outputs / inputs
//! devices::midi_inputs   (midi-io)
//! ```
//!
//! ```text
//! for d in devices::outputs()? {
//!     println!("{}{}", d.name, if d.is_default { " *" } else { "" });
//! }
//! ```
//!
//! ```text
//! cargo run --example list_devices --features daw,devices
//! cargo run --example list_devices --features daw,hardware   # audio + MIDI
//! ```

use superb::audio::Result;
use superb::daw::devices;

/// `0` prints "channels unknown".
fn channels(max: usize) -> String {
    if max == 0 {
        "channels unknown".into()
    } else {
        format!("{max} ch max")
    }
}

fn main() -> Result<()> {
    // Default host outputs. * is the default (what None selects); the id is
    // what devices::output takes, and finds the same device next run.
    println!("outputs:");
    for d in devices::outputs()? {
        println!(
            "  {}{} ({})  id {}",
            d.name,
            if d.is_default { " *" } else { "" },
            channels(d.max_channels),
            d.id
        );
    }
    // Default host inputs.
    println!("inputs:");
    for d in devices::inputs()? {
        println!(
            "  {}{} ({})  id {}",
            d.name,
            if d.is_default { " *" } else { "" },
            channels(d.max_channels),
            d.id
        );
    }

    // MIDI inputs (midi-io).
    #[cfg(feature = "midi-io")]
    {
        println!("MIDI inputs:");
        for p in devices::midi_inputs()? {
            println!("  {}: {}", p.id, p.name);
        }
    }
    Ok(())
}
