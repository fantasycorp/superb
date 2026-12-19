//! `cargo superb new`: a plugin crate that bundles as it is.

use std::path::{Path, PathBuf};

use crate::{Options, Result};

/// Where `superb` comes from in a new crate.
enum Source {
    /// A checkout of the repository (`--superb-path`).
    Path(PathBuf),
    /// The repository on GitHub.
    Git,
}

impl Source {
    fn rust(&self, package: &str) -> String {
        match self {
            Source::Path(root) => {
                let dir = if package == "superb" {
                    root.clone()
                } else {
                    root.join("crates").join(package)
                };
                format!("path = {:?}", dir.display().to_string())
            }
            Source::Git => "git = \"https://github.com/fantasycorp/superb\"".into(),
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
            Source::Git => "^0.1.0".into(),
        }
    }
}

/// `cargo superb new NAME [--instrument] [--ui] [--vendor NAME] [--superb-path PATH]`.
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

pub fn run(opts: &Options) -> Result<()> {
    let name = opts
        .positional
        .first()
        .ok_or("name the plugin: cargo superb new \"Tape Drive\"")?;
    // "Tape Drive" is the name hosts show; tape-drive the crate and folder.
    let given = PathBuf::from(name);
    let shown = given
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the name must end in a folder name")?
        .trim()
        .to_string();
    let package = package_name(&shown).ok_or(
        "a plugin name needs letters, and starts with one: cargo superb new \"Tape Drive\"",
    )?;
    let dir = given.with_file_name(&package);
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()).into());
    }
    let source = match opts.value("--superb-path") {
        Some(path) => Source::Path(Path::new(path).canonicalize()?),
        None => Source::Git,
    };
    let instrument = opts.flag("--instrument");
    let ui = opts.flag("--ui");
    let vendor = opts.value("--vendor").unwrap_or("Your Company");
    let title = if shown == package {
        title_case(&package)
    } else {
        shown.clone()
    };
    let ty = type_name(&package);
    let lib = package.replace('-', "_");

    std::fs::create_dir_all(dir.join("src"))?;
    std::fs::write(dir.join("Cargo.toml"), cargo_toml(&package, &source, ui))?;
    std::fs::write(
        dir.join("src/lib.rs"),
        lib_rs(&ty, &title, vendor, &lib, instrument, ui),
    )?;
    std::fs::write(dir.join(".gitignore"), "/target\nnode_modules/\nui/dist/\n")?;
    if ui {
        std::fs::create_dir_all(dir.join("ui"))?;
        std::fs::create_dir_all(dir.join("examples"))?;
        std::fs::write(dir.join("examples/dev.rs"), dev_rs(&ty, &lib, instrument))?;
        std::fs::write(dir.join("ui/package.json"), package_json(&package, &source))?;
        std::fs::write(dir.join("ui/tsconfig.json"), TSCONFIG)?;
        std::fs::write(dir.join("ui/editor.tsx"), editor_tsx(instrument))?;
        std::fs::write(dir.join("ui/params.gen.ts"), params_ts(instrument))?;
    }
    println!(
        "Made {} ({}).",
        dir.display(),
        if instrument {
            "an instrument"
        } else {
            "an effect"
        }
    );
    println!("  cd {} && cargo superb bundle", dir.display());
    if ui {
        println!("  cargo superb dev     the editor in a window, reloading on save");
        println!("  (React editors run on Hermes: cargo superb setup, once per machine)");
    }
    Ok(())
}

fn title_case(package: &str) -> String {
    package
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn type_name(package: &str) -> String {
    title_case(package).replace(' ', "")
}

fn cargo_toml(package: &str, source: &Source, ui: bool) -> String {
    let native = if ui {
        format!(
            "superb-native-ui = {{ {}, features = [\"vst3\", \"au\", \"clap\"] }}\n",
            source.rust("superb-native-ui")
        )
    } else {
        String::new()
    };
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
superb = {{ {}, default-features = false, features = ["vst3-export", "au-export", "clap-export"] }}
{native}
[profile.release]
lto = "thin"
"#,
        source.rust("superb")
    )
}

