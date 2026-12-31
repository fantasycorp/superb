//! `superb plugin new`, a plugin crate with a React editor, and `superb
//! app new`, a DAW with a React screen. Both run and bundle as they are.

use std::path::{Path, PathBuf};

use crate::app::title;
use crate::{Options, Result};

/// The `@fantasycorp/superb` releases a new editor takes from npm: the one
/// this CLI was released with, and its fixes.
const REACT: &str = "^0.3.0";

/// Where `superb` comes from in a new crate.
enum Source {
    /// A checkout of the repository (`--superb-path`).
    Path(PathBuf),
    /// crates.io, at this CLI's own version: superb and superb-cli
    /// release together.
    Registry,
}

impl Source {
    fn from(opts: &Options) -> Result<Self> {
        Ok(match opts.value("--superb-path") {
            Some(path) => Source::Path(Path::new(path).canonicalize()?),
            None => Source::Registry,
        })
    }

    fn rust(&self) -> String {
        match self {
            Source::Path(root) => format!("path = {:?}", root.display().to_string()),
            Source::Registry => format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
        }
    }

    fn react(&self) -> String {
        match self {
            Source::Path(root) => format!(
                "file:{}",
                root.join("packages/react")
                    .display()
                    .to_string()
                    .replace('\\', "/")
            ),
            Source::Registry => REACT.into(),
        }
    }
}

/// What the new plugin is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Template {
    Effect,
    Instrument,
    NoteEffect,
}

/// A display name as a crate name: lower case, words joined by `-`. None
/// when it has no letters or starts with something else.
fn package_name(shown: &str) -> Option<String> {
    let mut out = String::new();
    for c in shown.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if (c == '-' || c == '_' || c.is_whitespace())
            && !out.is_empty()
            && !out.ends_with('-')
        {
            out.push(if c == '_' { '_' } else { '-' });
        }
    }
    let out = out.trim_end_matches(['-', '_']).to_string();
    out.starts_with(|c: char| c.is_ascii_alphabetic())
        .then_some(out)
}

/// What a new crate is called, and where it goes.
#[derive(Debug, PartialEq, Eq)]
struct Names {
    /// What people see: `Tape Drive`.
    title: String,
    /// The crate, and its folder: `tape-drive`.
    package: String,
    dir: PathBuf,
}

impl Names {
    /// From what was typed: a name, or a path ending in one.
    fn new(typed: &str) -> Result<Self> {
        let given = PathBuf::from(typed);
        let shown = given
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("the name must end in a folder name")?
            .trim();
        // It is written into Rust, TOML and TSX as it is.
        if shown.contains(['"', '\\', '{', '}', '<', '>']) {
            return Err(format!("{shown}: a name cannot hold \" \\ {{ }} < or >").into());
        }
        let package = package_name(shown)
            .ok_or_else(|| format!("{shown}: a name needs letters, and starts with one"))?;
        Ok(Self {
            title: if shown == package {
                title(&package)
            } else {
                shown.into()
            },
            dir: given.with_file_name(&package),
            package,
        })
    }

    /// Writes `files`, each a path in the new folder and its text. Refuses
    /// a folder that is already there.
    fn write(&self, files: &[(&str, String)]) -> Result<()> {
        if self.dir.exists() {
            return Err(format!("{} already exists", self.dir.display()).into());
        }
        for (path, text) in files {
            let path = self.dir.join(path);
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(path, text)?;
        }
        Ok(())
    }
}

const GITIGNORE: &str = "/target\nnode_modules/\nui/dist/\n";

