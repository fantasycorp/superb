//! A DAW's session in a few lines: two synth tracks, clips written as
//! notes, a compressor, the sound card, and play. Put any screen on top:
//! @fantasycorp/superb through superb::bridge, or a Rust UI over superb::state.
//!
//! cargo run --example daw --features devices

use superb::prelude::*;

fn main() -> Result<()> {
    let mut set = session::new()?;
    let bass = track::add_instrument(&mut set, "Bass", Instrument::Subtractive)?;
    clip::write(&mut set, bass, "C2 . C2 Eb2 . G2 . Bb1")?; // a MIDI clip the synth plays
    insert::add(&mut set, bass, Effect::Compressor)?;
    let keys = track::add_instrument(&mut set, "Keys", Instrument::Subtractive)?;
    clip::write(&mut set, keys, "C4+Eb4+G4 - - - Bb3+D4+F4 - - -")?;
    devices::output(&mut set, None)?; // the default sound card

    transport::looping(&mut set, true)?;
    transport::start(&mut set)?;
    println!("Playing. Press Enter to stop.");
    let _ = std::io::stdin().read_line(&mut String::new());
    transport::stop(&mut set)
}
