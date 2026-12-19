//! Where the loadable binary sits inside a `.vst3` bundle, and (on macOS)
//! the `CFBundleRef` a module's `bundleEntry` expects.

use std::path::{Path, PathBuf};

use crate::primitives::{Result, SuperbError};

/// How a platform lays out a `.vst3` bundle (VST 3 SDK, "VST 3 Locations /
/// Format"): `Contents/MacOS/<name>` on macOS,
/// `Contents/<arch>-win/<name>.vst3` on Windows and
/// `Contents/<arch>-linux/<name>.so` on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// `Contents/MacOS/<name>` (a universal binary covers every arch).
    MacOs,
    /// `Contents/<arch>-win/<name>.vst3`.
    Windows(&'static str),
    /// `Contents/<arch>-linux/<name>.so`.
    Linux(&'static str),
}

impl Layout {
    /// The layout of the platform this crate was built for.
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows(match std::env::consts::ARCH {
                "aarch64" => "arm64",
                "x86" => "x86",
                _ => "x86_64",
            })
        } else {
            Self::Linux(match std::env::consts::ARCH {
                "aarch64" => "aarch64",
                "x86" => "i386",
                "arm" => "armv7l",
                _ => "x86_64",
            })
        }
    }
}

fn msg(text: impl Into<String>) -> SuperbError {
    SuperbError::Message(text.into())
}

/// The binary to load for the bundle at `bundle` on this platform. A file
/// rather than a directory is taken as the binary itself (the older
/// single-file Windows `.vst3`).
pub(crate) fn binary_path(bundle: &Path) -> Result<PathBuf> {
    binary_path_in(bundle, Layout::current())
}

/// [`binary_path`] for a given layout (tested on every platform with fake
/// directories).
pub(crate) fn binary_path_in(bundle: &Path, layout: Layout) -> Result<PathBuf> {
    if bundle.is_file() {
        return Ok(bundle.to_path_buf());
    }
    if !bundle.is_dir() {
        return Err(msg(format!("{}: not found", bundle.display())));
    }
    let stem = bundle
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .ok_or_else(|| msg("bundle path has no name"))?;
    let contents = bundle.join("Contents");
    let (folder, file) = match layout {
        Layout::MacOs => (contents.join("MacOS"), stem.clone()),
        Layout::Windows(arch) => (contents.join(format!("{arch}-win")), format!("{stem}.vst3")),
        Layout::Linux(arch) => (contents.join(format!("{arch}-linux")), format!("{stem}.so")),
    };
    let candidate = folder.join(&file);
    if candidate.is_file() {
        return Ok(candidate);
    }
    // A macOS bundle's executable may be named apart from the bundle
    // (Info.plist's CFBundleExecutable); take the folder's only file.
    if layout == Layout::MacOs {
        if let Ok(entries) = std::fs::read_dir(&folder) {
            let files: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file())
                .collect();
            if let [only] = files.as_slice() {
                return Ok(only.clone());
            }
        }
    }
    Err(msg(format!(
        "{}: bundle has no binary at {}",
        bundle.display(),
        candidate
            .strip_prefix(bundle)
            .unwrap_or(&candidate)
            .display()
    )))
}

/// A `CFBundleRef` for a bundle directory, released on drop. macOS plugins
/// built with the VST 3 SDK keep the reference `bundleEntry` hands them to
/// find their resources, so the host passes a real one.
#[cfg(target_os = "macos")]
pub(crate) struct CfBundle(*mut std::ffi::c_void);

#[cfg(target_os = "macos")]
mod cf {
    use std::ffi::c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub(super) fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            length: isize,
            is_directory: u8,
        ) -> *const c_void;
        pub(super) fn CFBundleCreate(allocator: *const c_void, url: *const c_void) -> *mut c_void;
        pub(super) fn CFRelease(object: *const c_void);
    }
}

// SAFETY: a CFBundleRef is a reference-counted CoreFoundation object that
// may be retained, used and released from any thread.
#[cfg(target_os = "macos")]
unsafe impl Send for CfBundle {}
// SAFETY: as above; this type only hands the pointer out.
#[cfg(target_os = "macos")]
unsafe impl Sync for CfBundle {}

#[cfg(target_os = "macos")]
impl CfBundle {
    /// The bundle at `path`, or `None` if CoreFoundation cannot make one.
    pub(crate) fn create(path: &Path) -> Option<Self> {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: `bytes` is valid for its length during the call; a null
        // allocator selects the default one.
        let url = unsafe {
            cf::CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                1,
            )
        };
        if url.is_null() {
            return None;
        }
        // SAFETY: `url` is the live CFURL made above; it is released once,
        // here, after the bundle took what it needs from it.
        let bundle = unsafe { cf::CFBundleCreate(std::ptr::null(), url) };
        // SAFETY: as above.
        unsafe { cf::CFRelease(url) };
        (!bundle.is_null()).then_some(Self(bundle))
    }

    /// The `CFBundleRef` itself.
    pub(crate) fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.0
    }
}

#[cfg(target_os = "macos")]
impl Drop for CfBundle {
    fn drop(&mut self) {
        // SAFETY: the pointer is the reference `CFBundleCreate` returned,
        // released exactly once.
        unsafe { cf::CFRelease(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("superb-vst3-bundle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn each_platform_layout_finds_its_binary() {
        let dir = scratch("layouts");
        let bundle = dir.join("Echo.vst3");
        let mac = bundle.join("Contents/MacOS/Echo");
        let win = bundle.join("Contents/x86_64-win/Echo.vst3");
        let linux = bundle.join("Contents/aarch64-linux/Echo.so");
        for path in [&mac, &win, &linux] {
            touch(path);
        }
        assert_eq!(binary_path_in(&bundle, Layout::MacOs).unwrap(), mac);
        assert_eq!(
            binary_path_in(&bundle, Layout::Windows("x86_64")).unwrap(),
            win
        );
        assert_eq!(
            binary_path_in(&bundle, Layout::Linux("aarch64")).unwrap(),
            linux
        );
        let err = binary_path_in(&bundle, Layout::Linux("x86_64")).unwrap_err();
        let missing = Path::new("Contents").join("x86_64-linux").join("Echo.so");
        assert!(
            err.to_string().contains(&missing.display().to_string()),
            "{err}"
        );
        // A macOS executable named apart from the bundle.
        let other = dir.join("Named.vst3");
        touch(&other.join("Contents/MacOS/RealName"));
        assert_eq!(
            binary_path_in(&other, Layout::MacOs).unwrap(),
            other.join("Contents/MacOS/RealName")
        );
        // The old single-file form is its own binary.
        let single = dir.join("Old.vst3");
        std::fs::write(&single, b"").unwrap();
        assert_eq!(
            binary_path_in(&single, Layout::Windows("x86_64")).unwrap(),
            single
        );
        let missing = binary_path_in(&dir.join("Gone.vst3"), Layout::MacOs).unwrap_err();
        assert!(missing.to_string().contains("not found"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_ne!(Layout::current(), Layout::Windows("none"));
    }
}
