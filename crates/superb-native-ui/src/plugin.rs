//! Embedding a `@superb/react` editor inside a VST3 plugin (`IPlugView`).
//!
//! A plugin crate enables `superb-native-ui` with feature `vst3` and wires
//! `export_vst3!` with one 3-line factory function:
//!
//! ```ignore
//! fn editor(host: EditorHost) -> Box<dyn EditorView> {
//!     superb_native_ui::plugin::editor(host, include_str!("../ui/editor.js"), 420, 220)
//! }
//! export_vst3!(Fx<Drive>, editor = editor);
//! ```
//!
//! The editor reuses the exact `@superb/react` `Snapshot` / `Command` /
//! `HighRate` wire format (a single-track, single-device snapshot on track `0`),
//! so `DevicePanel`, `Control`, `Knob`, `Fader`, `Meter`, `usePlugin`,
//! `ThemeProvider` and Tailwind `className` utilities all work identically
//! inside a VST3 host.

use crate::hermes::Engine;
use crate::window::{self, Content, Input, Reply, Window};
use crate::{HighRate, Screen, UiEvent};
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use serde::Deserialize;
use serde_json::json;
use std::ptr::NonNull;
use std::time::Instant;
use superb::dsp::editor::{EditorHost, EditorView, ParentWindow};
use superb::dsp::{Kind, Unit};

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

/// Live Hermes + [`EditorHost`] bridge for one open plugin editor window.
struct Runtime {
    host: EditorHost,
    js: Engine,
    revision: u64,
    peaks: [f32; 2],
    last_frame: Instant,
}

#[derive(Deserialize)]
pub(crate) struct WireCommand {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    param: Option<WireParam>,
    #[serde(default)]
    gesture: Option<WireGesture>,
}

#[derive(Deserialize)]
pub(crate) struct WireParam {
    param: u32,
}

#[derive(Deserialize)]
pub(crate) struct WireGesture {
    phase: String,
    #[serde(default)]
    value: Option<f32>,
}

impl Runtime {
    fn start(host: EditorHost, bundle: &str) -> Result<(Self, Vec<String>), String> {
        let mut js = Engine::new();
        js.eval(bundle, "editor.js")?;
        let revision = host.revision();
        let snap = snapshot_json(&host);
        js.call("__superbSnapshot", &snap)?;
        js.call("__superbTick", "0")?;
        let mut rt = Self {
            host,
            js,
            revision,
            peaks: [0.0, 0.0],
            last_frame: Instant::now(),
        };
        let reply = rt.settle();
        Ok((rt, reply.commits))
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
        if let Err(e) = self.js.call("__superbTick", &ms.to_string()) {
            eprintln!("plugin editor tick failed: {e}");
        }
        self.sync_from_host();
        let mut reply = self.settle();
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

    fn sync_from_host(&mut self) {
        let rev = self.host.revision();
        if rev != self.revision {
            self.revision = rev;
            let snap = snapshot_json(&self.host);
            if let Err(e) = self.js.call("__superbSnapshot", &snap) {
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
        reply.high_rate = Some(HighRate {
            playing: false,
            beats: 0.0,
            meters: vec![(0, self.peaks[0], self.peaks[1])],
        });
    }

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
            let mut applied = false;
            for json in &out.sent {
                if let Ok(parsed) = serde_json::from_str::<WireCommand>(json) {
                    applied |= apply_command(&self.host, &parsed);
                }
            }
            if applied {
                self.revision = self.host.revision();
                let snap = snapshot_json(&self.host);
                let _ = self.js.call("__superbSnapshot", &snap);
                let _ = self.js.call("__superbTick", "0");
            } else {
                break;
            }
        }
        Reply {
            commits,
            animate,
            high_rate: None,
        }
    }
}

/// Applies one `@superb/react` command JSON to [`EditorHost`].
pub(crate) fn apply_command(host: &EditorHost, cmd: &WireCommand) -> bool {
    if cmd.kind != "param" {
        return false;
    }
    let (Some(param), Some(gesture)) = (&cmd.param, &cmd.gesture) else {
        return false;
    };
    match gesture.phase.as_str() {
        "begin" => {
            host.begin_edit(param.param);
            false
        }
        "perform" => {
            if let Some(v) = gesture.value {
                host.perform_edit(param.param, v);
                true
            } else {
                false
            }
        }
        "end" => {
            host.end_edit(param.param);
            false
        }
        _ => false,
    }
}

/// Builds a `@superb/react` `Snapshot` JSON representing this plugin instance
/// as track `0` with one device whose controls are the plugin's parameters.
pub fn snapshot_json(host: &EditorHost) -> String {
    let info = host.info();
    let values = host.values();
    let controls: Vec<_> = host
        .params()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let id = i as u32;
            let value = values.get(i).copied().unwrap_or(p.default);
            json!({
                "param": { "kind": "plugin", "insert": 0, "param": id },
                "label": p.name,
                "min": p.min,
                "max": p.max,
                "value": value,
                "unit": p.unit.label(),
                "log": p.unit == Unit::Hz,
                "display": host.display(id, value),
            })
        })
        .collect();
    let track_kind = match info.kind {
        Kind::Instrument => "instrument",
        Kind::Effect => "audio",
    };
    let detail = if info.vendor.is_empty() {
        info.version.to_string()
    } else {
        format!("{} · {}", info.vendor, info.version)
    };
    json!({
        "revision": host.revision(),
        "transport": {
            "playing": false,
            "recording": false,
            "looping": false,
            "click": false,
            "tempo": 120.0,
            "meter": [4, 4],
            "beats": 0.0,
            "position": "1.1.1",
        },
        "tracks": [{
            "id": 0,
            "name": info.name,
            "kind": track_kind,
            "index": 0,
            "colour": null,
            "mute": false,
            "solo": false,
            "arm": false,
            "volumeDb": 0.0,
            "pan": 0.0,
        }],
        "clips": [],
        "devices": [{
            "track": 0,
            "devices": [{
                "insert": null,
                "plugin": true,
                "name": info.name,
                "on": true,
                "detail": detail,
                "controls": controls,
            }],
        }],
    })
    .to_string()
}

