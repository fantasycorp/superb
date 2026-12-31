//! `superb bundle`, `install` and `dev`: build the editor and the
//! library, lay out one bundle per format, embed Hermes, sign, notarize,
//! check, install. A crate that is an app goes to [`app`].

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::app::{self, Settings};
use crate::plugin::Info;
#[cfg(target_os = "macos")]
use crate::run_quiet;
use crate::{check, on_path, run_checked, Options, Result};

/// One bundle made.
pub struct Made {
    pub format: &'static str,
    pub path: PathBuf,
    pub info: Info,
}

/// The crate to build, as `cargo metadata` sees it.
pub(crate) struct Crate {
    manifest: PathBuf,
    /// The plugin library's file stem (`drive_ui`); `None` in a crate that
    /// is no plugin.
    lib: Option<String>,
    /// The programs the crate builds.
    bins: Vec<String>,
    /// The program `cargo run` picks among several.
    default_run: Option<String>,
    /// Whether it is a Tauri app, which Tauri packs.
    tauri: bool,
    pub(crate) package: String,
    pub(crate) version: String,
    /// `[package.metadata.superb]`.
    pub(crate) settings: Settings,
    pub(crate) target_dir: PathBuf,
}

/// What to build of a crate.
#[derive(Clone, Copy)]
pub(crate) enum Product<'a> {
    /// The plugin's dynamic library, by file stem.
    Library(&'a str),
    /// A program, by name.
    Program(&'a str),
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    target_directory: PathBuf,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    manifest_path: PathBuf,
    targets: Vec<Target>,
    default_run: Option<String>,
    dependencies: Vec<Dependency>,
    metadata: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
}

/// Cargo, run from the crate's folder: its `.cargo/config.toml` (a shared
/// build folder, a linker) applies as it does to `cargo build` there.
fn cargo(manifest: &Path) -> Command {
    let mut c = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    if let Some(dir) = manifest.parent() {
        c.current_dir(dir);
    }
    c
}

impl Crate {
    fn at(dir: &Path) -> Result<Self> {
        let manifest = dir.join("Cargo.toml").canonicalize().map_err(|e| {
            format!(
                "{}: {e} (is it a plugin's or an app's crate?)",
                dir.join("Cargo.toml").display()
            )
        })?;
        let out = cargo(&manifest)
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(&manifest)
            .output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
        let meta: Metadata = serde_json::from_slice(&out.stdout)?;
        let package = meta
            .packages
            .iter()
            .find(|p| p.manifest_path == manifest)
            .or(meta.packages.first())
            .ok_or("no package")?;
        let of_kind = |kind: &'static str| {
            package
                .targets
                .iter()
                .filter(move |t| t.kind.iter().any(|k| k == kind))
        };
        let settings = package
            .metadata
            .as_ref()
            .and_then(|m| m.get("superb"))
            .map(|m| serde_json::from_value(m.clone()))
            .transpose()
            .map_err(|e| format!("[package.metadata.superb] in Cargo.toml: {e}"))?
            .unwrap_or_default();
        Ok(Self {
            lib: of_kind("cdylib").next().map(|t| t.name.replace('-', "_")),
            bins: of_kind("bin").map(|t| t.name.clone()).collect(),
            default_run: package.default_run.clone(),
            tauri: package.dependencies.iter().any(|d| d.name == "tauri"),
            package: package.name.clone(),
            version: package.version.clone(),
            settings,
            manifest,
            // A build folder set relative to a config file comes back as
            // `a/../../target`: made and resolved, it prints as a path.
            target_dir: std::fs::create_dir_all(&meta.target_directory)
                .and_then(|()| meta.target_directory.canonicalize())
                .unwrap_or(meta.target_directory),
        })
    }

    pub(crate) fn dir(&self) -> &Path {
        self.manifest.parent().unwrap_or(Path::new("."))
    }

    pub(crate) fn ui(&self) -> Option<PathBuf> {
        let ui = self.dir().join("ui");
        ui.join("package.json").is_file().then_some(ui)
    }

    /// Whether this is a program to pack, not a plugin.
    pub(crate) fn is_app(&self) -> bool {
        self.lib.is_none() && !self.bins.is_empty()
    }

    /// The plugin library's file stem, or why there is none.
    fn plugin(&self) -> Result<&str> {
        self.lib.as_deref().ok_or_else(|| {
            if self.is_app() {
                "this crate is an app, not a plugin: superb dev opens it, and superb bundle packs it"
                    .into()
            } else {
                format!(
                    "{}: a plugin is a dynamic library: add crate-type = [\"cdylib\", \"lib\"] under [lib]",
                    self.manifest.display()
                )
                .into()
            }
        })
    }

    /// The program an app is: the only one, or the one `cargo run` picks.
    pub(crate) fn program(&self) -> Result<String> {
        if self.tauri {
            return Err("this is a Tauri app, and Tauri packs it: cargo tauri build".into());
        }
        match (&self.default_run, self.bins.as_slice()) {
            (Some(name), _) => Ok(name.clone()),
            (None, [only]) => Ok(only.clone()),
            (None, several) => Err(format!(
                "which of {} is the app? Set default-run = \"{}\" under [package] in Cargo.toml",
                several.join(", "),
                several.first().map_or("name", String::as_str)
            )
            .into()),
        }
    }

    /// Builds `what` for `triple` (or the host) and returns its path.
    fn build(&self, what: Product, release: bool, triple: Option<&str>) -> Result<PathBuf> {
        let mut build = cargo(&self.manifest);
        build.arg("build");
        match what {
            Product::Library(_) => build.arg("--lib"),
            Product::Program(name) => build.args(["--bin", name]),
        };
        build.arg("--manifest-path").arg(&self.manifest);
        if release {
            build.arg("--release");
            // A shipped binary should not carry the build machine's paths
            // (panic locations name source files): home becomes `~`.
            if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
            {
                let mut flags = std::env::var("RUSTFLAGS").unwrap_or_default();
                flags.push_str(&format!(
                    " --remap-path-prefix={}=~",
                    home.to_string_lossy()
                ));
                build.env("RUSTFLAGS", flags.trim());
            }
        }
        if let Some(triple) = triple {
            build.args(["--target", triple]);
        }
        run_checked(&mut build, "cargo build").map_err(|e| match triple {
            Some(t) => format!("{e} (for {t}: rustup target add {t})").into(),
            None => e,
        })?;
        let mut dir = self.target_dir.clone();
        if let Some(triple) = triple {
            dir.push(triple);
        }
        dir.push(if release { "release" } else { "debug" });
        Ok(dir.join(match what {
            Product::Library(name) => format!(
                "{}{name}{}",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX
            ),
            Product::Program(name) => format!("{name}{}", std::env::consts::EXE_SUFFIX),
        }))
    }

    /// Builds the plugin library, as one universal binary when asked (macOS).
    fn library(&self, release: bool, universal: bool) -> Result<PathBuf> {
        self.product(Product::Library(self.plugin()?), release, universal)
    }

    /// Builds `what`, as one universal binary when asked (macOS).
    pub(crate) fn product(&self, what: Product, release: bool, universal: bool) -> Result<PathBuf> {
        if !universal {
            return self.build(what, release, None);
        }
        if !cfg!(target_os = "macos") {
            return Err("--universal is for macOS".into());
        }
        self.ready_for_universal()?;
        let arm = self.build(what, release, Some("aarch64-apple-darwin"))?;
        let intel = self.build(what, release, Some("x86_64-apple-darwin"))?;
        let out = self
            .target_dir
            .join("universal")
            .join(if release { "release" } else { "debug" });
        std::fs::create_dir_all(&out)?;
        let both = out.join(arm.file_name().ok_or("no file name")?);
        run_checked(
            Command::new("lipo")
                .arg("-create")
                .arg(&arm)
                .arg(&intel)
                .arg("-output")
                .arg(&both),
            "lipo",
        )?;
        Ok(both)
    }
}

