//! `superb bundle` on a program with a window (`superb::daw::app`): builds
//! its screen and the program, and lays out `My DAW.app` with Hermes
//! inside, signed, so it runs on a Mac that has neither Rust nor Superb.
//!
//! The name, bundle id and icon come from the crate's Cargo.toml:
//!
//! ```toml
//! [package.metadata.superb]
//! name = "My DAW"
//! id = "com.you.my-daw"
//! icon = "icon.png"
//! ```

use serde::Deserialize;

/// `[package.metadata.superb]`: everything has a default but the id, which
/// signing for other people asks for.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub(crate) name: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) icon: Option<String>,
}

/// What an app bundle says about itself.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct About {
    /// `My DAW`: the bundle's file name, and what the Dock shows.
    pub(crate) name: String,
    /// The bundle id: how macOS tells apps apart.
    pub(crate) id: String,
    pub(crate) version: String,
}

impl About {
    /// From the settings, with the package's name and version for the rest.
    pub(crate) fn new(settings: &Settings, package: &str, version: &str) -> Result<Self, String> {
        let name = match &settings.name {
            Some(name) => name.trim().to_string(),
            None => title(package),
        };
        if name.is_empty() || name.starts_with('.') || name.contains(['/', ':', '\0']) {
            return Err(format!("\"{name}\" cannot name an app: it is a file name"));
        }
        let id = match &settings.id {
            Some(id) => id.clone(),
            None => format!("com.example.{}", package.replace('_', "-")),
        };
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
        if !id.contains('.') || !id.chars().all(allowed) {
            return Err(format!(
                "\"{id}\" cannot be a bundle id: letters, digits, dots and dashes, such as com.you.my-daw"
            ));
        }
        Ok(Self {
            name,
            id,
            version: version.into(),
        })
    }
}

/// `my-daw` as `My Daw`.
pub(crate) fn title(package: &str) -> String {
    package
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut letters = w.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "macos")]
pub(crate) use mac::pack;