/// An [`EditorView`] running a `@superb/react` bundle in Hermes inside a
/// parented `baseview` + `vello` child view.
pub struct ReactEditor {
    host: EditorHost,
    bundle: &'static str,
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
        let (rt, commits) = Runtime::start(self.host.clone(), self.bundle)?;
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
        let content = Content {
            screen,
            handler: Some(handler),
        };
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
}

impl Drop for ReactEditor {
    fn drop(&mut self) {
        self.detach();
    }
}

/// Creates a fixed-size `@superb/react` VST3 editor view.
pub fn editor(
    host: EditorHost,
    bundle: &'static str,
    width: u32,
    height: u32,
) -> Box<dyn EditorView> {
    Box::new(ReactEditor {
        host,
        bundle,
        size: (width, height),
        resizable: false,
        bounds: ((width, height), (width, height)),
        window: None,
    })
}

/// Creates a resizable `@superb/react` VST3 editor view with logical size bounds.
pub fn editor_resizable(
    host: EditorHost,
    bundle: &'static str,
    width: u32,
    height: u32,
    min: (u32, u32),
    max: (u32, u32),
) -> Box<dyn EditorView> {
    Box::new(ReactEditor {
        host,
        bundle,
        size: (width, height),
        resizable: true,
        bounds: (min, max),
        window: None,
    })
}

#[cfg(all(test, feature = "vst3"))]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::sync::Mutex;
    use superb::dsp::vst3::{factory_with_editor, EditorHost, EditorView};
    use superb::dsp::{Effect, Fx, Info, Lowpass, Param, Params};

    #[derive(Default)]
    struct TestDrive {
        tone: [Lowpass; 2],
    }

    impl Effect for TestDrive {
        const PARAMS: &[Param] = &[
            Param::db("Drive", 12.0).range(0.0, 36.0),
            Param::hz("Tone", 6_000.0).range(400.0, 18_000.0),
            Param::db("Output", -3.0).range(-24.0, 6.0),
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
        let bundle_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/plugins/drive-ui/ui/editor.js");
        let bundle = std::fs::read_to_string(&bundle_path)
            .expect("examples/plugins/drive-ui/ui/editor.js should be bundled");

        let (mut rt, commits) = Runtime::start(host.clone(), &bundle).expect("Runtime::start");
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

        // Verify UI -> host parameter gesture through apply_command.
        let rev_before = host.revision();
        assert!(!apply_command(
            &host,
            &WireCommand {
                kind: "param".into(),
                param: Some(WireParam { param: 0 }),
                gesture: Some(WireGesture {
                    phase: "begin".into(),
                    value: None,
                }),
            }
        ));
        assert!(apply_command(
            &host,
            &WireCommand {
                kind: "param".into(),
                param: Some(WireParam { param: 0 }),
                gesture: Some(WireGesture {
                    phase: "perform".into(),
                    value: Some(24.0),
                }),
            }
        ));
        assert!(!apply_command(
            &host,
            &WireCommand {
                kind: "param".into(),
                param: Some(WireParam { param: 0 }),
                gesture: Some(WireGesture {
                    phase: "end".into(),
                    value: None,
                }),
            }
        ));
        assert!(host.revision() > rev_before);
        assert_eq!(host.value(0), Some(24.0));

        // Verify host -> UI automation sync: setParamNormalized updates React on next tick.
        assert_eq!(unsafe { controller.setParamNormalized(1, 0.5) }, 0);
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
        let rgba = crate::offscreen::render(&scene, 840, 400).expect("render");
        assert!(rgba.iter().any(|&b| b != 0), "rendered image is blank");
        if let Ok(out) = std::env::var("SUPERB_VST3_PNG") {
            crate::offscreen::save_png(std::path::Path::new(&out), &rgba, 840, 400)
                .expect("save_png");
        }
    }
}