impl Crate {
    /// What a universal build needs beyond a normal one: Rust's standard
    /// library for both Mac architectures (added here with rustup when one
    /// is missing), and for a React editor, a Hermes built for both.
    fn ready_for_universal(&self) -> Result<()> {
        let dir = self.manifest.parent().ok_or("no crate folder")?;
        let installed = Command::new("rustup")
            .args(["target", "list", "--installed"])
            .current_dir(dir)
            .output()
            .map_err(|_| "--universal needs rustup, to add Rust for both Mac architectures")?;
        let installed = String::from_utf8_lossy(&installed.stdout);
        for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
            if !installed.lines().any(|t| t.trim() == target) {
                println!("Adding Rust for {target} (once per toolchain)");
                run_checked(
                    Command::new("rustup")
                        .args(["target", "add", target])
                        .current_dir(dir),
                    "rustup target add",
                )?;
            }
        }
        if self.ui().is_some() {
            let lib = hermes_build().join("lib/libhermesvm.dylib");
            if !lib.is_file() {
                return Err("the React editor runs on Hermes, which is not here yet: \
                     run superb setup (once)"
                    .into());
            }
            let archs = Command::new("lipo").arg("-archs").arg(&lib).output();
            let archs = archs
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let both = ["arm64", "x86_64"]
                .iter()
                .all(|a| archs.split_whitespace().any(|x| x == *a));
            if !both {
                return Err(format!(
                    "the React editor runs on Hermes, and {} is built for {} only; \
                     superb setup --force gets it for Apple silicon and Intel (once)",
                    lib.display(),
                    archs.trim()
                )
                .into());
            }
        }
        Ok(())
    }
}

/// Installs what the React code in `ui/` depends on.
fn install_ui(ui: &Path) -> Result<()> {
    if !on_path("bun") {
        return Err(format!(
            "{} holds a React screen; building it needs Bun (https://bun.sh)",
            ui.display()
        )
        .into());
    }
    run_checked(
        Command::new("bun").arg("install").current_dir(ui),
        "bun install",
    )
}

/// Builds an app's screen into `ui/dist/app.js`.
pub(crate) fn build_app_ui(ui: &Path) -> Result<()> {
    install_ui(ui)?;
    run_checked(&mut app_screen(ui, "build")?, "building the screen")
}

