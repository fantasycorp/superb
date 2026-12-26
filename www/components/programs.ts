// The three programs on the home page, one per toggle. Each must equal its
// example file byte for byte: examples/daw/main.rs,
// examples/plugins/subtractive/src/lib.rs and examples/daw/ui.tsx
// (scripts/site_examples.py checks).

export type ProgramId = "daw" | "plugins" | "ui";

export type Program = {
  id: ProgramId;
  label: string;
  tagline: string;
  install: string;
  source: string;
};

const DAW = `//! A DAW's session in a few lines: two synth tracks, clips written as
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
`;

const PLUGIN = `//! A subtractive synth as a VST3, Audio Unit and CLAP plugin: saw ->
//! low-pass filter -> amp envelope, eight voices, played over MIDI, the mod
//! wheel opening the filter and the pitch bend wheel bending two semitones.
//! To make the bundles:
//!
//! superb bundle examples/plugins/subtractive

use superb::dsp::*;

#[derive(Default)]
struct Sub { osc: Saw, filter: Lowpass, amp: Adsr }

impl Voice for Sub {
    const PARAMS: &[Param] = &[
        Param::hz("Cutoff", 1_200.0).id("cutoff"),
        Param::ms("Release", 250.0).id("release"),
    ];

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, release] = p.values();
        let cutoff = cutoff * (1.0 + 4.0 * p.midi.mod_wheel(note.channel));
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }
}

export_plugin!(Poly<Sub, 8>);
`;

const UI = `// A native or browser DAW screen in @fantasycorp/superb: transport, arrangement,
// mixer with 60 fps meters, and the selected track's devices.

import {
  Arrangement, Button, createRoot, DeviceChain, Mixer,
  ThemeProvider, themes, Transport, useSelection, View,
} from "@fantasycorp/superb";
import { useState } from "react";

function Daw() {
  const [mode, setMode] = useState<"hardware" | "dark">("hardware");
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes[mode]}>
      <View className="flex-1 gap-2.5 p-3 bg-background">
        <Transport>
          <View className="flex-1" />
          <Button label={mode === "hardware" ? "Dark" : "Hardware"} variant="outline"
                  onPress={() => setMode((m) => (m === "hardware" ? "dark" : "hardware"))} />
        </Transport>
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {track !== null ? <DeviceChain track={track} /> : null}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<Daw />);
`;

export const PROGRAMS: Program[] = [
  {
    id: "daw",
    label: "DAW",
    tagline: "Create your own DAW in a few lines of code.",
    install: "cargo add superb --features devices",
    source: DAW,
  },
  {
    id: "plugins",
    label: "Plugins",
    tagline: "Build a VST3, Audio Unit and CLAP plugin in a few lines of code.",
    install: "cargo install superb-cli",
    source: PLUGIN,
  },
  {
    id: "ui",
    label: "React UI",
    tagline: "Build a native or browser DAW UI in React.",
    install: "bun add @fantasycorp/superb",
    source: UI,
  },
];

/** The program without its leading `//!` header, as the page shows it. */
export function body(source: string): string {
  const lines = source.split("\n");
  let i = 0;
  while (i < lines.length && (lines[i].startsWith("//!") || lines[i].startsWith("// "))) i++;
  while (i < lines.length && lines[i].trim() === "") i++;
  return lines.slice(i).join("\n").trimEnd();
}
