//! A `@fantasycorp/superb` editor inside a plugin (VST3 `IPlugView`, Audio Unit
//! CocoaUI, CLAP `gui`).
//!
//! A plugin crate turns on `ui` beside the export features it ships
//! (`vst3-export`, `au-export`, `clap-export`) and hands `export_plugin!`
//! one factory function:
//!
//! ```ignore
//! pub fn editor(host: EditorHost) -> Box<dyn EditorView> {
//!     superb::ui::plugin::editor(host, superb::editor_js!(), 420, 220)
//! }
//! export_plugin!(Fx<Drive>, editor = editor);
//! ```
//!
//! The editor speaks the plugin protocol ([`PluginSnapshot`] in,
//! [`PluginCommand`] out; `usePlugin`, `useParam`, `<Knob param>`,
//! `<Presets>`, `<Meter>` in React).
//!
//! [`editor_js!`](crate::editor_js) builds the editor into the plugin. A
//! release build embeds it as Hermes bytecode (`ui/dist/editor.hbc`, which
//! `superb bundle` compiles from `ui/dist/editor.js`): nothing is parsed
//! when the editor opens, and `superb bundle` ships the runtime-only
//! Hermes, which is smaller and cannot run source. A debug build embeds the
//! JavaScript, remembers where that file is, and runs the file instead
//! whenever it exists, reloading it each time it changes: with `bun run dev`
//! rebuilding it in `ui/`, saving reloads the editor inside the host.
//! `SUPERB_EDITOR_JS`, when set, names the file instead (`superb dev` sets
//! it and opens the editor with [`dev`]).

use crate::dsp::editor::{EditorFactory, EditorHost, EditorView, ParentWindow};
use crate::dsp::wire::{PluginCommand, PluginSnapshot};
use crate::dsp::Processor;
use crate::ui::hermes::Engine;
use crate::ui::window::{self, Content, Input, Reply, Window};
use crate::ui::{HighRate, Screen, UiEvent};
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::time::{Instant, SystemTime};

/// Wraps a host [`ParentWindow`] as a [`HasWindowHandle`] for `baseview`.
struct RawParent(ParentWindow);

impl HasWindowHandle for RawParent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = match self.0 {
            ParentWindow::NsView(ptr) => {
                let ptr = NonNull::new(ptr).ok_or(HandleError::Unavailable)?;
                RawWindowHandle::AppKit(raw_window_handle::AppKitWindowHandle::new(ptr))
            }
            ParentWindow::Hwnd(ptr) => {
                let nz =
                    std::num::NonZeroIsize::new(ptr as isize).ok_or(HandleError::Unavailable)?;
                RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(nz))
            }
            ParentWindow::X11(id) => {
                RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(id as _))
            }
        };
        // SAFETY: the host guarantees the parent handle outlives `attach`..`detach`.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// Hermes is single-threaded; VST3 `IPlugView` methods and baseview callbacks
/// always run on the host's main UI thread.
struct MainThread<T>(T);
// SAFETY: constructed, used and dropped only on the host's UI thread.
unsafe impl<T> Send for MainThread<T> {}

impl<T> MainThread<T> {
    fn get(&mut self) -> &mut T {
        &mut self.0
    }
}

/// A built editor: its code, and in a debug build the file it came from,
/// to reload. Made by [`editor_js!`](crate::editor_js), or from a string of
/// JavaScript for an editor that never reloads.
#[derive(Clone, Copy, Debug)]
pub struct Bundle {
    /// The editor, built in.
    pub code: Code,
    /// The JavaScript file it was built from, read instead while it exists.
    /// `None` in release builds.
    pub file: Option<&'static str>,
}