/// What builds an app's screen (`does` is `build`), or keeps building it
/// on every save (`dev`): the script of that name in `ui/package.json`,
/// else `superb-editor` on `ui/app.tsx`.
fn app_screen(ui: &Path, does: &str) -> Result<Command> {
    let package: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(ui.join("package.json"))?)
            .map_err(|e| format!("{}: {e}", ui.join("package.json").display()))?;
    let mut bun = Command::new("bun");
    if package.pointer(&format!("/scripts/{does}")).is_some() {
        bun.args(["run", does]);
    } else if ui.join("app.tsx").is_file() {
        bun.args([
            "x",
            "superb-editor",
            does,
            "app.tsx",
            "--out",
            "dist/app.js",
        ]);
    } else {
        return Err(format!(
            "{}: no app.tsx, and package.json has no {does} script to run instead",
            ui.display()
        )
        .into());
    }
    bun.current_dir(ui);
    Ok(bun)
}

/// Builds the React editor in `ui/` into `ui/dist/editor.js`.
fn build_ui(ui: &Path) -> Result<()> {
    install_ui(ui)?;
    run_checked(
        Command::new("bun").args(["run", "build"]).current_dir(ui),
        "building the editor (bun run build)",
    )
}

/// Compiles `ui/dist/editor.js` to Hermes bytecode, `ui/dist/editor.hbc`,
/// which a release build of the plugin embeds (`superb::editor_js!`).
fn compile_ui(ui: &Path) -> Result<()> {
    let hermesc = hermes_build()
        .join("bin")
        .join(format!("hermesc{}", std::env::consts::EXE_SUFFIX));
    if !hermesc.is_file() {
        return Err(format!(
            "the React editor ships as Hermes bytecode, and {} is missing: run superb setup (once)",
            hermesc.display()
        )
        .into());
    }
    let dist = ui.join("dist");
    run_checked(
        Command::new(&hermesc)
            // -g1 keeps line numbers for errors; block scoping and classes
            // as the editor's runtime compiles source in debug builds.
            .args([
                "-emit-binary",
                "-O",
                "-g1",
                "-block-scoping",
                "-Xes6-class",
                "-out",
            ])
            .arg(dist.join("editor.hbc"))
            .arg(dist.join("editor.js")),
        "compiling the editor to bytecode (hermesc)",
    )
}

/// Builds the editor, and for a release build compiles it to bytecode.
fn build_editor(ui: &Path, release: bool) -> Result<()> {
    build_ui(ui)?;
    if release {
        compile_ui(ui)?;
    }
    Ok(())
}

/// Writes `ui/params.gen.ts`; true when it changed.
fn write_params(ui: &Path, info: &Info) -> Result<bool> {
    let path = ui.join("params.gen.ts");
    let ts = info.typescript();
    if std::fs::read_to_string(&path).ok().as_deref() == Some(ts.as_str()) {
        return Ok(false);
    }
    std::fs::write(&path, ts)?;
    Ok(true)
}

/// `superb bundle`: an app, or a plugin in each format.
pub fn bundle(opts: &Options) -> Result<()> {
    let krate = Crate::at(&opts.dir())?;
    if krate.is_app() {
        return app::pack(&krate, opts);
    }
    run(opts).map(|_| ())
}

/// Bundles a plugin.
pub fn run(opts: &Options) -> Result<Vec<Made>> {
    let krate = Crate::at(&opts.dir())?;
    krate.plugin()?;
    let release = !opts.flag("--debug");
    let universal = opts.flag("--universal");
    let scratch = krate.target_dir.join("superb-probe");

    // The editor first: the library embeds it.
    let ui = krate.ui();
    if let Some(ui) = &ui {
        build_editor(ui, release)?;
    }
    let mut library = krate.library(release, universal)?;
    let mut info = Info::read(&library, &scratch)?;
    if let Some(ui) = &ui {
        // New or renamed parameters: the editor's table changes, so the
        // editor and the library that embeds it are built again.
        if write_params(ui, &info)? {
            build_editor(ui, release)?;
            library = krate.library(release, universal)?;
            info = Info::read(&library, &scratch)?;
        }
    }

    let wanted: Vec<String> = match opts.value("--format") {
        Some(list) => list.split(',').map(|f| f.trim().to_lowercase()).collect(),
        None => info.formats.clone(),
    };
    let out = opts
        .value("--out")
        .map_or_else(|| krate.target_dir.join("bundles"), PathBuf::from);
    std::fs::create_dir_all(&out)?;

    let mut made = Vec::new();
    for format in wanted {
        let format: &'static str = match format.as_str() {
            "vst3" => "vst3",
            "au" | "component" => "au",
            "clap" => "clap",
            other => return Err(format!("no format '{other}': vst3, au or clap").into()),
        };
        if !info.exports(format) {
            return Err(format!(
                "the plugin does not export {format}: enable superb's {format}-export feature"
            )
            .into());
        }
        if format == "au" && !cfg!(target_os = "macos") {
            continue;
        }
        let path = layout(&out, format, &info, &library, release)?;
        made.push(Made {
            format,
            path,
            info: info.clone(),
        });
    }

    #[cfg(target_os = "macos")]
    {
        let signing = Signing::from(opts);
        for bundle in &made {
            sign(&bundle.path, &signing.identity, None)?;
            if let Some(profile) = &signing.profile {
                notarize(&bundle.path, &signing.identity, profile)?;
            }
        }
    }

    for bundle in &made {
        println!("{}  ({})", bundle.path.display(), bundle.format);
    }
    if info.vendor == "Superb" {
        eprintln!(
            "note: the vendor is still \"Superb\": hosts list this plugin under Superb. \
             Set Info::vendor and, for Audio Units, Info::au(manufacturer, subtype) before shipping."
        );
    }
    if !opts.flag("--no-check") {
        for bundle in &made {
            if bundle.format != "au" {
                check::load_and_play(&bundle.path, bundle.format, &bundle.info)?;
            }
        }
    }
    Ok(made)
}

