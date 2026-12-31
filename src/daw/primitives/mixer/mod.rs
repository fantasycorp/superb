//! # daw::primitives::mixer
//!
//! A mixer built on [`AudioGraph`](crate::audio::graph::AudioGraph).
//!
//! * [`Mixer`] — owns a graph and wires **tracks**, **buses**, a **master**
//!   bus and **sends** into it. Implements
//!   [`BlockProcessor`](crate::audio::graph::BlockProcessor) so it drops straight
//!   into `superb::audio::io::Engine`.
//! * [`StripParams`] — the lock-free control surface of a track or bus:
//!   gain, pan, mute, solo and peak meters. Cloned `Arc`s go to the UI
//!   thread; the audio thread only reads atomics.
//! * [`SendParams`] — level and enable switch of a send.
//! * [`PanLaw`] — constant-power (−3 dB centre) or balance (0 dB centre).
//!
//! Every track (and bus) is two graph nodes with an optional chain in
//! between: an *input* summing point, the *inserts* (effects, added with
//! [`Mixer::add_insert`]) and a *strip* (gain → pan → mute/solo → meter).
//! Sources connect to the input node. Pre-fader sends tap the signal after
//! the inserts and before the fader; post-fader sends tap the strip output.
//!
//! ```
//! use superb::audio::SampleRate;
//! use superb::audio::graph::nodes::ConstantNode;
//! use superb::audio::graph::{BlockProcessor, BlockTime};
//! use superb::audio::midi::MidiEventBuffer;
//! use superb::daw::primitives::mixer::Mixer;
//!
//! let mut mixer = Mixer::new(2);
//! let drums = mixer.add_track("drums");
//! let src = mixer.graph_mut().add_node(Box::new(ConstantNode::new(0.5, 2)));
//! mixer.connect_source(src, drums).unwrap();
//! mixer.track_params(drums).unwrap().set_volume_db(-6.0206);
//!
//! mixer.prepare(SampleRate::HZ_48K, 64).unwrap();
//! mixer.process(BlockTime::free_running(), 64, &MidiEventBuffer::with_capacity(0), None).unwrap();
//! let out = mixer.output();
//! // 0.5 * 0.5 gain * constant-power centre (0.7071)
//! assert!((out.channel(0)[63] - 0.1768).abs() < 1e-3);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod params;
mod routing;
mod strip;

pub use params::{PanLaw, SendParams, StripParams};
pub use routing::{BusInfo, Mixer, SendInfo, SendTap, StripId, TrackInfo};
pub use strip::{SendNode, StripNode};