/// An editor's code, as built into the plugin.
#[derive(Clone, Copy, Debug)]
pub enum Code {
    /// JavaScript, compiled by Hermes when the editor opens. Needs the full
    /// Hermes (`libhermesvm`).
    Source(&'static str),
    /// Hermes bytecode from `hermesc -emit-binary`, compiled by the Hermes
    /// revision the plugin links. Runs on either Hermes, the runtime-only
    /// one (`libhermes_lean`) included.
    Bytecode(&'static [u8]),
}

impl From<&'static str> for Bundle {
    fn from(js: &'static str) -> Self {
        Bundle {
            code: Code::Source(js),
            file: None,
        }
    }
}

/// The plugin crate's built editor as a [`Bundle`], from `ui/dist` (or the
/// folder given, from the crate's folder). A release build embeds the
/// bytecode `editor.hbc`, which `superb bundle` compiles from `editor.js`
/// (a plain `cargo build --release` needs it there too). A debug build
/// embeds `editor.js` and reloads it from the file whenever it changes.
#[macro_export]
macro_rules! editor_js {
    () => {
        $crate::editor_js!("ui/dist")
    };
    ($dir:literal) => {{
        #[cfg(debug_assertions)]
        let bundle = $crate::ui::plugin::Bundle {
            code: $crate::ui::plugin::Code::Source(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/",
                $dir,
                "/editor.js"
            ))),
            file: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/editor.js")),
        };
        #[cfg(not(debug_assertions))]
        let bundle = $crate::ui::plugin::Bundle {
            code: $crate::ui::plugin::Code::Bytecode(include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/",
                $dir,
                "/editor.hbc"
            ))),
            file: None,
        };
        bundle
    }};
}

/// Where an editor's code comes from.
#[derive(Clone)]
enum Source {
    /// Built into the plugin.
    Embedded(Code),
    /// A JavaScript file, read again whenever it changes (debug builds,
    /// `superb dev`).
    File(PathBuf),
}

impl Source {
    /// In a debug build, the file `SUPERB_EDITOR_JS` names, else the
    /// bundle's own file while it exists; else the built-in code.
    fn pick(bundle: Bundle) -> Self {
        if cfg!(debug_assertions) {
            if let Some(path) = std::env::var_os("SUPERB_EDITOR_JS") {
                return Source::File(path.into());
            }
            if let Some(file) = bundle.file.filter(|f| std::path::Path::new(f).is_file()) {
                return Source::File(file.into());
            }
        }
        Source::Embedded(bundle.code)
    }

    /// Runs the code in `js`.
    fn run(&self, js: &mut Engine) -> Result<(), String> {
        match self {
            Source::Embedded(Code::Source(source)) => js.eval(source, "editor.js"),
            Source::Embedded(Code::Bytecode(bytecode)) => js.eval_bytecode(bytecode, "editor.hbc"),
            Source::File(path) => {
                let source = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                js.eval(&source, "editor.js")
            }
        }
    }

    /// When the file last changed.
    fn stamp(&self) -> Option<SystemTime> {
        match self {
            Source::Embedded(_) => None,
            Source::File(path) => std::fs::metadata(path).and_then(|m| m.modified()).ok(),
        }
    }
}

/// Live Hermes + [`EditorHost`] bridge for one open plugin editor window.
struct Runtime {
    host: EditorHost,
    js: Engine,
    source: Source,
    stamp: Option<SystemTime>,
    revision: u64,
    peaks: [f32; 2],
    last_frame: Instant,
}

impl Runtime {
    fn start(host: EditorHost, source: Source) -> Result<(Self, Vec<String>), String> {
        let stamp = source.stamp();
        let js = Self::load(&host, &source)?;
        let mut rt = Self {
            revision: host.revision(),
            host,
            js,
            source,
            stamp,
            peaks: [0.0, 0.0],
            last_frame: Instant::now(),
        };
        let reply = rt.settle();
        Ok((rt, reply.commits))
    }

    /// A fresh engine running the source, handed the plugin as it is now.
    fn load(host: &EditorHost, source: &Source) -> Result<Engine, String> {
        let mut js = Engine::new();
        source.run(&mut js)?;
        js.call("__superbPlugin", &snapshot_json(host))?;
        js.call("__superbTick", "0")?;
        Ok(js)
    }

