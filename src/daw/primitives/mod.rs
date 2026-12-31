//! What the DAW's flows are made of: the [`mixer`], [`automation`], the
//! session's memory ([`session`]) with [`undo`], and [`plugins`], which hosts
//! other people's plugins. They stand on [`audio`](crate::audio) and know
//! nothing about flows: call them yourself when a flow is not quite what
//! you want.
//!
//! ```
//! use superb::audio::graph::nodes::SineNode;
//! use superb::audio::io::Engine;
//! use superb::audio::transport::Transport;
//! use superb::audio::SampleRate;
//! use superb::daw::primitives::mixer::Mixer;
//!
//! let mut mixer = Mixer::new(2);
//! let track = mixer.add_track("lead");
//! let osc = mixer.graph_mut().add_node(Box::new(SineNode::new(440.0, 0.5, 2)));
//! mixer.connect_source(osc, track).unwrap();
//! mixer.track_params(track).unwrap().set_volume_db(-6.0);
//!
//! let mut engine = Engine::new(mixer, Transport::new(SampleRate::HZ_48K, 120.0));
//! engine.transport_mut().play();
//! let audio = superb::audio::io::offline::render(&mut engine, SampleRate::HZ_48K, 256, 48_000).unwrap();
//! assert_eq!(audio.frames(), 48_000);
//! assert!(audio.peak() > 0.1 && audio.peak() < 0.5);
//! ```

mod ids;

pub use ids::{BusId, ClipId, InsertId, MarkerId, SendId, TrackId};

pub mod automation;
pub mod mixer;
pub mod plugins;
pub mod session;
pub mod undo;
