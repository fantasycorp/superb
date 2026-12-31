//! Track level meters with fall-off.

use crate::daw::primitives::TrackId;
use crate::daw::session::Session;

/// Level meters for tracks: the mixer's peak since the last read, in dB,
/// held against a fall of [`fall_db_per_s`](Meter::fall_db_per_s), mapped to
/// 0..1 between [`floor_db`](Meter::floor_db) and
/// [`ceiling_db`](Meter::ceiling_db). Keep one per screen: it remembers what
/// it showed last.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    /// The level shown as 0.
    pub floor_db: f32,
    /// The level shown as 1.
    pub ceiling_db: f32,
    /// How fast a level falls when the peaks drop, in dB a second.
    pub fall_db_per_s: f32,
    shown: Vec<(TrackId, f32)>,
}

impl Default for Meter {
    /// -60 dB to +6 dB, falling 24 dB a second.
    fn default() -> Self {
        Meter::new(-60.0, 6.0)
    }
}

impl Meter {
    /// Meters from `floor_db` to `ceiling_db`, falling 24 dB a second.
    pub fn new(floor_db: f32, ceiling_db: f32) -> Meter {
        Meter {
            floor_db,
            ceiling_db,
            fall_db_per_s: 24.0,
            shown: Vec::new(),
        }
    }

    /// Where `db` sits, 0..1.
    pub fn normal_of(&self, db: f32) -> f32 {
        ((db - self.floor_db) / (self.ceiling_db - self.floor_db)).clamp(0.0, 1.0)
    }

    /// `track`'s level, 0..1, `dt` seconds after the last read: the louder
    /// of its new peak and the last level less the fall. Reads (and resets)
    /// the mixer's peak hold, so call it once a frame per track.
    pub fn level(&mut self, session: &Session, track: TrackId, dt: f32) -> f32 {
        let peak = session
            .mixer
            .strip(track)
            .map_or(0.0, |s| s.take_peak(0).max(s.take_peak(1)));
        let db = if peak > 0.0 {
            20.0 * peak.log10()
        } else {
            self.floor_db
        };
        let fall = self.fall_db_per_s * dt.max(0.0);
        let at = match self.shown.iter().position(|(t, _)| *t == track) {
            Some(i) => i,
            None => {
                self.shown.push((track, self.floor_db));
                self.shown.len() - 1
            }
        };
        let shown = db.max(self.shown[at].1 - fall).max(self.floor_db);
        self.shown[at].1 = shown;
        self.normal_of(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::state::tests::daw;

    #[test]
    fn a_level_holds_then_falls() {
        let (mut set, bass, keys) = daw();
        crate::daw::session::steps::render_blocks(&mut set, 1).unwrap(); // builds the mixer
        let mut meter = Meter::default();
        assert_eq!(meter.level(&set, bass, 0.0), 0.0, "silence is the floor");
        let strip = set.mixer.strip(bass).unwrap();
        strip.raise_peak(0, 1.0); // 0 dB
        let top = meter.level(&set, bass, 0.016);
        assert!((top - 60.0 / 66.0).abs() < 1e-5);
        let after = meter.level(&set, bass, 0.5); // 12 dB lower, no new peak
        assert!((after - 48.0 / 66.0).abs() < 1e-5);
        assert_eq!(meter.level(&set, keys, 0.0), 0.0, "each track has its own");
        assert_eq!(meter.normal_of(100.0), 1.0);
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