/// `superb plugin new NAME [--instrument | --note-effect] [--vendor NAME]
/// [--superb-path PATH]`.
pub fn plugin(opts: &Options) -> Result<()> {
    let name = opts
        .positional
        .first()
        .ok_or("name the plugin: superb plugin new \"Tape Drive\"")?;
    let names = Names::new(name)?;
    let source = Source::from(opts)?;
    let template = match (opts.flag("--instrument"), opts.flag("--note-effect")) {
        (true, true) => return Err("--instrument or --note-effect, not both".into()),
        (true, false) => Template::Instrument,
        (false, true) => Template::NoteEffect,
        (false, false) => Template::Effect,
    };
    let vendor = opts.value("--vendor").unwrap_or("Your Company");
    let package = &names.package;
    let ty = type_name(package);
    let lib = package.replace('-', "_");

    names.write(&[
        ("Cargo.toml", cargo_toml(package, &source)),
        (
            "src/lib.rs",
            lib_rs(&ty, &names.title, vendor, &lib, template),
        ),
        (".gitignore", GITIGNORE.into()),
        ("examples/dev.rs", dev_rs(&ty, &lib)),
        // Every plugin gets a React editor in ui/.
        (
            "ui/package.json",
            package_json(&format!("{package}-editor"), "editor.tsx", &source),
        ),
        ("ui/tsconfig.json", TSCONFIG.into()),
        ("ui/editor.tsx", editor_tsx(template)),
        ("ui/params.gen.ts", params_ts(template)),
    ])?;
    println!(
        "Made {} ({}).",
        names.dir.display(),
        match template {
            Template::Effect => "an effect",
            Template::Instrument => "an instrument",
            Template::NoteEffect => "a note effect",
        }
    );
    println!("  cd {} && superb bundle", names.dir.display());
    println!("  superb dev     the editor in a window, reloading on save");
    println!("  (React editors run on Hermes: superb setup, once per machine)");
    Ok(())
}

/// `superb daw new NAME [--superb-path PATH]`.
pub fn daw(opts: &Options) -> Result<()> {
    let name = opts
        .positional
        .first()
        .ok_or("name the DAW: superb daw new \"My DAW\"")?;
    let names = Names::new(name)?;
    let source = Source::from(opts)?;
    names.write(&[
        ("Cargo.toml", app_toml(&names, &source)),
        ("src/main.rs", main_rs(&names.title)),
        (".gitignore", GITIGNORE.into()),
        (
            "ui/package.json",
            package_json(
                &format!("{}-ui", names.package),
                "app.tsx --out dist/app.js",
                &source,
            ),
        ),
        ("ui/tsconfig.json", TSCONFIG.into()),
        ("ui/app.tsx", APP_TSX.into()),
    ])?;
    println!("Made {} (a DAW).", names.dir.display());
    println!("  cd {} && superb dev", names.dir.display());
    println!("  superb bundle  packs it to give to people (macOS)");
    println!("  (its screen runs on Hermes: superb setup, once per machine)");
    Ok(())
}

fn type_name(package: &str) -> String {
    title(package).replace(' ', "")
}

fn cargo_toml(package: &str, source: &Source) -> String {
    format!(
        r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
# A plugin is a dynamic library a host loads; "lib" lets examples use it too.
crate-type = ["cdylib", "lib"]

[dependencies]
# plugin: export_plugin! in every format. ui: the React editor in ui/, drawn natively (Hermes, from `superb setup`).
superb = {{ {}, features = ["plugin", "ui"] }}

[profile.release]
lto = "thin"
"#,
        source.rust()
    )
}

fn app_toml(names: &Names, source: &Source) -> String {
    let Names { title, package, .. } = names;
    format!(
        r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2021"
publish = false

[dependencies]
# daw: sessions, tracks, clips. devices: the sound card. ui and bridge: the React screen in ui/, drawn
# natively (Hermes, from `superb setup`).
superb = {{ {}, features = ["daw", "devices", "ui", "bridge"] }}

# What `superb bundle` puts on the app.
[package.metadata.superb]
name = "{title}"
# Before you sign it for other people, an id nobody else uses:
# id = "com.you.{}"
# A square picture, 1024 by 1024:
# icon = "icon.png"

[profile.release]
lto = "thin"
"#,
        source.rust(),
        package.replace('_', "-")
    )
}

