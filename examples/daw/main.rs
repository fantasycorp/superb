//! A DAW's session in a few lines: two synth tracks, clips written as
//! notes, a compressor, the sound card, and play. Put any screen on top:
//! @fantasycorp/superb through superb::bridge, or a Rust UI over superb::state.
//!
//! cargo run --example daw --features devices

use superb::prelude::*;
use superb::primitives::transport::LoopRange;
use superb::sequence;

fn main() -> Result<()> {
    let mut set = session::new()?;
    let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
    track::instrument(&mut set, bass, Instrument::Subtractive)?;
    let riff = sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?; // eighth notes
    clip::add(&mut set, bass, riff, TimePosition::ZERO)?;
    insert::add(&mut set, bass, Effect::Compressor)?;

    let keys = track::add(&mut set, "Keys", TrackKind::Midi)?;
    track::instrument(&mut set, keys, Instrument::Subtractive)?;
    let chords = sequence::notes("C4+Eb4+G4 - - - Bb3+D4+F4 - - -", 0.5)?;
    clip::add(&mut set, keys, chords, TimePosition::ZERO)?;
    track::volume(&mut set, keys, -9.0)?; // decibels, under the bass

    devices::output(&mut set, None)?; // the default sound card
    let whole = LoopRange::new(TimePosition::ZERO, set.memory.end_position())?;
    session::loop_range(&mut set, Some(whole))?;
    transport::looping(&mut set, true)?;
    transport::start(&mut set)?;
    println!("Playing. Press Enter to stop.");
    let _ = std::io::stdin().read_line(&mut String::new());
    transport::stop(&mut set)
}