    /// When the source file changed, runs it again from scratch: the
    /// screen is reset and drawn anew. A bundle that fails to load leaves
    /// the old one running.
    fn reload(&mut self) -> Vec<String> {
        let stamp = self.source.stamp();
        if stamp.is_none() || stamp == self.stamp {
            return Vec::new();
        }
        self.stamp = stamp;
        match Self::load(&self.host, &self.source) {
            Ok(js) => {
                self.js = js;
                self.revision = self.host.revision();
                let mut commits = vec![r#"[{"op":"reset"}]"#.to_string()];
                commits.extend(self.settle().commits);
                eprintln!("superb: editor reloaded");
                commits
            }
            Err(e) => {
                eprintln!("superb: the new editor failed to load, keeping the old one: {e}");
                Vec::new()
            }
        }
    }

    fn events(&mut self, events: &[UiEvent]) -> Reply {
        if let Ok(json) = serde_json::to_string(events) {
            if let Err(e) = self.js.call("__superbEvents", &json) {
                eprintln!("plugin editor events failed: {e}");
            }
        }
        self.settle()
    }

    fn tick(&mut self, ms: u32) -> Reply {
        let reloaded = self.reload();
        if let Err(e) = self.js.call("__superbTick", &ms.to_string()) {
            eprintln!("plugin editor tick failed: {e}");
        }
        self.sync_from_host();
        let mut reply = self.settle();
        if !reloaded.is_empty() {
            reply.commits.splice(0..0, reloaded);
        }
        self.attach_meters(&mut reply, ms as f32);
        reply
    }

    fn frame(&mut self) -> Reply {
        let ms = self.last_frame.elapsed().as_millis().clamp(1, 100) as u32;
        self.last_frame = Instant::now();
        if let Err(e) = self.js.call("__superbAnimationFrame", &ms.to_string()) {
            eprintln!("plugin editor frame failed: {e}");
        }
        self.sync_from_host();
        let mut reply = self.settle();
        self.attach_meters(&mut reply, ms as f32);
        reply
    }

    /// The host changed a value (automation, a preset): React hears of it.
    fn sync_from_host(&mut self) {
        let rev = self.host.revision();
        if rev != self.revision {
            self.revision = rev;
            if let Err(e) = self.js.call("__superbPlugin", &snapshot_json(&self.host)) {
                eprintln!("plugin editor snapshot sync failed: {e}");
            }
        }
    }

    fn attach_meters(&mut self, reply: &mut Reply, dt_ms: f32) {
        let raw = self.host.take_meters();
        // Smooth ballistic decay (~24 dB/s) so meters fall naturally at 60 fps.
        let decay = (0.5f32).powf(dt_ms / 180.0);
        for (peak, raw_peak) in self.peaks.iter_mut().zip(raw) {
            *peak = (*peak * decay).max(raw_peak);
            if *peak < 0.0005 {
                *peak = 0.0;
            }
        }
        if self.peaks[0] > 0.0 || self.peaks[1] > 0.0 {
            reply.animate = true;
        }
        // Meter 0 is the plugin's output: what `<Meter />` shows in an editor.
        reply.high_rate = Some(HighRate {
            playing: false,
            beats: 0.0,
            meters: vec![(0, self.peaks[0], self.peaks[1])],
        });
    }

    /// Takes what React drew and sent; carries out its commands, handing it
    /// the plugin again after each that changed something.
    fn settle(&mut self) -> Reply {
        let mut commits = Vec::new();
        let mut animate = false;
        for _ in 0..8 {
            let out = self.js.take();
            commits.extend(out.commits);
            animate |= out.frame;
            if out.sent.is_empty() {
                break;
            }
            let mut changed = false;
            for json in &out.sent {
                match serde_json::from_str::<PluginCommand>(json) {
                    Ok(command) => changed |= self.host.apply(&command),
                    Err(e) => eprintln!("plugin editor sent an unknown command ({e}): {json}"),
                }
            }
            if !changed {
                break;
            }
            self.revision = self.host.revision();
            let _ = self.js.call("__superbPlugin", &snapshot_json(&self.host));
            let _ = self.js.call("__superbTick", "0");
        }
        Reply {
            commits,
            animate,
            high_rate: None,
        }
    }
}

/// The plugin as the editor sees it, as JSON ([`PluginSnapshot`]).
pub fn snapshot_json(host: &EditorHost) -> String {
    let snapshot: PluginSnapshot = host.snapshot();
    serde_json::to_string(&snapshot).unwrap_or_else(|_| "null".into())
}

/// An [`EditorView`] running a `@fantasycorp/superb` bundle in Hermes inside a
/// parented `baseview` + `vello` child view.
pub struct ReactEditor {
    host: EditorHost,
    source: Source,
    size: (u32, u32),
    resizable: bool,
    bounds: ((u32, u32), (u32, u32)),
    window: Option<MainThread<Window>>,
}

impl EditorView for ReactEditor {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn resizable(&self) -> bool {
        self.resizable
    }