fn main_rs(title: &str) -> String {
    format!(
        r#"//! {title}: a DAW. This program owns the session; `ui/app.tsx` draws it.
//! `superb dev` opens it, and `superb bundle` packs it as an app.

use superb::daw::*;
use superb::daw::session::{{Layout, Root, Session}};

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {{
    let mut session = song()?;
    if let Err(e) = devices::output(&mut session, None) {{
        eprintln!("no sound: {{e}}");
    }}

    // Opens the window, and gives the session back when it closes.
    let mut session = app(app_js!())
        .title("{title}")
        .size(1100, 720)
        .run(session)?;
    session::save(&mut session)?;
    Ok(())
}}

/// The song in `~/superb/{title}`, made on the first run.
fn song() -> Result<Session> {{
    let folder = Root::default().folder("{title}");
    let layout = Layout::new(&folder);
    let mut session = if layout.memory().exists() {{
        session::open(&folder, 256)?
    }} else {{
        let mut session = session::create(&folder, SampleRate::HZ_48K, 256)?;
        let bass = track::add(&mut session, "Bass", TrackKind::Midi)?;
        track::instrument(&mut session, bass, Instrument::Subtractive)?;
        let riff = sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?;
        clip::add(&mut session, bass, riff, TimePosition::ZERO)?;
        transport::looping(&mut session, true)?;
        session
    }};
    // Mute, solo, looping and the playhead are kept too.
    session::state_file(&mut session, Some(layout.state()))?;
    Ok(session)
}}
"#
    )
}

const APP_TSX: &str = r#"// The whole screen: React, styled with Tailwind classes, drawn natively.
// `superb dev` reloads it on save.
import { ThemeProvider, themes, View } from "@fantasycorp/superb";
import { Arrangement, createRoot, DeviceChain, Mixer, Transport, useSelection } from "@fantasycorp/superb/daw";

function App() {
  const { track } = useSelection();
  return (
    <ThemeProvider theme={themes.hardware}>
      <View className="flex-1 gap-3 bg-background p-3">
        <Transport />
        <Arrangement className="flex-1" />
        <View className="flex-row gap-3">
          <Mixer height={110} />
          {track !== null ? <DeviceChain track={track} /> : null}
        </View>
      </View>
    </ThemeProvider>
  );
}

createRoot().render(<App />);
"#;

fn lib_rs(ty: &str, title: &str, vendor: &str, lib: &str, template: Template) -> String {
    let id = format!(
        "com.{}.{lib}",
        vendor
            .to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "")
    );
    let editor = r#"