/// Lays `library` out as a bundle of `format` in `out`, replacing an
/// older one. A release build's editor is bytecode, so it ships with the
/// runtime-only Hermes.
fn layout(out: &Path, format: &str, info: &Info, library: &Path, release: bool) -> Result<PathBuf> {
    let name = &info.name;
    let extension = if format == "au" { "component" } else { format };
    let bundle = out.join(format!("{name}.{extension}"));
    if bundle.exists() {
        if bundle.is_dir() {
            std::fs::remove_dir_all(&bundle)?;
        } else {
            std::fs::remove_file(&bundle)?;
        }
    }
    // Hermes travels in the bundle on macOS only.
    #[cfg(not(target_os = "macos"))]
    let _ = release;
    // A CLAP plugin outside macOS is the library itself.
    if format == "clap" && !cfg!(target_os = "macos") {
        std::fs::copy(library, &bundle)?;
        return Ok(bundle);
    }
    let contents = bundle.join("Contents");
    let arch = std::env::consts::ARCH;
    let binary = if cfg!(target_os = "macos") {
        contents.join("MacOS").join(name)
    } else if cfg!(windows) {
        let arch = if arch == "aarch64" { "arm64" } else { arch };
        contents
            .join(format!("{arch}-win"))
            .join(format!("{name}.vst3"))
    } else {
        contents
            .join(format!("{arch}-linux"))
            .join(format!("{name}.so"))
    };
    std::fs::create_dir_all(binary.parent().ok_or("no parent")?)?;
    std::fs::copy(library, &binary).map_err(|e| format!("{}: {e}", library.display()))?;
    if cfg!(target_os = "macos") {
        std::fs::write(contents.join("Info.plist"), plist(format, info))?;
        std::fs::write(contents.join("PkgInfo"), "BNDL????")?;
        #[cfg(target_os = "macos")]
        {
            let frameworks = contents.join("Frameworks");
            let hermes = if release { Hermes::Lean } else { Hermes::Full };
            hermes_beside(&binary, &[&frameworks], hermes)?;
        }
    }
    Ok(bundle)
}

/// Escapes text for a property list.
pub(crate) fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn plist(format: &str, info: &Info) -> String {
    let name = xml(&info.name);
    let version = xml(&info.version);
    let id = xml(&info.bundle_id(if format == "au" { "component" } else { format }));
    let components = match (&info.au, format) {
        (Some(au), "au") => format!(
            r#"    <key>AudioComponents</key>
    <array>
        <dict>
            <key>type</key><string>{}</string>
            <key>subtype</key><string>{}</string>
            <key>manufacturer</key><string>{}</string>
            <key>name</key><string>{}: {name}</string>
            <key>description</key><string>{name}</string>
            <key>version</key><integer>{}</integer>
            <key>factoryFunction</key><string>SuperbAUFactory</string>
            <key>sandboxSafe</key><true/>
        </dict>
    </array>
"#,
            xml(&au.kind),
            xml(&au.subtype),
            xml(&au.manufacturer),
            xml(&info.vendor),
            info.version_number()
        ),
        _ => String::new(),
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>English</string>
    <key>CFBundleExecutable</key><string>{name}</string>
    <key>CFBundleIdentifier</key><string>{id}</string>
    <key>CFBundleName</key><string>{name}</string>
    <key>CFBundlePackageType</key><string>BNDL</string>
    <key>CFBundleSignature</key><string>????</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>CFBundleVersion</key><string>{version}</string>
{components}</dict>
</plist>
"#
    )
}

/// Where Hermes is: `$HERMES_BUILD` or `~/.superb/hermes/build`.
fn hermes_build() -> PathBuf {
    std::env::var_os("HERMES_BUILD").map_or_else(
        || {
            let home = std::env::var_os("HOME").unwrap_or_default();
            Path::new(&home).join(".superb/hermes/build")
        },
        PathBuf::from,
    )
}

/// The `LC_RPATH` entries of `binary`.
#[cfg(target_os = "macos")]
fn rpaths(binary: &Path) -> Result<Vec<String>> {
    let out = Command::new("otool").arg("-l").arg(binary).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut paths = Vec::new();
    let mut in_rpath = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("cmd ") {
            in_rpath = line == "cmd LC_RPATH";
        } else if in_rpath {
            if let Some(rest) = line.strip_prefix("path ") {
                let path = rest.split(" (offset").next().unwrap_or(rest).trim();
                paths.push(path.to_string());
                in_rpath = false;
            }
        }
    }
    Ok(paths)
}

/// Removes every absolute (build-machine) rpath from `binary`.
///
/// `otool` lists a universal binary's rpaths once per architecture, and one
/// `-delete_rpath` removes a path from every architecture, so each distinct
/// path is deleted once per round; a path the linker recorded twice in one
/// architecture goes in a later round.
#[cfg(target_os = "macos")]
fn drop_build_rpaths(binary: &Path) -> Result<()> {
    for _ in 0..8 {
        let mut left: Vec<String> = rpaths(binary)?
            .into_iter()
            .filter(|p| p.starts_with('/'))
            .collect();
        left.sort();
        left.dedup();
        if left.is_empty() {
            return Ok(());
        }
        for old in left {
            let mut tool = Command::new("install_name_tool");
            tool.arg("-delete_rpath").arg(&old).arg(binary);
            run_quiet(&mut tool, "install_name_tool")?;
        }
    }
    Err(format!(
        "{}: build-machine rpaths would not go away",
        binary.display()
    )
    .into())
}