/// Elsewhere there is no layout for Hermes beside a program yet.
#[cfg(not(target_os = "macos"))]
pub(crate) fn pack(krate: &crate::bundle::Crate, _: &crate::Options) -> crate::Result<()> {
    krate.program()?;
    let about = About::new(&krate.settings, &krate.package, &krate.version)?;
    Err(format!(
        "{}: packing an app is for macOS so far; on Windows and Linux, ship a Tauri app \
         (docs: Where a screen runs)",
        about.name
    )
    .into())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::About;
    use crate::bundle::{self, Crate, Hermes, Product};
    use crate::{run_checked, run_quiet, Options, Result};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// What the hardened runtime, which notarization requires, would
    /// otherwise refuse a DAW: the audio input, and plugins signed by
    /// someone else.
    const ENTITLEMENTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.security.device.audio-input</key><true/>
    <key>com.apple.security.cs.disable-library-validation</key><true/>
</dict>
</plist>
"#;

    /// Builds, lays out, signs and checks the app in `krate`.
    pub(crate) fn pack(krate: &Crate, opts: &Options) -> Result<()> {
        if opts.value("--format").is_some() {
            return Err("--format is for plugins, and this crate is an app".into());
        }
        let program = krate.program()?;
        let about = About::new(&krate.settings, &krate.package, &krate.version)?;
        let signing = bundle::Signing::from(opts);
        if signing.identity != "-" && krate.settings.id.is_none() {
            return Err(format!(
                "{} is a stand-in: before signing for other people, set your own id in Cargo.toml:\n\
                 [package.metadata.superb]\nid = \"com.you.{}\"",
                about.id, krate.package
            )
            .into());
        }
        let release = !opts.flag("--debug");
        if let Some(ui) = krate.ui() {
            bundle::build_app_ui(&ui)?;
        }
        let built = krate.product(
            Product::Program(&program),
            release,
            opts.flag("--universal"),
        )?;

        let out = opts
            .value("--out")
            .map_or_else(|| krate.target_dir.join("bundles"), PathBuf::from);
        let app = out.join(format!("{}.app", about.name));
        if app.exists() {
            std::fs::remove_dir_all(&app)?;
        }
        let contents = app.join("Contents");
        let binary = contents.join("MacOS").join(&program);
        std::fs::create_dir_all(contents.join("MacOS"))?;
        std::fs::copy(&built, &binary).map_err(|e| format!("{}: {e}", built.display()))?;
        // The program compiles its JavaScript as it starts (`app_js!`), so
        // it takes the full Hermes with it.
        let frameworks = contents.join("Frameworks");
        bundle::hermes_beside(&binary, &[&frameworks], Hermes::Full)?;
        let icon = match &krate.settings.icon {
            Some(icon) => {
                let resources = contents.join("Resources");
                std::fs::create_dir_all(&resources)?;
                make_icon(&krate.dir().join(icon), &resources.join("icon.icns"))?;
                true
            }
            None => false,
        };
        let libraries = files_in(&frameworks)?;
        let minimum = libraries
            .iter()
            .chain([&binary])
            .map(|file| minimum_macos(file))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .max()
            .unwrap_or((11, 0));
        std::fs::write(
            contents.join("Info.plist"),
            plist(&about, &program, icon, minimum),
        )?;
        std::fs::write(contents.join("PkgInfo"), "APPL????")?;

        let entitlements = krate.target_dir.join("superb-app.entitlements");
        std::fs::write(&entitlements, ENTITLEMENTS)?;
        bundle::sign(&app, &signing.identity, Some(&entitlements))?;
        println!("{}  (app)", app.display());
        if !opts.flag("--no-check") {
            check(&binary, &libraries, &frameworks)?;
            println!(
                "  {} {}, for macOS {}.{} and later; everything it needs is inside",
                about.name, about.version, minimum.0, minimum.1
            );
        }
        if let Some(profile) = &signing.profile {
            bundle::notarize(&app, &signing.identity, profile)?;
        }
        Ok(())
    }

    fn files_in(folder: &Path) -> Result<Vec<PathBuf>> {
        if !folder.is_dir() {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            files.push(entry?.path());
        }
        Ok(files)
    }

    /// Fails when something the app loads would be missing on another Mac:
    /// a library from Homebrew, say, or one not in `frameworks`.
    fn check(binary: &Path, libraries: &[PathBuf], frameworks: &Path) -> Result<()> {
        for file in libraries.iter().chain([&binary.to_path_buf()]) {
            let out = Command::new("otool").arg("-L").arg(file).output()?;
            for library in linked(&String::from_utf8_lossy(&out.stdout)) {
                let there = match library.strip_prefix("@rpath/") {
                    Some(name) => frameworks.join(name).is_file(),
                    None => library.starts_with("/usr/lib/") || library.starts_with("/System/"),
                };
                if !there {
                    return Err(format!(
                        "{} needs {library}, which another Mac does not have: link it statically",
                        file.display()
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    /// The libraries in what `otool -L` printed. A universal file is listed
    /// once per architecture, each under a line that is not indented.
    fn linked(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|line| line.starts_with(char::is_whitespace))
            .filter_map(|line| line.trim().split(" (compatibility").next())
            .collect()
    }

    /// The oldest macOS `file` runs on: the newest any architecture asks for.
    fn minimum_macos(file: &Path) -> Result<(u32, u32)> {
        let out = Command::new("otool").arg("-l").arg(file).output()?;
        Ok(minimum_in(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Reads `otool -l`: `minos` under LC_BUILD_VERSION, `version` under the
    /// older LC_VERSION_MIN_MACOSX.
    fn minimum_in(text: &str) -> (u32, u32) {
        let mut command = "";
        let mut minimum = (11, 0);
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(key), Some(value)) = (words.next(), words.next()) else {
                continue;
            };
            if key == "cmd" {
                command = value;
            }
            let says = (command == "LC_BUILD_VERSION" && key == "minos")
                || (command == "LC_VERSION_MIN_MACOSX" && key == "version");
            if says {
                let mut parts = value.split('.').map(|p| p.parse().unwrap_or(0));
                let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
                minimum = minimum.max(version);
            }
        }
        minimum
    }

    /// Writes `to`, an .icns, from `from`: an .icns copied as it is, or a
    /// square picture drawn at the sizes macOS shows.
    fn make_icon(from: &Path, to: &Path) -> Result<()> {
        if !from.is_file() {
            return Err(format!("the icon {} is not there", from.display()).into());
        }
        if from.extension().is_some_and(|e| e == "icns") {
            std::fs::copy(from, to)?;
            return Ok(());
        }
        let set = to.with_extension("iconset");
        std::fs::create_dir_all(&set)?;
        for size in [16, 32, 128, 256, 512] {
            for (scale, suffix) in [(1, ""), (2, "@2x")] {
                let pixels = (size * scale).to_string();
                run_quiet(
                    Command::new("sips")
                        .args(["-s", "format", "png", "-z", &pixels, &pixels])
                        .arg(from)
                        .arg("--out")
                        .arg(set.join(format!("icon_{size}x{size}{suffix}.png"))),
                    "drawing the icon (sips)",
                )?;
            }
        }
        let made = run_checked(
            Command::new("iconutil")
                .args(["-c", "icns", "-o"])
                .arg(to)
                .arg(&set),
            "making the icon (iconutil)",
        );
        std::fs::remove_dir_all(&set)?;
        made
    }

    fn plist(about: &About, program: &str, icon: bool, minimum: (u32, u32)) -> String {
        let xml = bundle::xml;
        let icon = if icon {
            "    <key>CFBundleIconFile</key><string>icon</string>\n"
        } else {
            ""
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>English</string>
    <key>CFBundleExecutable</key><string>{program}</string>
    <key>CFBundleIdentifier</key><string>{id}</string>
    <key>CFBundleName</key><string>{name}</string>
    <key>CFBundleDisplayName</key><string>{name}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>CFBundleVersion</key><string>{version}</string>
{icon}    <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
    <key>LSMinimumSystemVersion</key><string>{major}.{minor}</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>{name} records from your audio input.</string>
</dict>
</plist>
"#,
            program = xml(program),
            id = xml(&about.id),
            name = xml(&about.name),
            version = xml(&about.version),
            major = minimum.0,
            minor = minimum.1,
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_libraries_a_program_links_are_read_from_otool() {
            let text = "/a/My DAW.app/x (architecture arm64):\n\
                \t@rpath/libhermesvm.dylib (compatibility version 0.0.0, current version 0.0.0)\n\
                \t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1.0.0)\n";
            assert_eq!(
                linked(text),
                ["@rpath/libhermesvm.dylib", "/usr/lib/libSystem.B.dylib"]
            );
        }

        #[test]
        fn the_oldest_macos_is_the_newest_any_part_asks_for() {
            let intel = "      cmd LC_VERSION_MIN_MACOSX\n  version 10.12\n      sdk 27.0\n";
            assert_eq!(minimum_in(intel), (11, 0));
            let both = format!(
                "{intel}      cmd LC_BUILD_VERSION\n    minos 13.3\n      sdk 27.0\n  version 1167.0\n"
            );
            assert_eq!(minimum_in(&both), (13, 3));
        }

        #[test]
        fn the_plist_names_the_app_and_asks_for_the_input() {
            let about = About {
                name: "Tom & Jo".into(),
                id: "com.acme.daw".into(),
                version: "1.2.0".into(),
            };
            let text = plist(&about, "daw", true, (11, 0));
            assert!(text.contains("<string>Tom &amp; Jo</string>"));
            assert!(text.contains("<key>CFBundleExecutable</key><string>daw</string>"));
            assert!(text.contains("CFBundleIconFile"));
            assert!(text.contains("<key>LSMinimumSystemVersion</key><string>11.0</string>"));
            assert!(text.contains("Tom &amp; Jo records from your audio input."));
            assert!(!plist(&about, "daw", false, (11, 0)).contains("CFBundleIconFile"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_named_after_its_package_until_it_says_otherwise() {
        let about = About::new(&Settings::default(), "my_first-daw", "0.1.0").unwrap();
        assert_eq!(about.name, "My First Daw");
        assert_eq!(about.id, "com.example.my-first-daw");
        let settings = Settings {
            name: Some("My DAW".into()),
            id: Some("com.you.my-daw".into()),
            icon: None,
        };
        let about = About::new(&settings, "my-daw", "0.1.0").unwrap();
        assert_eq!(
            (about.name.as_str(), about.id.as_str()),
            ("My DAW", "com.you.my-daw")
        );
    }

    #[test]
    fn names_and_ids_macos_cannot_use_are_refused() {
        let with = |name: Option<&str>, id: Option<&str>| Settings {
            name: name.map(Into::into),
            id: id.map(Into::into),
            icon: None,
        };
        for bad in ["", "a/b", "../x", "a:b"] {
            assert!(
                About::new(&with(Some(bad), None), "p", "1.0.0").is_err(),
                "{bad}"
            );
        }
        for bad in ["daw", "com.you.my daw", "com.you/daw"] {
            assert!(
                About::new(&with(None, Some(bad)), "p", "1.0.0").is_err(),
                "{bad}"
            );
        }
    }
}
