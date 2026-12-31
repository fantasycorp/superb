//! Audio held in memory for the mixer to play.
//!
//! ```
//! use std::path::Path;
//! use std::sync::Arc;
//! use superb::audio::buffers::PlanarBuffer;
//! use superb::audio::io::cache::AudioCache;
//!
//! let mut cache = AudioCache::new();
//! assert!(cache.is_empty());
//! let first = cache.insert("a.wav", PlanarBuffer::new(2, 10));
//! assert_eq!(cache.len(), 1);
//! assert!(Arc::ptr_eq(
//!     &cache.get(Path::new("a.wav")).unwrap(),
//!     &first
//! ));
//! let second = cache.insert("a.wav", PlanarBuffer::new(2, 20));
//! assert_eq!(cache.len(), 1);
//! assert_eq!(cache.get(Path::new("a.wav")).unwrap().frames(), 20);
//! assert!(cache.get(Path::new("missing.wav")).is_none());
//! cache.insert_shared("b.wav", Arc::clone(&second));
//! assert_eq!(cache.len(), 2);
//! assert!(Arc::ptr_eq(
//!     &cache.get(Path::new("b.wav")).unwrap(),
//!     &second
//! ));
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::audio::buffers::PlanarBuffer;
#[cfg(feature = "files")]
use crate::audio::{Result, SampleRate};

/// The name a piece of audio is held under in an [`AudioCache`] (and in a
/// session's `audio`), and the name a clip refers to it by: a path relative
/// to the session folder, such as `audio/vox 1.wav`.
///
/// It is a path, kept apart from other paths so a file on disk is never
/// passed where a key belongs. It reads as a [`Path`] (`key.display()`,
/// `folder.join(&key)`), converts from `&str`, `String`, `PathBuf` and
/// `&Path`, and is saved as the plain path string, so `memory.json` is
/// unchanged.
///
/// ```
/// use std::path::Path;
/// use superb::audio::AudioKey;
///
/// let key = AudioKey::from("audio/vox 1.wav");
/// assert_eq!(key.as_path(), Path::new("audio/vox 1.wav"));
/// assert_eq!(key.to_string(), "audio/vox 1.wav");
/// ```
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct AudioKey(PathBuf);

impl AudioKey {
    /// A key for `path`, relative to the session folder.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The key as a path relative to the session folder.
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// The key as an owned path.
    pub fn into_path_buf(self) -> PathBuf {
        self.0
    }
}

impl std::ops::Deref for AudioKey {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for AudioKey {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl std::borrow::Borrow<Path> for AudioKey {
    fn borrow(&self) -> &Path {
        &self.0
    }
}

impl std::fmt::Display for AudioKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.display().fmt(f)
    }
}

impl From<PathBuf> for AudioKey {
    fn from(path: PathBuf) -> Self {
        Self(path)
    }
}

impl From<&PathBuf> for AudioKey {
    fn from(path: &PathBuf) -> Self {
        Self(path.clone())
    }
}

impl From<&Path> for AudioKey {
    fn from(path: &Path) -> Self {
        Self(path.to_path_buf())
    }
}

impl From<&str> for AudioKey {
    fn from(path: &str) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<String> for AudioKey {
    fn from(path: String) -> Self {
        Self(PathBuf::from(path))
    }
}

impl From<&AudioKey> for AudioKey {
    fn from(key: &AudioKey) -> Self {
        key.clone()
    }
}

impl From<AudioKey> for PathBuf {
    fn from(key: AudioKey) -> Self {
        key.0
    }
}

impl PartialEq<Path> for AudioKey {
    fn eq(&self, other: &Path) -> bool {
        self.0 == other
    }
}

impl PartialEq<PathBuf> for AudioKey {
    fn eq(&self, other: &PathBuf) -> bool {
        &self.0 == other
    }
}

impl PartialEq<&str> for AudioKey {
    fn eq(&self, other: &&str) -> bool {
        self.0 == Path::new(other)
    }
}

/// Audio held in memory, keyed by the [`AudioKey`] clips refer to.
///
/// A clip's `ClipSource::Audio { key }` is looked up here when the mixer
/// is built; a missing entry plays as silence. Fill it with decoded files
/// (`load`, feature `files`) or with buffers you made.
#[derive(Clone, Debug, Default)]
pub struct AudioCache {
    entries: HashMap<AudioKey, Arc<PlanarBuffer>>,
}

impl AudioCache {
    /// Empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts (or replaces) a buffer for `key`, returning the shared handle.
    pub fn insert(&mut self, key: impl Into<AudioKey>, buffer: PlanarBuffer) -> Arc<PlanarBuffer> {
        let arc = Arc::new(buffer);
        self.entries.insert(key.into(), Arc::clone(&arc));
        arc
    }

    /// Inserts (or replaces) an already shared buffer for `path`, so two
    /// keys can name the same audio without copying it.
    pub fn insert_shared(&mut self, key: impl Into<AudioKey>, buffer: Arc<PlanarBuffer>) {
        self.entries.insert(key.into(), buffer);
    }

    /// Shared buffer for `key`, if present. An `&AudioKey` is a `&Path` here.
    pub fn get(&self, key: &Path) -> Option<Arc<PlanarBuffer>> {
        self.entries.get(key).map(Arc::clone)
    }

    /// Number of cached files.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Decodes `path` at `target_rate` (resampled when needed) and caches it.
    ///
    /// Needs the `files` feature (symphonia + rubato).
    #[cfg(feature = "files")]
    pub fn load(
        &mut self,
        path: impl AsRef<Path>,
        target_rate: SampleRate,
    ) -> Result<Arc<PlanarBuffer>> {
        let path = path.as_ref();
        if let Some(existing) = self.get(path) {
            return Ok(existing);
        }
        let file = crate::audio::io::files::decode_at_rate(path, target_rate)?;
        Ok(self.insert(path.to_path_buf(), file.buffer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "daw")]
    #[test]
    fn a_key_is_saved_as_its_plain_path() {
        let key = AudioKey::from("audio/vox 1.wav");
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json, r#""audio/vox 1.wav""#);
        assert_eq!(serde_json::from_str::<AudioKey>(&json).unwrap(), key);
    }

    #[test]
    fn insert_get_and_replace() {
        let mut cache = AudioCache::new();
        assert!(cache.is_empty());
        let first = cache.insert("a.wav", PlanarBuffer::new(2, 10));
        assert_eq!(cache.len(), 1);
        assert!(Arc::ptr_eq(&cache.get(Path::new("a.wav")).unwrap(), &first));
        let second = cache.insert("a.wav", PlanarBuffer::new(2, 20));
        assert_eq!(cache.len(), 1, "same key replaces");
        assert_eq!(cache.get(Path::new("a.wav")).unwrap().frames(), 20);
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(cache.get(Path::new("missing.wav")).is_none());
        cache.insert_shared("b.wav", Arc::clone(&second));
        assert!(Arc::ptr_eq(
            &cache.get(Path::new("b.wav")).unwrap(),
            &second
        ));
        assert_eq!(cache.len(), 2);
    }
}