/// Which Hermes a bundle carries.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hermes {
    /// `libhermesvm`, which the plugin links: compiles JavaScript source
    /// (a debug build's editor).
    Full,
    /// `libhermes_lean`, the runtime-only Hermes: smaller, and runs only
    /// bytecode (a release build's editor, `ui/dist/editor.hbc`).
    Lean,
}

#[cfg(target_os = "macos")]
impl Hermes {
    /// The library's file name, and its folder in the Hermes build.
    fn library(self) -> (&'static str, &'static str) {
        match self {
            Hermes::Full => ("libhermesvm.dylib", "lib"),
            Hermes::Lean => ("libhermes_lean.dylib", "API/hermes"),
        }
    }
}

/// Makes `binary` self-contained: drops build-machine rpaths and its build
/// path install name, and when it links Hermes (a React editor) copies
/// `hermes` and `libjsi` into `frameworks` (or beside it when none is
/// given), points the binary at them and its rpath there. The two Hermes
/// libraries export the same API, so a binary linked against
/// `libhermesvm` runs on `libhermes_lean`.
#[cfg(target_os = "macos")]
pub fn hermes_beside(binary: &Path, frameworks: &[&Path], hermes: Hermes) -> Result<()> {
    let name = binary.file_name().ok_or("no file name")?.to_string_lossy();
    drop_build_rpaths(binary)?;
    let mut tool = Command::new("install_name_tool");
    tool.arg("-id").arg(format!("@rpath/{name}"));
    let deps = Command::new("otool").arg("-L").arg(binary).output()?;
    let links_hermes = String::from_utf8_lossy(&deps.stdout).contains("libhermesvm");
    if links_hermes {
        let (dir, rpath) = match frameworks.first() {
            Some(dir) => (dir.to_path_buf(), "@loader_path/../Frameworks"),
            None => (
                binary.parent().ok_or("no parent")?.to_path_buf(),
                "@loader_path",
            ),
        };
        std::fs::create_dir_all(&dir)?;
        let build = hermes_build();
        let (vm, vm_dir) = hermes.library();
        for (sub, lib) in [(vm_dir, vm), ("jsi", "libjsi.dylib")] {
            let src = build.join(sub).join(lib);
            if !src.is_file() {
                return Err(format!(
                    "{} links Hermes, but {} is missing: run superb setup",
                    binary.display(),
                    src.display()
                )
                .into());
            }
            let dst = dir.join(lib);
            std::fs::copy(&src, &dst)?;
            drop_build_rpaths(&dst)?;
            let mut fix = Command::new("install_name_tool");
            fix.arg("-id").arg(format!("@rpath/{lib}"));
            fix.arg(&dst);
            run_quiet(&mut fix, "install_name_tool")?;
        }
        if hermes == Hermes::Lean {
            tool.arg("-change")
                .arg("@rpath/libhermesvm.dylib")
                .arg(format!("@rpath/{vm}"));
        }
        if !rpaths(binary)?.iter().any(|p| p == rpath) {
            tool.arg("-add_rpath").arg(rpath);
        }
    }
    tool.arg(binary);
    run_quiet(&mut tool, "install_name_tool")
}

/// How to sign, from the options or the environment.
#[cfg(target_os = "macos")]
pub(crate) struct Signing {
    /// A Developer ID, or `-` for ad hoc.
    pub(crate) identity: String,
    /// The notarytool keychain profile, to notarize.
    pub(crate) profile: Option<String>,
}

#[cfg(target_os = "macos")]
impl From<&Options> for Signing {
    fn from(opts: &Options) -> Self {
        let pick = |option: &str, var: &str| {
            opts.value(option)
                .map(String::from)
                .or_else(|| std::env::var(var).ok())
        };
        Self {
            identity: pick("--sign", "SUPERB_SIGN_IDENTITY").unwrap_or_else(|| "-".into()),
            profile: pick("--notarize", "SUPERB_NOTARY_PROFILE"),
        }
    }
}

/// Signs a bundle's libraries, then the bundle: ad hoc with `-`, else with
/// a Developer ID, the hardened runtime and a secure timestamp (what
/// notarization asks for). `entitlements` are what the hardened runtime
/// lets an app do; a plugin has none, its host's apply.
#[cfg(target_os = "macos")]
pub(crate) fn sign(bundle: &Path, identity: &str, entitlements: Option<&Path>) -> Result<()> {
    let codesign = |path: &Path| {
        let mut c = Command::new("codesign");
        c.args(["--force", "--sign", identity]);
        if identity != "-" {
            c.args(["--timestamp", "--options", "runtime"]);
        }
        if let Some(file) = entitlements.filter(|_| path == bundle) {
            c.arg("--entitlements").arg(file);
        }
        c.arg(path);
        run_quiet(&mut c, &format!("codesign {}", path.display()))
    };
    let frameworks = bundle.join("Contents/Frameworks");
    if frameworks.is_dir() {
        for entry in std::fs::read_dir(&frameworks)? {
            codesign(&entry?.path())?;
        }
    }
    codesign(bundle)?;
    run_quiet(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(bundle),
        "codesign --verify",
    )
}