    fn size_bounds(&self) -> ((u32, u32), (u32, u32)) {
        self.bounds
    }

    fn attach(&mut self, parent: ParentWindow) -> Result<(), String> {
        self.detach();
        let content = self.content()?;
        let win = window::embed(
            &RawParent(parent),
            f64::from(self.size.0),
            f64::from(self.size.1),
            self.resizable,
            content,
        )?;
        self.window = Some(MainThread(win));
        Ok(())
    }

    fn detach(&mut self) {
        if let Some(MainThread(win)) = self.window.take() {
            win.close();
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        if let Some(MainThread(win)) = self.window.as_ref() {
            let _ = win.resize(window::LogicalSize::new(
                f64::from(width),
                f64::from(height),
            ));
        }
    }

    fn run_standalone(&mut self, title: &str) -> Result<(), String> {
        let content = self.content()?;
        window::standalone(
            title,
            f64::from(self.size.0),
            f64::from(self.size.1),
            content,
            None,
        )
    }
}

impl ReactEditor {
    /// The editor's screen and the handler that runs its React.
    fn content(&self) -> Result<Content, String> {
        let (rt, commits) = Runtime::start(self.host.clone(), self.source.clone())?;
        let mut screen = Screen::default();
        for c in &commits {
            screen.commit(c)?;
        }
        let mut rt = MainThread(rt);
        let handler: window::Handler = Box::new(move |input| {
            let rt = rt.get();
            match input {
                Input::Events(events) => rt.events(events),
                Input::Tick => rt.tick(100),
                Input::Frame => rt.frame(),
            }
        });
        Ok(Content {
            screen,
            handler: Some(handler),
        })
    }
}

impl Drop for ReactEditor {
    fn drop(&mut self) {
        self.detach();
    }
}

/// A fixed-size `@fantasycorp/superb` editor running `bundle`
/// ([`editor_js!`](crate::editor_js), or the JavaScript as a string).
pub fn editor(
    host: EditorHost,
    bundle: impl Into<Bundle>,
    width: u32,
    height: u32,
) -> Box<dyn EditorView> {
    Box::new(ReactEditor {
        host,
        source: Source::pick(bundle.into()),
        size: (width, height),
        resizable: false,
        bounds: ((width, height), (width, height)),
        window: None,
    })
}

/// A resizable `@fantasycorp/superb` editor, between `min` and `max` logical
/// pixels.
pub fn editor_resizable(
    host: EditorHost,
    bundle: impl Into<Bundle>,
    width: u32,
    height: u32,
    min: (u32, u32),
    max: (u32, u32),
) -> Box<dyn EditorView> {
    Box::new(ReactEditor {
        host,
        source: Source::pick(bundle.into()),
        size: (width, height),
        resizable: true,
        bounds: (min, max),
        window: None,
    })
}

/// `superb dev`: plugin `P`'s editor in a window of its own, with a
/// `P` playing a test signal behind it ([`EditorHost::preview`]) so its
/// meters move and its knobs are heard. With `SUPERB_EDITOR_JS` set (as
/// `superb dev` does) it reloads the editor whenever the file
/// changes. Call it from the plugin crate's `examples/dev.rs`.
pub fn dev<P: Processor + Default + 'static>(make: EditorFactory) {
    let host = EditorHost::preview::<P>();
    let title = format!("{} (dev)", host.info().name);
    let mut view = make(host);
    if let Err(e) = view.run_standalone(&title) {
        eprintln!("superb dev: {e}");
        std::process::exit(1);
    }
}

#[cfg(all(test, feature = "vst3-export"))]
mod tests {
    use super::*;
    use crate::dsp::vst3::{factory_with_editor, EditorHost, EditorView};
    use crate::dsp::{Effect, Fx, Info, Lowpass, Param, Params, Preset};
    use std::ffi::c_void;
    use std::sync::Mutex;