/// The React editor in `ui/`, built by `superb bundle` (and rebuilt
/// on save by `superb dev`).
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    react::editor(editor_js!())
        .size(420, 220)
        .view(host)
}
"#;
    match template {
        Template::Instrument => format!(
            r#"//! {title}: a synth. `superb bundle` builds VST3, Audio Unit and
//! CLAP bundles; `superb install` puts them where DAWs look.

use superb::plugin::*;

/// One voice: a saw through a low-pass filter, shaped by an envelope.
#[derive(Default)]
pub struct Voice1 {{
    osc: Saw,
    filter: Lowpass,
    amp: Adsr,
}}

impl Voice for Voice1 {{
    const PARAMS: &[Param] = &[
        Param::hz("Cutoff", 1_200.0).id("cutoff"),
        Param::ms("Release", 250.0).id("release"),
    ];
    const PRESETS: &[Preset] = &[
        Preset::new("Dark", &[("cutoff", 400.0)]),
        Preset::new("Bright", &[("cutoff", 6_000.0), ("release", 600.0)]),
    ];

    fn info() -> Info {{
        // Before you ship, give it Audio Unit codes nobody else uses (Logic
        // knows it by them), say .au(*b"Acme", *b"tdrv").
        Info::instrument("{title}", "{id}").vendor("{vendor}")
    }}

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {{
        let [cutoff, release] = p.values();
        let saw = self.osc.next(note.hz, p.rate);
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }}
}}

/// Eight voices.
pub type {ty} = Poly<Voice1, 8>;
{editor}
export_plugin!({ty}, editor = editor);
"#
        )
        .replace("Voice1", &format!("{ty}Voice")),
        Template::NoteEffect => format!(
            r#"//! {title}: a note effect. `superb bundle` builds VST3, Audio Unit and
//! CLAP bundles; `superb install` puts them where DAWs look.

use superb::plugin::*;

/// Plays the keys that are down one at a time, low to high, in step with the
/// host.
#[derive(Default)]
pub struct {ty}Notes {{
    held: HeldNotes,
    clock: StepClock,
    gate: NoteGate,
    position: usize,
}}

impl NoteEffect for {ty}Notes {{
    const PARAMS: &'static [Param] = &[
        Param::choice("Rate", &["1/4", "1/8", "1/16"], 2).id("rate"),
        Param::new("Gate", 0.05, 1.0, 0.5).id("gate"),
    ];
    const PRESETS: &'static [Preset] = &[
        Preset::new("Slow", &[("rate", 0.0), ("gate", 0.9)]),
        Preset::new("Short", &[("gate", 0.2)]),
    ];

    fn info() -> Info {{
        // Before you ship, give it Audio Unit codes nobody else uses (Logic
        // knows it by them), say .au(*b"Acme", *b"tdrv").
        Info::note_effect("{title}", "{id}").vendor("{vendor}")
    }}

    fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {{
        let first = self.held.is_empty();
        if !self.held.hear(&event) {{
            out.send(event); // not a key: the mod wheel, pitch bend
        }} else if first {{
            self.position = 0;
            self.clock.restart();
        }}
    }}

    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {{
        let [rate, gate] = p.values();
        let beats = [1.0, 0.5, 0.25][rate as usize];
        for step in self.clock.steps(beats, frames, p) {{
            let keys = self.held.sorted();
            if !keys.is_empty() {{
                let note = keys[self.position % keys.len()];
                self.gate.play(step.frame, note, step.frames * gate, out);
                self.position += 1;
            }}
        }}
        self.gate.run(frames, out);
    }}
}}

/// The note effect as a plugin.
pub type {ty} = NoteFx<{ty}Notes>;
{editor}
export_plugin!({ty}, editor = editor);
"#
        ),
        Template::Effect => format!(
            r#"//! {title}: an effect. `superb bundle` builds VST3, Audio Unit and
//! CLAP bundles; `superb install` puts them where DAWs look.

use superb::plugin::*;

#[derive(Default)]
pub struct {ty}Effect {{
    gain: Smooth,
}}

impl Effect for {ty}Effect {{
    const PARAMS: &[Param] = &[
        Param::db("Drive", 12.0).range(0.0, 36.0).id("drive"),
        Param::db("Output", -3.0).range(-24.0, 6.0).id("output"),
    ];
    const PRESETS: &[Preset] = &[
        Preset::new("Warm", &[("drive", 6.0)]),
        Preset::new("Hot", &[("drive", 24.0), ("output", -9.0)]),
    ];

    fn info() -> Info {{
        // Before you ship, give it Audio Unit codes nobody else uses (Logic
        // knows it by them), say .au(*b"Acme", *b"tdrv").
        Info::effect("{title}", "{id}").vendor("{vendor}")
    }}

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {{
        let [drive, output] = p.values();
        let target = 10f32.powf(drive / 20.0);
        let out = 10f32.powf(output / 20.0);
        let frames = planes.first().map_or(0, |plane| plane.len());
        for i in 0..frames {{
            let gain = self.gain.next(target, 20.0, p.rate);
            for plane in planes.iter_mut() {{
                plane[i] = (plane[i] * gain).tanh() * out;
            }}
        }}
    }}
}}

/// The effect as a plugin.
pub type {ty} = Fx<{ty}Effect>;
{editor}
export_plugin!({ty}, editor = editor);
"#
        ),
    }
}