/// Sends a bundle to Apple's notary service and staples the ticket.
#[cfg(target_os = "macos")]
pub(crate) fn notarize(bundle: &Path, identity: &str, profile: &str) -> Result<()> {
    if identity == "-" {
        return Err(
            "notarizing needs a Developer ID: pass --sign \"Developer ID Application: ...\"".into(),
        );
    }
    let zip = bundle.with_extension("zip");
    run_checked(
        Command::new("ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(bundle)
            .arg(&zip),
        "zipping for notarization",
    )?;
    let result = run_checked(
        Command::new("xcrun")
            .args(["notarytool", "submit"])
            .arg(&zip)
            .args(["--keychain-profile", profile, "--wait"]),
        "xcrun notarytool submit",
    );
    let _ = std::fs::remove_file(&zip);
    result?;
    run_checked(
        Command::new("xcrun")
            .args(["stapler", "staple"])
            .arg(bundle),
        "xcrun stapler staple",
    )
}

/// The folder a host scans for `format` plugins, for this user.
fn plugin_folder(format: &str) -> Result<PathBuf> {
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or("no home folder")
    };
    Ok(if cfg!(target_os = "macos") {
        home()?.join("Library/Audio/Plug-Ins").join(match format {
            "vst3" => "VST3",
            "au" => "Components",
            _ => "CLAP",
        })
    } else if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("no LOCALAPPDATA")?;
        PathBuf::from(local)
            .join("Programs/Common")
            .join(if format == "vst3" { "VST3" } else { "CLAP" })
    } else {
        home()?.join(if format == "vst3" { ".vst3" } else { ".clap" })
    })
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

/// `superb install`: copies the bundles into this user's plugin
/// folders; an Audio Unit is then checked with `auval`.
pub fn install(made: &[Made]) -> Result<()> {
    for bundle in made {
        let folder = plugin_folder(bundle.format)?;
        std::fs::create_dir_all(&folder)?;
        let dest = folder.join(bundle.path.file_name().ok_or("no file name")?);
        if dest.is_dir() {
            std::fs::remove_dir_all(&dest)?;
        } else if dest.exists() {
            std::fs::remove_file(&dest)?;
        }
        copy_tree(&bundle.path, &dest)?;
        println!("installed {}", dest.display());
        if bundle.format == "au" {
            // The registrar caches components; it restarts on its own and
            // reads the folder again.
            let _ = Command::new("killall")
                .args(["-9", "AudioComponentRegistrar"])
                .output();
            check::auval(&bundle.info)?;
        }
    }
    Ok(())
}

/// `superb dev`: writes the editor's parameter table from the plugin as
/// it is now, builds the editor, keeps rebuilding it as files in `ui/`
/// change, and runs the crate's `dev` example (a window around the editor)
/// with `SUPERB_EDITOR_JS` pointing at the build, which the editor reloads
/// whenever it changes. When the Rust changes it builds again, writes the
/// parameter table and opens the window anew; a build that fails leaves
/// the window as it was. Ends when the window is closed. With
/// `--ableton`, [`dev_in_ableton`] instead; in an app's crate, [`dev_app`].
pub fn dev(opts: &Options) -> Result<()> {
    if opts.flag("--ableton") {
        return dev_in_ableton(opts);
    }
    let krate = Crate::at(&opts.dir())?;
    if krate.is_app() {
        return dev_app(&krate);
    }
    krate.plugin()?;
    let ui = krate
        .ui()
        .ok_or("superb dev needs a React editor in ui/ (superb plugin new NAME makes one)")?;
    let mut stamp = rust_stamp(krate.dir());
    // The editor first: a debug build embeds it, so a crate whose editor
    // was never built does not compile. The watcher is up before the
    // parameter table is written, so it picks up a new one.
    build_ui(&ui)?;
    let _watch = watch(Command::new("bun").args(["run", "dev"]).current_dir(&ui))?;
    let mut program = build_dev(&krate, &ui)?;
    let js = ui.join("dist/editor.js").canonicalize()?;
    let mut window = open_dev(&krate, &program, &js)?;
    println!("Saving a file in ui/ reloads the editor; changing the Rust opens it again.");
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Some(status) = window.0.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err("the dev window failed".into())
            };
        }
        let now = rust_stamp(krate.dir());
        if now == stamp {
            continue;
        }
        // Taken before building: a save while it builds builds once more.
        stamp = now;
        println!("The Rust changed: building again");
        // Windows does not let a running program be replaced.
        if cfg!(windows) {
            drop(window);
            program = loop {
                match build_dev(&krate, &ui) {
                    Ok(program) => break program,
                    Err(e) => eprintln!("superb dev: {e}; save a change to try again"),
                }
                while rust_stamp(krate.dir()) == stamp {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                stamp = rust_stamp(krate.dir());
            };
        } else {
            match build_dev(&krate, &ui) {
                Ok(new) => program = new,
                Err(e) => {
                    eprintln!("superb dev: {e}; the window still runs the last build");
                    continue;
                }
            }
            drop(window);
        }
        window = open_dev(&krate, &program, &js)?;
    }
}