fn lib_rs(ty: &str, title: &str, vendor: &str, lib: &str, instrument: bool, ui: bool) -> String {
    let id = format!(
        "com.{}.{lib}",
        vendor
            .to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "")
    );
    let editor = if ui {
        r#"
/// The React editor in `ui/`, built by `cargo superb bundle` (and rebuilt
/// on save by `cargo superb dev`).
pub fn editor(host: editor::EditorHost) -> Box<dyn editor::EditorView> {
    superb_native_ui::plugin::editor(host, superb_native_ui::editor_js!(), 420, 220)
}
"#
    } else {
        ""
    };
    let export_args = if ui { ", editor = editor" } else { "" };
    if instrument {
        format!(
            r#"//! {title}: a synth. `cargo superb bundle` builds VST3, Audio Unit and
//! CLAP bundles; `cargo superb install` puts them where DAWs look.

use superb::dsp::*;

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
export_plugin!({ty}{export_args});
"#
        )
        .replace("Voice1", &format!("{ty}Voice"))
    } else {
        format!(
            r#"//! {title}: an effect. `cargo superb bundle` builds VST3, Audio Unit and
//! CLAP bundles; `cargo superb install` puts them where DAWs look.

use superb::dsp::*;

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
export_plugin!({ty}{export_args});
"#
        )
    }
}

fn dev_rs(ty: &str, lib: &str, _instrument: bool) -> String {
    format!(
        r#"//! `cargo superb dev`: the editor in its own window, playing nothing,
//! reloading whenever `cargo superb dev` rebuilds `ui/dist/editor.js`.

fn main() {{
    superb_native_ui::plugin::dev::<{lib}::{ty}>({lib}::editor);
}}
"#
    )
}

fn package_json(package: &str, source: &Source) -> String {
    format!(
        r#"{{
  "name": "{package}-editor",
  "private": true,
  "type": "module",
  "scripts": {{
    "build": "superb-editor build editor.tsx",
    "dev": "superb-editor dev editor.tsx"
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

fn editor_tsx(instrument: bool) -> String {
    let knobs = if instrument {
        "<Knob param={params.cutoff} />\n            <Knob param={params.release} />"
    } else {
        "<Knob param={params.drive} />\n            <Knob param={params.output} />"
    };
    format!(
        r#"// The plugin's editor: React, styled with Tailwind classes, drawn natively
// inside the DAW's window. `cargo superb dev` reloads it on save.
import "@fantasycorp/superb/install";
import {{ createRoot, Knob, Meter, PluginError, Presets, Text, ThemeProvider, themes, usePlugin, View }} from "@fantasycorp/superb";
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
          </View>
          <Meter className="h-28" />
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

fn params_ts(instrument: bool) -> String {
    let body = if instrument {
        "  cutoff: { index: 0, name: \"Cutoff\", min: 20, max: 20000, default: 1200, unit: \"Hz\", steps: 0, labels: [] },\n  release: { index: 1, name: \"Release\", min: 1, max: 5000, default: 250, unit: \"ms\", steps: 0, labels: [] },\n"
    } else {
        "  drive: { index: 0, name: \"Drive\", min: 0, max: 36, default: 12, unit: \"dB\", steps: 0, labels: [] },\n  output: { index: 1, name: \"Output\", min: -24, max: 6, default: -3, unit: \"dB\", steps: 0, labels: [] },\n"
    };
    format!(
        "// Generated by cargo superb from the plugin's PARAMS. Do not edit:\n\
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
        assert_eq!(title_case("my-big_drive"), "My Big Drive");
        assert_eq!(type_name("my-big_drive"), "MyBigDrive");
    }

    #[test]
    fn a_crate_with_an_editor_depends_on_the_renderer() {
        let toml = cargo_toml("x", &Source::Git, true);
        assert!(toml.contains("superb-native-ui = { git"));
        assert!(toml.contains("crate-type = [\"cdylib\", \"lib\"]"));
        assert!(!cargo_toml("x", &Source::Git, false).contains("native-ui"));
        let rs = lib_rs("Drive", "Drive", "Acme Audio", "drive", false, true);
        assert!(rs.contains("export_plugin!(Drive, editor = editor);"));
        assert!(rs.contains("\"com.acmeaudio.drive\""));
    }
}