fn dev_rs(ty: &str, lib: &str) -> String {
    format!(
        r#"//! `superb dev`: the editor in its own window, playing nothing,
//! reloading whenever `superb dev` rebuilds `ui/dist/editor.js`.

fn main() {{
    superb::plugin::react::dev::<{lib}::{ty}>({lib}::editor);
}}
"#
    )
}

/// `entry` is what `superb-editor` builds, with its options.
fn package_json(name: &str, entry: &str, source: &Source) -> String {
    format!(
        r#"{{
  "name": "{name}",
  "private": true,
  "type": "module",
  "scripts": {{
    "build": "superb-editor build {entry}",
    "dev": "superb-editor dev {entry}"
  }},
  "dependencies": {{
    "@fantasycorp/superb": "{}",
    "react": "^19.3.0"
  }},
  "devDependencies": {{
    "@types/react": "^19.2.0",
    "typescript": "^5.9.0"
  }}
}}
"#,
        source.react()
    )
}

const TSCONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "noEmit": true,
    "skipLibCheck": true
  },
  "include": ["*.ts", "*.tsx"]
}
"#;

fn editor_tsx(template: Template) -> String {
    let knobs = match template {
        Template::Instrument => {
            "<Knob param={params.cutoff} />\n            <Knob param={params.release} />"
        }
        Template::NoteEffect => {
            "<ParamControl param={params.rate} />\n            <Knob param={params.gate} />"
        }
        Template::Effect => {
            "<Knob param={params.drive} />\n            <Knob param={params.output} />"
        }
    };
    // A note effect makes no sound to meter.
    let (controls, shared, meter) = match template {
        Template::NoteEffect => ("Knob, ParamControl", "", ""),
        _ => (
            "Knob",
            "Meter, ",
            "\n          <Meter className=\"h-28\" />",
        ),
    };
    format!(
        r#"// The plugin's editor: React, styled with Tailwind classes, drawn natively
// inside the DAW's window. `superb dev` reloads it on save.
import {{ {shared}Text, ThemeProvider, themes, View }} from "@fantasycorp/superb";
import {{ createRoot, {controls}, PluginError, Presets, usePlugin }} from "@fantasycorp/superb/plugin";
import {{ params }} from "./params.gen";

function Editor() {{
  const plugin = usePlugin();
  return (
    <ThemeProvider theme={{themes.hardware}}>
      <View className="flex-1 bg-background p-4 gap-3">
        <View className="flex-row items-center justify-between border-b border-border pb-2">
          <Text className="text-sm font-semibold text-foreground">{{plugin.name}}</Text>
          <Presets />
        </View>
        <View className="flex-1 flex-row items-center justify-between px-2">
          <View className="flex-row gap-6">
            {knobs}
          </View>{meter}
        </View>
        <PluginError />
      </View>
    </ThemeProvider>
  );
}}

createRoot().render(<Editor />);
"#
    )
}

