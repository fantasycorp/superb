//! Finding plugins on disk.
//!
//! ```
//! use std::path::PathBuf;
//! use superb::primitives::plugins::scan::{default_search_paths, scan_directory};
//! use superb::primitives::plugins::vst3;
//! use superb::primitives::plugins::PluginFormat;
//!
//! // `;` separates the list on Windows, `:` elsewhere.
//! let list = std::env::join_paths(["/tmp/superb-clap-a", "/tmp/superb-clap-b"]).unwrap();
//! std::env::set_var("CLAP_PATH", list);
//! let paths = default_search_paths(PluginFormat::Clap);
//! assert!(paths.contains(&PathBuf::from("/tmp/superb-clap-a")));
//! assert!(paths.contains(&PathBuf::from("/tmp/superb-clap-b")));
//! assert!(paths.len() >= 3, "{paths:?}");
//! let vst3_paths = default_search_paths(PluginFormat::Vst3);
//! assert!(vst3_paths
//!     .iter()
//!     .any(|path| path.to_string_lossy().to_ascii_lowercase().contains("vst3")));
//! if !vst3::AVAILABLE {
//!     assert_eq!(
//!         scan_directory(std::env::temp_dir(), PluginFormat::Vst3).unwrap_err(),
//!         vst3::unsupported()
//!     );
//! }
//! ```

use std::path::{Path, PathBuf};

use crate::primitives::{Result, SuperbError};

use crate::primitives::plugins::{PluginDescriptor, PluginFormat};

/// Result of scanning one or more directories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Every plugin found, in discovery order.
    pub plugins: Vec<PluginDescriptor>,
    /// Bundles that could not be loaded, with the reason.
    pub failures: Vec<(PathBuf, String)>,
}

/// Where plugins of `format` are conventionally installed on this platform,
/// plus the entries of the `CLAP_PATH` / `VST3_PATH` environment variable
/// (colon-separated on Unix, semicolon-separated on Windows). Paths are
/// returned whether or not they exist.
pub fn default_search_paths(format: PluginFormat) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let env_var = match format {
        PluginFormat::Clap => "CLAP_PATH",
        PluginFormat::Vst3 => "VST3_PATH",
        // Registered in the program, never installed.
        PluginFormat::Processor => return paths,
    };
    if let Some(list) = std::env::var_os(env_var) {
        paths.extend(std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match format {
        PluginFormat::Clap => {
            if cfg!(target_os = "macos") {
                if let Some(h) = &home {
                    paths.push(h.join("Library/Audio/Plug-Ins/CLAP"));
                }
                paths.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
            } else if cfg!(target_os = "windows") {
                if let Some(p) = std::env::var_os("COMMONPROGRAMFILES") {
                    paths.push(PathBuf::from(p).join("CLAP"));
                }
                if let Some(p) = std::env::var_os("LOCALAPPDATA") {
                    paths.push(PathBuf::from(p).join("Programs/Common/CLAP"));
                }
            } else {
                if let Some(h) = &home {
                    paths.push(h.join(".clap"));
                }
                paths.push(PathBuf::from("/usr/lib/clap"));
                paths.push(PathBuf::from("/usr/local/lib/clap"));
            }
        }
        PluginFormat::Vst3 => {
            if cfg!(target_os = "macos") {
                if let Some(h) = &home {
                    paths.push(h.join("Library/Audio/Plug-Ins/VST3"));
                }
                paths.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
            } else if cfg!(target_os = "windows") {
                if let Some(p) = std::env::var_os("COMMONPROGRAMFILES") {
                    paths.push(PathBuf::from(p).join("VST3"));
                }
            } else {
                if let Some(h) = &home {
                    paths.push(h.join(".vst3"));
                }
                paths.push(PathBuf::from("/usr/lib/vst3"));
                paths.push(PathBuf::from("/usr/local/lib/vst3"));
            }
        }
        PluginFormat::Processor => {}
    }
    paths.dedup();
    paths
}

/// Scans `dir` recursively for bundles of `format` and loads each one to
/// read its descriptors. Bundles that fail to load are reported, not fatal.
///
/// Fails only if the format cannot be hosted at all (VST3 without the
/// `vst3` feature, or CLAP without the `clap` feature) or `dir` cannot be
/// read.
pub fn scan_directory(dir: impl AsRef<Path>, format: PluginFormat) -> Result<ScanReport> {
    let mut report = ScanReport::default();
    for bundle in bundles(dir, format)? {
        scan_bundle(&bundle, format, &mut report);
    }
    Ok(report)
}

/// The bundles of `format` under `dir`, found recursively, in path order,
/// without loading them: what [`scan_directory`] goes through, for a caller
/// that wants to count them first or stop between them.
///
/// Fails like [`scan_directory`].
pub fn bundles(dir: impl AsRef<Path>, format: PluginFormat) -> Result<Vec<PathBuf>> {
    let dir = dir.as_ref();
    if format == PluginFormat::Vst3 && !crate::primitives::plugins::vst3::AVAILABLE {
        return Err(crate::primitives::plugins::vst3::unsupported());
    }
    if format == PluginFormat::Clap && !cfg!(feature = "clap") {
        return Err(SuperbError::Unsupported(
            "CLAP hosting is disabled (feature `clap`)".into(),
        ));
    }
    let mut bundles = Vec::new();
    collect_bundles(dir, format.extension(), &mut bundles)
        .map_err(|e| SuperbError::io("scan", dir, &e))?;
    bundles.sort();
    Ok(bundles)
}

/// Loads one bundle and adds its plugins to `report`, or the reason it
/// did not load to `report.failures`.
pub fn scan_bundle(bundle: impl AsRef<Path>, format: PluginFormat, report: &mut ScanReport) {
    load_descriptors(bundle.as_ref(), format, report);
}

/// Scans every existing directory from [`default_search_paths`].
pub fn scan_default(format: PluginFormat) -> Result<ScanReport> {
    let mut report = ScanReport::default();
    for dir in default_search_paths(format) {
        if dir.is_dir() {
            let part = scan_directory(&dir, format)?;
            report.plugins.extend(part.plugins);
            report.failures.extend(part.failures);
        }
    }
    Ok(report)
}

fn collect_bundles(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            // A `.clap` is a shared library on Linux/Windows and a directory
            // bundle on macOS, a `.vst3` a directory bundle (or, in old
            // Windows builds, a single file); either way we stop here.
            out.push(path);
        } else if path.is_dir() {
            collect_bundles(&path, ext, out)?;
        }
    }
    Ok(())
}