    /// Drive UI's built editor, built first when it is not there (with Bun).
    fn drive_ui_bundle() -> String {
        let ui =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins/drive-ui/ui");
        let built = ui.join("dist/editor.js");
        if !built.is_file() {
            let run = |args: &[&str]| {
                std::process::Command::new("bun")
                    .args(args)
                    .current_dir(&ui)
                    .status()
                    .is_ok_and(|s| s.success())
            };
            assert!(
                run(&["install"]) && run(&["run", "build"]),
                "building {} needs Bun (https://bun.sh)",
                built.display()
            );
        }
        std::fs::read_to_string(&built).expect("the built editor")
    }

    /// Drive UI's built editor compiled to bytecode, as `superb bundle`
    /// compiles it.
    fn drive_ui_bytecode() -> Vec<u8> {
        drive_ui_bundle();
        let ui =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins/drive-ui/ui");
        let out = std::env::temp_dir().join(format!("superb-drive-ui-{}.hbc", std::process::id()));
        let ok = std::process::Command::new(
            std::path::Path::new(env!("SUPERB_HERMES_BUILD")).join("bin/hermesc"),
        )
        .args([
            "-emit-binary",
            "-O",
            "-g1",
            "-block-scoping",
            "-Xes6-class",
            "-out",
        ])
        .arg(&out)
        .arg(ui.join("dist/editor.js"))
        .status()
        .expect("hermesc (superb setup builds it)")
        .success();
        assert!(ok, "hermesc failed");
        let code = std::fs::read(&out).expect("the bytecode");
        std::fs::remove_file(&out).ok();
        code
    }

    #[test]
    fn the_editor_runs_from_bytecode() {
        let code: &'static [u8] = Box::leak(drive_ui_bytecode().into_boxed_slice());
        let host = EditorHost::preview::<Fx<TestDrive>>();
        let (_rt, commits) =
            Runtime::start(host, Source::Embedded(Code::Bytecode(code))).expect("Runtime::start");
        let mut screen = Screen::default();
        screen.resize(420.0, 200.0, 2.0);
        for c in &commits {
            screen.commit(c).expect("commit");
        }
        assert!(screen.tree.len() >= 10, "got {} nodes", screen.tree.len());
    }

    #[derive(Default)]
    struct TestDrive {
        tone: [Lowpass; 2],
    }

    impl Effect for TestDrive {
        const PARAMS: &[Param] = &[
            Param::db("Drive", 12.0).range(0.0, 36.0).id("drive"),
            Param::hz("Tone", 6_000.0).range(400.0, 18_000.0).id("tone"),
            Param::db("Output", -3.0).range(-24.0, 6.0).id("output"),
        ];
        const PRESETS: &[Preset] = &[
            Preset::new("Warm", &[("drive", 6.0), ("tone", 4_000.0)]),
            Preset::new("Bright", &[("drive", 14.0), ("tone", 14_000.0)]),
            Preset::new("Fuzz", &[("drive", 32.0), ("output", -9.0)]),
        ];

        fn info() -> Info {
            Info::effect("Drive UI", "dev.superb.test.drive_ui")
        }

        fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
            let [drive, tone_hz, out_db] = p.values();
            let gain = 10f32.powf(drive / 20.0);
            let out = 10f32.powf(out_db / 20.0);
            for (ch, plane) in planes.iter_mut().enumerate() {
                let filter = &mut self.tone[ch.min(1)];
                for x in plane.iter_mut() {
                    let sat = (*x * gain).tanh();
                    *x = filter.next(sat, tone_hz, 0.25, p.rate) * out;
                }
            }
        }
    }

    static CAPTURED_HOST: Mutex<Option<EditorHost>> = Mutex::new(None);

    struct CaptureView;
    impl EditorView for CaptureView {
        fn size(&self) -> (u32, u32) {
            (420, 200)
        }
        fn attach(&mut self, _parent: ParentWindow) -> Result<(), String> {
            Ok(())
        }
        fn detach(&mut self) {}
        fn resize(&mut self, _w: u32, _h: u32) {}
    }