fn params_ts(template: Template) -> String {
    let body = match template {
        Template::Instrument => {
        "  cutoff: { index: 0, name: \"Cutoff\", min: 20, max: 20000, default: 1200, unit: \"Hz\", steps: 0, labels: [] },\n  release: { index: 1, name: \"Release\", min: 1, max: 5000, default: 250, unit: \"ms\", steps: 0, labels: [] },\n"
        }
        Template::NoteEffect => {
            "  rate: { index: 0, name: \"Rate\", min: 0, max: 2, default: 2, unit: \"\", steps: 2, labels: [\"1/4\", \"1/8\", \"1/16\"] },\n  gate: { index: 1, name: \"Gate\", min: 0.05, max: 1, default: 0.5, unit: \"\", steps: 0, labels: [] },\n"
        }
        Template::Effect => {
        "  drive: { index: 0, name: \"Drive\", min: 0, max: 36, default: 12, unit: \"dB\", steps: 0, labels: [] },\n  output: { index: 1, name: \"Output\", min: -24, max: 6, default: -3, unit: \"dB\", steps: 0, labels: [] },\n"
        }
    };
    format!(
        "// Generated by superb from the plugin's PARAMS. Do not edit:\n\
         // it is written again on every bundle and dev run.\n\n\
         export const params = {{\n{body}}} as const;\n\nexport type ParamKey = keyof typeof params;\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_become_crate_names() {
        assert_eq!(package_name("Tape Drive").as_deref(), Some("tape-drive"));
        assert_eq!(package_name("my_drive 2").as_deref(), Some("my_drive-2"));
        assert_eq!(
            package_name("  Space  Echo! ").as_deref(),
            Some("space-echo")
        );
        assert_eq!(package_name("808 Kick"), None);
        assert_eq!(package_name("!!!"), None);
    }

    #[test]
    fn names_become_titles_and_types() {
        assert_eq!(title("my-big_drive"), "My Big Drive");
        assert_eq!(type_name("my-big_drive"), "MyBigDrive");
    }

    #[test]
    fn a_name_is_a_title_a_crate_and_a_folder() {
        let names = Names::new("songs/My DAW").unwrap();
        assert_eq!(names.title, "My DAW");
        assert_eq!(names.package, "my-daw");
        assert_eq!(names.dir, Path::new("songs/my-daw"));
        assert_eq!(Names::new("my-daw").unwrap().title, "My Daw");
        assert!(Names::new("My \"DAW\"").is_err());
        assert!(Names::new("808").is_err());
    }

    #[test]
    fn a_new_app_is_named_for_bundling() {
        let names = Names::new("My DAW").unwrap();
        let toml = app_toml(&names, &Source::Registry);
        assert!(toml.contains("[package.metadata.superb]\nname = \"My DAW\"\n"));
        assert!(toml.contains("# id = \"com.you.my-daw\""));
        assert!(!toml.contains("[lib]"));
        let main = main_rs("My DAW");
        assert!(main.contains(".title(\"My DAW\")"));
        assert!(main.contains("Root::default().folder(\"My DAW\")"));
        let ui = package_json("my-daw-ui", "app.tsx --out dist/app.js", &Source::Registry);
        assert!(ui.contains("superb-editor dev app.tsx --out dist/app.js"));
    }

    #[test]
    fn a_crate_with_an_editor_depends_on_the_renderer() {
        let toml = cargo_toml("x", &Source::Registry);
        let version = env!("CARGO_PKG_VERSION");
        assert!(toml.contains(&format!("superb = {{ version = \"{version}\"")));
        assert!(toml.contains("features = [\"plugin\", \"ui\"]"));
        assert!(!toml.contains("superb-ui"));
        assert!(toml.contains("crate-type = [\"cdylib\", \"lib\"]"));
        let rs = lib_rs("Drive", "Drive", "Acme Audio", "drive", Template::Effect);
        assert!(rs.contains("export_plugin!(Drive, editor = editor);"));
        assert!(rs.contains("\"com.acmeaudio.drive\""));
    }

    #[test]
    fn a_new_note_effect_has_no_meter_and_exports_as_one() {
        let rs = lib_rs("Arp", "Arp", "Acme", "arp", Template::NoteEffect);
        assert!(rs.contains("Info::note_effect(\"Arp\", \"com.acme.arp\")"));
        assert!(rs.contains("pub type Arp = NoteFx<ArpNotes>;"));
        assert!(!editor_tsx(Template::NoteEffect).contains("Meter"));
        assert!(editor_tsx(Template::Effect).contains("<Meter className"));
    }

    #[test]
    fn a_new_editor_takes_the_npm_package_in_this_repository() {
        let manifest = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/react/package.json"
        );
        // Not in the published crate, which has no packages/ beside it.
        let Ok(text) = std::fs::read_to_string(manifest) else {
            return;
        };
        let package: serde_json::Value = serde_json::from_str(&text).unwrap();
        let version = package["version"].as_str().unwrap();
        let minor = version.rsplit_once('.').unwrap().0;
        assert_eq!(REACT, format!("^{minor}.0"));
    }
}