/// `superb dev` in an app's crate: builds the screen, keeps rebuilding it
/// as files in `ui/` change (a debug build of the app reloads it), and runs
/// the app. The window may hold work, so nothing here closes it: after a
/// Rust change the new build opens once the person closes the old one, and
/// what the app does after `App::run`, such as saving, is done by then.
/// Ends when the window is closed with no change waiting.
fn dev_app(krate: &Crate) -> Result<()> {
    let name = krate.program()?;
    let ui = krate
        .ui()
        .ok_or("superb dev needs a React screen in ui/ (superb daw new NAME makes one)")?;
    let mut stamp = rust_stamp(krate.dir());
    // The screen first: `app_js!` reads it while the program compiles.
    build_app_ui(&ui)?;
    let _watch = watch(&mut app_screen(&ui, "dev")?)?;
    let build = || krate.product(Product::Program(&name), false, false);
    let open = |program: &Path| -> Result<std::process::Child> {
        with_hermes(Command::new(program).current_dir(krate.dir()))?
            .spawn()
            .map_err(|e| format!("{}: {e}", program.display()).into())
    };
    let mut window = open(&build()?)?;
    println!("Saving a file in ui/ reloads the screen. Close the window to stop.");
    let mut changed = false;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Some(status) = window.try_wait()? {
            if !changed {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("{name} failed").into())
                };
            }
            // Again: Windows does not let a running program be replaced,
            // and the build made while it ran may have failed.
            let program = loop {
                stamp = rust_stamp(krate.dir());
                match build() {
                    Ok(program) => break program,
                    Err(e) => eprintln!("superb dev: {e}; save a change to try again"),
                }
                while rust_stamp(krate.dir()) == stamp {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            };
            changed = false;
            window = open(&program)?;
            continue;
        }
        let now = rust_stamp(krate.dir());
        if now == stamp {
            continue;
        }
        // Taken before building: a save while it builds builds once more.
        stamp = now;
        changed = true;
        println!("The Rust changed: building");
        match build() {
            Ok(_) => println!("Built. Close the window, and it opens again with the change."),
            Err(e) => eprintln!("superb dev: {e}; the window still runs the last build"),
        }
    }
}

/// Builds the plugin and its `dev` example, and writes `params.gen.ts`
/// from the plugin. Returns the example's program.
fn build_dev(krate: &Crate, ui: &Path) -> Result<PathBuf> {
    let info = Info::read(
        &krate.library(false, false)?,
        &krate.target_dir.join("superb-probe"),
    )?;
    let out = cargo(&krate.manifest)
        .args(["build", "--example", "dev", "--manifest-path"])
        .arg(&krate.manifest)
        .arg("--message-format=json-render-diagnostics")
        .stderr(std::process::Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err("building the dev window failed (does the crate have examples/dev.rs?)".into());
    }
    let program = built_example(&String::from_utf8_lossy(&out.stdout), "dev")
        .ok_or("cargo built no dev example")?;
    // Last: a build that fails leaves the editor's table alone.
    write_params(ui, &info)?;
    Ok(program)
}

/// The program of example `name` in what `cargo build
/// --message-format=json` printed.
fn built_example(messages: &str, name: &str) -> Option<PathBuf> {
    #[derive(Deserialize)]
    struct Message {
        target: Option<Target>,
        executable: Option<PathBuf>,
    }
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Message>(line).ok())
        .find(|m| {
            m.target
                .as_ref()
                .is_some_and(|t| t.name == name && t.kind.iter().any(|k| k == "example"))
        })?
        .executable
}

/// Tells a program where Hermes is: it is started here, not by `cargo
/// run`, so nothing else does. `superb setup` put it there.
fn with_hermes(program: &mut Command) -> Result<&mut Command> {
    let build = hermes_build();
    let var = if cfg!(target_os = "macos") {
        "DYLD_FALLBACK_LIBRARY_PATH"
    } else if cfg!(windows) {
        "PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let mut paths = vec![build.join("lib"), build.join("jsi")];
    if let Some(old) = std::env::var_os(var) {
        paths.extend(std::env::split_paths(&old));
    }
    Ok(program.env(var, std::env::join_paths(paths)?))
}

/// Runs the `dev` example's window, drawing the editor built at `js`.
fn open_dev(krate: &Crate, program: &Path, js: &Path) -> Result<Killed> {
    let mut window = Command::new(program);
    window.current_dir(krate.dir()).env("SUPERB_EDITOR_JS", js);
    with_hermes(&mut window)?
        .spawn()
        .map(Killed)
        .map_err(|e| format!("{}: {e}", program.display()).into())
}

/// Starts what rebuilds a screen on every save (`bun run dev` in `ui/`). It
/// reads a pipe from here and stops when that closes, so it never outlives
/// this process.
fn watch(rebuilds: &mut Command) -> Result<Killed> {
    rebuilds
        .env("SUPERB_DEV_PIPE", "1")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map(Killed)
        .map_err(|e| format!("bun: {e}").into())
}

/// Ableton Live's bundle id, the same for every edition and version.
const LIVE: &str = "com.ableton.live";

/// `superb dev --ableton`: builds a debug plugin, installs it into this
/// user's plugin folders and opens Ableton Live, then keeps the editor
/// rebuilding as files in `ui/` change, until stopped. A debug build's
/// editor runs from `ui/dist/editor.js` on disk and reloads it, inside Live
/// too. A Rust change needs Live quit and the command run again: Live keeps
/// the first build it loaded until it quits.
fn dev_in_ableton(opts: &Options) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err(
            "--ableton opens Live on macOS; elsewhere run superb install --debug, then open Live"
                .into(),
        );
    }
    let debug = opts.with_flag("--debug");
    let krate = Crate::at(&opts.dir())?;
    let made = run(&debug)?;
    install(&made)?;
    let info = &made.first().ok_or("no bundle was made")?.info;
    let (name, vendor) = (info.name.clone(), info.vendor.clone());

    let running = Command::new("pgrep")
        .args(["-x", "Live"])
        .output()
        .is_ok_and(|o| o.status.success());
    let opened = Command::new("open")
        .args(["-b", LIVE])
        .status()
        .is_ok_and(|s| s.success());
    if !opened {
        return Err(format!(
            "{name} is installed, but Ableton Live would not open (bundle id {LIVE}): is it installed?"
        )
        .into());
    }
    if running {
        println!("Live was already open: quit and reopen it to be sure it runs this build.");
    } else {
        println!("Opening Live: add {name} from Plug-Ins > {vendor} to a track.");
    }
    println!("After a Rust change, quit Live and run this command again.");

    let Some(ui) = krate.ui() else {
        return Ok(());
    };
    println!("Saving a file in ui/ reloads the editor inside Live. Ctrl-C stops.");
    let mut watch = watch(Command::new("bun").args(["run", "dev"]).current_dir(&ui))?;
    // Held here: waiting on a child closes its input, which stops this one.
    let _pipe = watch.0.stdin.take();
    let status = watch.0.wait()?;
    Err(format!("bun run dev stopped ({status})").into())
}

