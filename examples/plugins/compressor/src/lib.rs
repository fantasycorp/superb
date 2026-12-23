//! A bus compressor built from the dynamics parts in `superb::dsp`, as a
//! VST3, Audio Unit and CLAP effect: hear a level, look up how far to turn
//! it down, decide how fast, apply it. It listens to its side chain when
//! told to, ignores the bass if you like, and blends the original back in.
//! Its editor, in `ui/`, shows the gain reduction as it happens.
//!
//! `superb bundle examples/plugins/compressor` builds it, and
//! `superb dev examples/plugins/compressor` opens the editor in a window.

use superb::dsp::*;

#[derive(Default)]
pub struct BusCompressor {
    /// One per channel: keeps the bass from pumping the gain.
    filters: [Highpass; 2],
    detector: Detector,
    gain: Ballistics,
    makeup: Smooth,
    mix: DryWet,
}

impl Effect for BusCompressor {
    const PARAMS: &[Param] = &[
        Param::db("Threshold", -18.0)
            .range(-60.0, 0.0)
            .id("threshold"),
        Param::new("Ratio", 1.0, 20.0, 4.0).id("ratio"),
        Param::ms("Attack", 10.0).range(0.1, 100.0).id("attack"),
        Param::ms("Release", 150.0)
            .range(10.0, 1_000.0)
            .id("release"),
        Param::db("Knee", 6.0).range(0.0, 24.0).id("knee"),
        Param::db("Makeup", 0.0).range(0.0, 24.0).id("makeup"),
        Param::hz("Filter", 20.0).range(20.0, 500.0).id("filter"),
        Param::choice("Detector", &["Peak", "RMS"], 0).id("detector"),
        Param::choice("Listen To", &["Input", "Side Chain"], 0).id("key"),
        Param::new("Mix", 0.0, 1.0, 1.0).id("mix"),
    ];
    const PRESETS: &[Preset] = &[
        Preset::new(
            "Glue",
            &[
                ("ratio", 2.0),
                ("attack", 30.0),
                ("detector", 1.0),
                ("filter", 100.0),
            ],
        ),
        Preset::new(
            "Parallel",
            &[
                ("threshold", -40.0),
                ("ratio", 10.0),
                ("attack", 1.0),
                ("mix", 0.4),
            ],
        ),
    ];
    const SIDECHAIN: bool = true;
    const METERS: &[&str] = &["reduction"];

    fn meter(&self, _index: usize) -> f32 {
        self.gain.value()
    }

    fn info() -> Info {
        Info::effect("Bus Compressor", "dev.superb.examples.compressor")
    }

    fn activate(&mut self, rate: f32, max_frames: usize) {
        self.mix.activate(MAX_CHANNELS, 0, max_frames, rate);
    }

    fn reset(&mut self) {
        self.filters.iter_mut().for_each(Highpass::reset);
        self.detector.reset();
        self.gain.reset(0.0);
        self.mix.reset();
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        self.process_sidechain(planes, &[], p);
    }

    fn process_sidechain(&mut self, planes: &mut [&mut [f32]], side: &[&[f32]], p: &Params) {
        let [threshold, ratio, attack, release, knee, makeup, cutoff, detector, key, mix] =
            p.values();
        let curve = GainCurve {
            threshold,
            ratio,
            knee,
        };
        let (level, window) = if detector < 0.5 {
            (Level::Peak, release)
        } else {
            (Level::Rms, 50.0)
        };
        let keyed = key >= 0.5;

        let Self {
            filters,
            detector,
            gain,
            makeup: smooth,
            mix: blend,
        } = self;
        blend.process(planes, mix, |planes| {
            for i in 0..planes.first().map_or(0, |plane| plane.len()) {
                let key = filters.iter_mut().enumerate().filter_map(|(ch, filter)| {
                    let x = if keyed {
                        side.get(ch)?[i]
                    } else {
                        planes.get(ch)?[i]
                    };
                    Some(filter.next(x, cutoff, p.rate))
                });
                let level = detector.next(key, level, window, p.rate);
                let reduction = gain.next(curve.compress(level), attack, release, p.rate);
                let gain = db_to_linear(smooth.next(makeup, 20.0, p.rate) - reduction);
                planes.iter_mut().for_each(|plane| plane[i] *= gain);
            }
        });
    }
}

/// The plugin: the compressor as a stereo effect.
pub type BusCompressorPlugin = Fx<BusCompressor>;

/// The React editor in `ui/`, built into `ui/dist/editor.js` by
/// `superb bundle`.
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb::ui::plugin::editor(superb::editor_js!())
        .size(520, 270)
        .view(host)
}

export_plugin!(BusCompressorPlugin, editor = editor);

// The editor links Hermes, so running these needs it on the library path:
// DYLD_FALLBACK_LIBRARY_PATH=~/.superb/hermes/build/lib:~/.superb/hermes/build/jsi
#[cfg(test)]
mod tests {
    use super::*;

    /// The settled level, in dB, of a 1 kHz tone at 0 dBFS.
    fn settled(events: &[Event], side: Option<f32>) -> f32 {
        let mut fx = Fx::<BusCompressor>::new();
        fx.activate(48_000.0, 48_000).unwrap();
        let tone: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * std::f32::consts::TAU / 48.0).sin())
            .collect();
        let (mut left, mut right) = (tone.clone(), tone.clone());
        if let Some(gain) = side {
            let key: Vec<f32> = tone.iter().map(|x| x * gain).collect();
            fx.side_input(&[&key, &key]);
        }
        fx.process(&mut [&mut left, &mut right], events);
        assert_eq!(left, right);
        linear_to_db(left[43_200..].iter().fold(0.0, |m, x| m.max(x.abs())))
    }

    #[test]
    fn four_to_one_leaves_a_quarter_of_what_is_over() {
        // 18 dB over the threshold: 13.5 come off.
        assert!((settled(&[], None) + 13.5).abs() < 0.2);
    }

    #[test]
    fn it_follows_its_side_chain_when_told_to() {
        let listen = [Event::param(0, 8, 1.0)];
        assert!(
            settled(&listen, Some(0.0)).abs() < 0.01,
            "a silent key leaves it alone"
        );
        assert!((settled(&listen, Some(1.0)) + 13.5).abs() < 0.2);
    }

    #[test]
    fn mix_at_zero_is_the_original() {
        assert!(settled(&[Event::param(0, 9, 0.0)], None).abs() < 0.01);
    }
}
