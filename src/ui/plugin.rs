//! A `@fantasycorp/superb` editor inside a plugin (VST3 `IPlugView`, Audio Unit
//! CocoaUI, CLAP `gui`).
//!
//! A plugin crate turns on `ui` beside the export features it ships
//! (`vst3-export`, `au-export`, `clap-export`) and hands `export_plugin!`
//! one factory function:
//!
//! ```ignore
//! pub fn editor(host: EditorHost) -> Box<dyn EditorView> {
//!     superb::ui::plugin::editor(superb::editor_js!())
//!         .size(420, 220)
//!         .view(host)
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
use crate::ui::bundle::Source;
use crate::ui::hermes::Engine;
use crate::ui::window::{self, Content, Input, Reply, UiThread, Window};
use crate::ui::{Bundle, HighRate, Screen, UiEvent};
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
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
        let bundle = $crate::ui::Bundle {
            code: $crate::ui::Code::Source(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/",
                $dir,
                "/editor.js"
            ))),
            file: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/editor.js")),
        };
        #[cfg(not(debug_assertions))]
        let bundle = $crate::ui::Bundle {
            code: $crate::ui::Code::Bytecode(include_bytes!(concat!(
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

/// How long after a plugin's last block its own meters go to rest: longer
/// than any block a host asks for.
const METERS_REST: std::time::Duration = std::time::Duration::from_millis(250);

/// Live Hermes + [`EditorHost`] bridge for one open plugin editor window.
struct Runtime {
    host: EditorHost,
    js: Engine,
    source: Source,
    stamp: Option<SystemTime>,
    revision: u64,
    peaks: [f32; 2],
    /// The plugin's block count when it last moved, and when that was.
    blocks: (u32, Instant),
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
            blocks: (0, Instant::now()),
            last_frame: Instant::now(),
        };
        let reply = rt.settle();
        Ok((rt, reply.commits))
    }

    /// A fresh engine running the source, handed the plugin as it is now.
    fn load(host: &EditorHost, source: &Source) -> Result<Engine, String> {
        let mut js = Engine::new();
        source.run(&mut js, "editor")?;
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
        // The plugin's own meters stand where its last block left them; once
        // the host stops running it, they rest.
        let blocks = self.host.blocks();
        if blocks != self.blocks.0 {
            self.blocks = (blocks, Instant::now());
        }
        let running = self.blocks.1.elapsed() < METERS_REST;
        let values: Vec<f32> = (0..self.host.meters().len())
            .map(|i| if running { self.host.meter(i) } else { 0.0 })
            .collect();
        reply.animate |= values.iter().any(|v| *v != 0.0);
        // Meter 0 is the plugin's output: what `<Meter />` shows in an editor.
        reply.high_rate = Some(HighRate {
            playing: false,
            beats: 0.0,
            meters: vec![(0, self.peaks[0], self.peaks[1])],
            values,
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
    window: Option<UiThread<Window>>,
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
        self.window = Some(UiThread(win));
        Ok(())
    }

    fn detach(&mut self) {
        if let Some(UiThread(win)) = self.window.take() {
            win.close();
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        if let Some(UiThread(win)) = self.window.as_ref() {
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
        let mut rt = UiThread(rt);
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

/// A plugin editor running `js` ([`editor_js!`](crate::editor_js), or the
/// JavaScript as a string): set what differs from the defaults, then
/// [`Editor::view`] it for the host.
///
/// ```ignore
/// pub fn editor(host: EditorHost) -> Box<dyn EditorView> {
///     superb::ui::plugin::editor(superb::editor_js!())
///         .size(420, 220)
///         .resizable((320, 180), (840, 440))
///         .view(host)
/// }
/// ```
pub fn editor(js: impl Into<Bundle>) -> Editor {
    Editor {
        bundle: js.into(),
        size: (420, 220),
        bounds: None,
    }
}

/// A plugin editor to be, from [`editor`].
#[derive(Clone, Debug)]
#[must_use = "an Editor does nothing until its view is handed to the host"]
pub struct Editor {
    bundle: Bundle,
    size: (u32, u32),
    bounds: Option<((u32, u32), (u32, u32))>,
}

impl Editor {
    /// The size the editor opens at, in logical pixels. 420 by 220 unless
    /// set.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    /// Lets the host resize the editor, between `min` and `max` (width and
    /// height in logical pixels). A fixed size unless set.
    pub fn resizable(mut self, min: (u32, u32), max: (u32, u32)) -> Self {
        self.bounds = Some((min, max));
        self
    }

    /// The view the plugin's editor factory returns: it runs the editor on
    /// `host` once the host attaches it to a window.
    pub fn view(self, host: EditorHost) -> Box<dyn EditorView> {
        Box::new(ReactEditor {
            host,
            source: Source::pick(self.bundle, "SUPERB_EDITOR_JS"),
            size: self.size,
            resizable: self.bounds.is_some(),
            bounds: self.bounds.unwrap_or((self.size, self.size)),
            window: None,
        })
    }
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
    use crate::ui::Code;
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

    /// A compressor's gain reduction goes from its audio thread to the
    /// frame the window draws, and rests when nothing runs it.
    #[test]
    fn a_plugins_own_meters_reach_the_screen() {
        type Comp = Fx<crate::dsp::Compressor>;
        let start = |host| {
            let source =
                Source::Embedded(Code::Source(Box::leak(drive_ui_bundle().into_boxed_str())));
            Runtime::start(host, source).expect("Runtime::start").0
        };
        let mut rt = start(EditorHost::preview::<Comp>());
        // The preview's tone is 6 dB over the threshold, at 4:1.
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut heard = 0.0f32;
        while heard < 3.0 && Instant::now() < deadline {
            let reply = rt.frame();
            heard = reply.high_rate.expect("a frame").values[0];
            assert!(heard == 0.0 || reply.animate);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!((3.0..5.0).contains(&heard), "{heard}");

        // Left at 5 dB by a host that stopped: it rests.
        let host = EditorHost::detached::<Comp>();
        host.set_meter(0, 5.0);
        let mut rt = start(host);
        std::thread::sleep(METERS_REST);
        assert_eq!(rt.frame().high_rate.expect("a frame").values, [0.0]);
    }

    #[test]
    fn an_editor_is_a_fixed_size_unless_it_is_resizable() {
        let host = EditorHost::preview::<Fx<TestDrive>>();
        let fixed = editor("").size(300, 100).view(host.clone());
        assert_eq!(fixed.size(), (300, 100));
        assert!(!fixed.resizable());
        assert_eq!(fixed.size_bounds(), ((300, 100), (300, 100)));
        let (min, max) = ((200, 80), (600, 200));
        let free = editor("").resizable(min, max).view(host);
        assert_eq!(free.size(), (420, 220));
        assert!(free.resizable());
        assert_eq!(free.size_bounds(), (min, max));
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
                values: Vec::new(),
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