    fn capture_editor(host: EditorHost) -> Box<dyn EditorView> {
        *CAPTURED_HOST.lock().unwrap() = Some(host);
        Box::new(CaptureView)
    }

    #[test]
    fn react_plugin_editor_renders_and_syncs_parameters_and_meters() {
        // Construct a real VST3 plugin instance via factory_with_editor, open its IPlugView,
        // and capture the live EditorHost.
        use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};
        use vst3::Steinberg::{IPluginFactory, IPluginFactoryTrait, PClassInfo};
        use vst3::{ComPtr, Interface};

        let raw_factory = factory_with_editor::<Fx<TestDrive>>(capture_editor);
        assert!(!raw_factory.is_null());
        let factory = unsafe { ComPtr::from_raw(raw_factory as *mut IPluginFactory).unwrap() };
        let mut class_info: PClassInfo = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { factory.getClassInfo(0, &mut class_info) }, 0);

        let mut obj: *mut c_void = std::ptr::null_mut();
        let iid = IEditController::IID;
        assert_eq!(
            unsafe {
                factory.createInstance(class_info.cid.as_ptr(), iid.as_ptr() as *const _, &mut obj)
            },
            0
        );
        let controller = unsafe { ComPtr::from_raw(obj as *mut IEditController).unwrap() };
        let raw_view = unsafe { controller.createView(ViewType::kEditor) };
        assert!(!raw_view.is_null());
        let _view = unsafe { ComPtr::from_raw(raw_view).unwrap() };
        let host = CAPTURED_HOST.lock().unwrap().take().expect("host captured");

        // Load the real Drive UI React editor bundle into Hermes.
        let bundle = drive_ui_bundle();
        let source = Source::Embedded(Code::Source(Box::leak(bundle.into_boxed_str())));
        let (mut rt, commits) = Runtime::start(host.clone(), source).expect("Runtime::start");
        let mut screen = Screen::default();
        screen.resize(420.0, 200.0, 2.0);
        for c in &commits {
            screen.commit(c).expect("commit");
        }
        assert!(
            screen.tree.len() >= 10,
            "expected rendered plugin editor tree, got {} nodes",
            screen.tree.len()
        );

        // UI -> host: one gesture through the typed protocol.
        let rev_before = host.revision();
        assert!(!host.apply(&PluginCommand::Begin { index: 0 }));
        assert!(host.apply(&PluginCommand::Set {
            index: 0,
            value: 24.0
        }));
        assert!(!host.apply(&PluginCommand::End { index: 0 }));
        assert!(host.revision() > rev_before);
        assert_eq!(host.value(0), Some(24.0));
        // A preset changes every value it names.
        assert!(host.apply(&PluginCommand::Preset { index: 2 }));
        assert_eq!(host.value(0), Some(32.0));
        assert_eq!(host.snapshot().preset, Some(2));

        // Verify host -> UI automation sync: setParamNormalized updates React on next tick.
        let tone = TestDrive::PARAMS[1].host_id();
        assert_eq!(unsafe { controller.setParamNormalized(tone, 0.5) }, 0);
        let reply = rt.tick(100);
        for c in &reply.commits {
            screen.commit(c).expect("sync commit");
        }
        assert!(
            !reply.commits.is_empty(),
            "expected React re-render on host param change"
        );

        // Feed a stereo peak into the screen's high-rate channel and render an offscreen PNG
        // (verified non-blank; also saved when SUPERB_VST3_PNG is set).
        screen.high_rate(
            &HighRate {
                playing: false,
                beats: 0.0,
                meters: vec![(0, 0.72, 0.58)],
            },
            0.016,
        );
        let scene = screen.scene(420.0, 200.0, 2.0);
        let rgba = crate::ui::offscreen::render(&scene, 840, 400).expect("render");
        assert!(rgba.iter().any(|&b| b != 0), "rendered image is blank");
        if let Ok(out) = std::env::var("SUPERB_VST3_PNG") {
            crate::ui::offscreen::save_png(std::path::Path::new(&out), &rgba, 840, 400)
                .expect("save_png");
        }
    }
}