/// A child process stopped when this is dropped.
struct Killed(std::process::Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// When the crate's Rust last changed: the newest of `Cargo.toml`,
/// `build.rs` and everything under `src/` and `examples/`.
fn rust_stamp(dir: &Path) -> Option<std::time::SystemTime> {
    fn newest(path: &Path, best: &mut Option<std::time::SystemTime>) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if meta.is_dir() {
            for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
                newest(&entry.path(), best);
            }
        } else if let Ok(time) = meta.modified() {
            *best = (*best).max(Some(time));
        }
    }
    let mut best = None;
    for part in ["Cargo.toml", "build.rs", "src", "examples"] {
        newest(&dir.join(part), &mut best);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_under_src_moves_the_rust_stamp() {
        let dir = std::env::temp_dir().join(format!("superb-stamp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        let before = rust_stamp(&dir);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("src/deep/lib.rs"), "// new").unwrap();
        assert!(rust_stamp(&dir) > before);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_dev_example_is_found_in_what_cargo_printed() {
        let messages = concat!(
            r#"{"reason":"compiler-artifact","target":{"name":"dev","kind":["lib"]},"executable":null}"#,
            "\nnot json\n",
            r#"{"reason":"compiler-artifact","target":{"name":"dev","kind":["example"]},"executable":"/t/examples/dev"}"#,
            "\n",
            r#"{"reason":"build-finished","success":true}"#,
        );
        let found = built_example(messages, "dev");
        assert_eq!(found, Some(PathBuf::from("/t/examples/dev")));
        assert_eq!(built_example(messages, "other"), None);
    }

    /// A universal library lists its rpath once per architecture, and the
    /// linker can record one path twice: every copy must go.
    #[cfg(target_os = "macos")]
    #[test]
    fn build_rpaths_leave_a_universal_library() {
        let dir = std::env::temp_dir().join(format!("superb-rpath-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("empty.c");
        std::fs::write(&src, "int superb_rpath_probe(void) { return 0; }\n").unwrap();
        let lib = dir.join("libprobe.dylib");
        let built = Command::new("clang")
            .args(["-dynamiclib", "-arch", "arm64", "-arch", "x86_64"])
            .args([
                "-Wl,-rpath,/opt/superb/build",
                "-Wl,-rpath,/opt/superb/build",
            ])
            .args(["-Wl,-rpath,@loader_path"])
            .arg("-o")
            .arg(&lib)
            .arg(&src)
            .status();
        if !built.is_ok_and(|s| s.success()) {
            eprintln!("skipped: clang cannot build a universal library here");
            return;
        }
        assert!(rpaths(&lib)
            .unwrap()
            .iter()
            .any(|p| p == "/opt/superb/build"));
        drop_build_rpaths(&lib).unwrap();
        let left = rpaths(&lib).unwrap();
        assert!(
            !left.is_empty() && left.iter().all(|p| p == "@loader_path"),
            "{left:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_audio_unit_plist_carries_its_codes_and_vendor() {
        let info: Info = serde_json::from_str(
            r#"{"name":"Drive & Co","id":"com.acme.drive","vendor":"Acme","version":"1.2.0",
                "kind":"effect","formats":["au"],"au":{"type":"aufx","subtype":"Drv1","manufacturer":"Acme"}}"#,
        )
        .unwrap();
        let au = plist("au", &info);
        assert!(au.contains("<string>Acme: Drive &amp; Co</string>"));
        assert!(au.contains("<key>subtype</key><string>Drv1</string>"));
        assert!(au.contains("<integer>66048</integer>"));
        assert!(au.contains("com.acme.drive.component"));
        assert!(!plist("vst3", &info).contains("AudioComponents"));
    }
}