fn load_descriptors(bundle: &Path, format: PluginFormat, report: &mut ScanReport) {
    let found = match format {
        PluginFormat::Clap => clap_descriptors(bundle),
        PluginFormat::Vst3 => vst3_descriptors(bundle),
        PluginFormat::Processor => Ok(Vec::new()),
    };
    match found {
        Ok(plugins) => report.plugins.extend(plugins),
        Err(why) => report.failures.push((bundle.to_path_buf(), why)),
    }
}

#[cfg(feature = "clap")]
fn clap_descriptors(bundle: &Path) -> std::result::Result<Vec<PluginDescriptor>, String> {
    crate::primitives::plugins::clap::ClapBundle::load(bundle)
        .map(|b| b.descriptors())
        .map_err(|e| e.to_string())
}

#[cfg(not(feature = "clap"))]
fn clap_descriptors(_bundle: &Path) -> std::result::Result<Vec<PluginDescriptor>, String> {
    Err("CLAP hosting is disabled (feature `clap`)".into())
}

#[cfg(feature = "vst3")]
fn vst3_descriptors(bundle: &Path) -> std::result::Result<Vec<PluginDescriptor>, String> {
    crate::primitives::plugins::vst3::descriptors(bundle).map_err(|e| e.to_string())
}

#[cfg(not(feature = "vst3"))]
fn vst3_descriptors(_bundle: &Path) -> std::result::Result<Vec<PluginDescriptor>, String> {
    Err(crate::primitives::plugins::vst3::unsupported().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_paths_include_env_and_platform_entries() {
        // `;` separates the list on Windows, `:` elsewhere.
        let list = std::env::join_paths(["/tmp/superb-clap-a", "/tmp/superb-clap-b"]).unwrap();
        std::env::set_var("CLAP_PATH", list);
        let paths = default_search_paths(PluginFormat::Clap);
        assert!(paths.contains(&PathBuf::from("/tmp/superb-clap-a")));
        assert!(paths.contains(&PathBuf::from("/tmp/superb-clap-b")));
        assert!(
            paths.len() >= 3,
            "platform defaults follow the env entries: {paths:?}"
        );
        assert!(paths.iter().all(|p| !p.as_os_str().is_empty()));
        let vst3 = default_search_paths(PluginFormat::Vst3);
        assert!(!vst3.is_empty());
        assert!(vst3
            .iter()
            .any(|p| p.to_string_lossy().to_ascii_lowercase().contains("vst3")));
    }

    #[cfg(not(feature = "vst3"))]
    #[test]
    fn vst3_scanning_is_unsupported() {
        let dir = std::env::temp_dir();
        assert_eq!(
            scan_directory(&dir, PluginFormat::Vst3).unwrap_err(),
            crate::primitives::plugins::vst3::unsupported()
        );
    }

    #[cfg(feature = "clap")]
    #[test]
    fn broken_bundles_are_reported_not_fatal() {
        let dir = std::env::temp_dir().join(format!("superb-plugins-scan-{}", std::process::id()));
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            nested.join("not-a-plugin.clap"),
            b"definitely not an ELF file",
        )
        .unwrap();
        std::fs::write(dir.join("ignored.txt"), b"").unwrap();
        let report = scan_directory(&dir, PluginFormat::Clap).unwrap();
        assert!(report.plugins.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].0.ends_with("not-a-plugin.clap"));
        assert!(!report.failures[0].1.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            scan_directory(&dir, PluginFormat::Clap).is_err(),
            "unreadable directory"
        );
        // scan_default only visits directories that exist; never fails on CLAP.
        std::env::set_var("CLAP_PATH", dir.to_string_lossy().to_string());
        assert!(scan_default(PluginFormat::Clap).is_ok());
    }

    #[cfg(feature = "vst3")]
    #[test]
    fn broken_vst3_bundles_are_reported_not_fatal() {
        let dir = std::env::temp_dir().join(format!("superb-vst3-scan-{}", std::process::id()));
        let empty = dir.join("Empty.vst3");
        std::fs::create_dir_all(empty.join("Contents")).unwrap();
        std::fs::write(dir.join("Bogus.vst3"), b"not a library").unwrap();
        let report = scan_directory(&dir, PluginFormat::Vst3).unwrap();
        assert!(report.plugins.is_empty());
        assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
        assert!(
            report.failures[1].1.contains("no binary"),
            "{:?}",
            report.failures
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
