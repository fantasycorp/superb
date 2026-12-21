//! The Hermes JS engine, embedded through a small C++ shim over JSI
//! (`shim.cpp`). JS gets these host functions: `__superbCommit(json)`
//! sends a commit's ops to the [`crate::ui::Screen`], `__superbLog(text)`
//! prints, `__superbSend(json)` sends a bridge command to the host,
//! `__superbTake()` returns a JSON array of what the host queued for JS
//! (emptied by the call), and `__superbFrame()` asks for an animation frame
//! (`requestAnimationFrame`).

use std::ffi::{c_char, c_int, c_void, CStr};

#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

type TextFn = extern "C" fn(*mut c_void, *const c_char, usize);
type QueryFn = extern "C" fn(*mut c_void) -> *const c_char;

extern "C" {
    fn superb_hermes_new(
        commit: TextFn,
        log: TextFn,
        send: TextFn,
        take: QueryFn,
        frame: TextFn,
        user: *mut c_void,
    ) -> *mut Raw;
    fn superb_hermes_eval(h: *mut Raw, src: *const c_char, len: usize, url: *const c_char)
        -> c_int;
    fn superb_hermes_call(
        h: *mut Raw,
        name: *const c_char,
        arg: *const c_char,
        len: usize,
    ) -> c_int;
    fn superb_hermes_error(h: *mut Raw) -> *const c_char;
    fn superb_hermes_free(h: *mut Raw);
}

/// What JS sent since the last [`Engine::take`].
#[derive(Default, Debug)]
pub struct Outbox {
    /// Each `__superbCommit` call's JSON, in order.
    pub commits: Vec<String>,
    /// Each `__superbLog` line.
    pub logs: Vec<String>,
    /// Each `__superbSend` call's JSON (bridge commands), in order.
    pub sent: Vec<String>,
    /// Whether JS called `__superbFrame` (wants an animation frame).
    pub frame: bool,
    /// Queued for JS to `__superbTake`.
    pub to_js: Vec<String>,
    /// The last result returned by the take call, kept alive as a C string.
    taken: std::ffi::CString,
}

extern "C" fn on_commit(user: *mut c_void, text: *const c_char, len: usize) {
    // SAFETY: `user` is the Box<Outbox> the Engine owns for the runtime's
    // whole life, and `text` is `len` bytes the shim keeps alive for the call.
    let (out, bytes) = unsafe {
        (
            &mut *user.cast::<Outbox>(),
            std::slice::from_raw_parts(text.cast::<u8>(), len),
        )
    };
    out.commits
        .push(String::from_utf8_lossy(bytes).into_owned());
}

extern "C" fn on_log(user: *mut c_void, text: *const c_char, len: usize) {
    // SAFETY: as in on_commit.
    let (out, bytes) = unsafe {
        (
            &mut *user.cast::<Outbox>(),
            std::slice::from_raw_parts(text.cast::<u8>(), len),
        )
    };
    out.logs.push(String::from_utf8_lossy(bytes).into_owned());
}

extern "C" fn on_send(user: *mut c_void, text: *const c_char, len: usize) {
    // SAFETY: as in on_commit.
    let (out, bytes) = unsafe {
        (
            &mut *user.cast::<Outbox>(),
            std::slice::from_raw_parts(text.cast::<u8>(), len),
        )
    };
    out.sent.push(String::from_utf8_lossy(bytes).into_owned());
}

extern "C" fn on_frame(user: *mut c_void, _text: *const c_char, _len: usize) {
    // SAFETY: as in on_commit.
    unsafe { &mut *user.cast::<Outbox>() }.frame = true;
}

extern "C" fn on_take(user: *mut c_void) -> *const c_char {
    // SAFETY: as in on_commit.
    let out = unsafe { &mut *user.cast::<Outbox>() };
    let items = std::mem::take(&mut out.to_js);
    let json = format!("[{}]", items.join(","));
    out.taken = std::ffi::CString::new(json).unwrap_or_default();
    out.taken.as_ptr()
}

/// One Hermes runtime. Not Send: keep it on the UI thread.
pub struct Engine {
    raw: *mut Raw,
    outbox: Box<Outbox>,
}

impl Engine {
    /// A fresh runtime with the host functions installed.
    pub fn new() -> Engine {
        let mut outbox = Box::<Outbox>::default();
        let user = (&mut *outbox as *mut Outbox).cast::<c_void>();
        // SAFETY: the callbacks match the shim's signature; `user` outlives the runtime (freed after it in Drop).
        let raw = unsafe { superb_hermes_new(on_commit, on_log, on_send, on_take, on_frame, user) };
        Engine { raw, outbox }
    }

    fn check(&self, status: c_int) -> Result<(), String> {
        if status == 0 {
            return Ok(());
        }
        // SAFETY: the shim returns a NUL-terminated string owned by the runtime.
        Err(unsafe { CStr::from_ptr(superb_hermes_error(self.raw)) }
            .to_string_lossy()
            .into_owned())
    }

    /// Runs a script (a bundle), then its microtasks.
    pub fn eval(&mut self, source: &str, url: &str) -> Result<(), String> {
        self.run(source.as_bytes(), url)
    }

    /// Runs a script compiled ahead of time with `hermesc -emit-binary`
    /// (by the same Hermes revision), then its microtasks. Nothing is
    /// parsed or compiled, so it starts sooner than [`Engine::eval`], and
    /// it also runs on the runtime-only Hermes (`libhermes_lean`), which
    /// cannot compile source.
    pub fn eval_bytecode(&mut self, bytecode: &[u8], url: &str) -> Result<(), String> {
        self.run(bytecode, url)
    }

    /// Source or bytecode: Hermes tells them apart by the bytecode's magic
    /// number.
    fn run(&mut self, code: &[u8], url: &str) -> Result<(), String> {
        let url = std::ffi::CString::new(url).map_err(|e| e.to_string())?;
        // SAFETY: pointers and lengths describe live buffers for the call.
        let s =
            unsafe { superb_hermes_eval(self.raw, code.as_ptr().cast(), code.len(), url.as_ptr()) };
        self.check(s)
    }

    /// Calls global function `name` with one string argument.
    pub fn call(&mut self, name: &str, arg: &str) -> Result<(), String> {
        let name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
        // SAFETY: as in eval.
        let s =
            unsafe { superb_hermes_call(self.raw, name.as_ptr(), arg.as_ptr().cast(), arg.len()) };
        self.check(s)
    }

    /// Queues a JSON value for JS to pick up with `__superbTake()`.
    pub fn queue_for_js(&mut self, json: String) {
        self.outbox.to_js.push(json);
    }

    /// Takes what JS sent (what the host queued for JS stays queued).
    pub fn take(&mut self) -> Outbox {
        let to_js = std::mem::take(&mut self.outbox.to_js);
        let out = std::mem::take(&mut *self.outbox);
        self.outbox.to_js = to_js;
        out
    }
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: `raw` came from superb_hermes_new and is freed once.
        unsafe { superb_hermes_free(self.raw) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_runs_and_commits_a_tree() {
        let mut e = Engine::new();
        e.eval(
            r#"
            __superbLog("hello " + [1, 2, 3].map(x => x * 2).join(","));
            Promise.resolve().then(() => __superbCommit(JSON.stringify([
                {op: "create", id: 1, kind: "text", text: "from JS"},
                {op: "append", parent: 0, child: 1}
            ])));
        "#,
            "test.js",
        )
        .unwrap();
        let out = e.take();
        assert_eq!(out.logs, ["hello 2,4,6"]);
        let mut screen = crate::ui::Screen::default();
        screen.commit(&out.commits[0]).unwrap();
        assert_eq!(screen.tree.node(1).unwrap().text, "from JS");
        assert!(!out.frame);
        e.queue_for_js(r#"{"name":"Für Elise ♪"}"#.into());
        e.eval(
            "__superbLog(JSON.parse(__superbTake())[0].name); __superbFrame();",
            "utf8.js",
        )
        .unwrap();
        let out = e.take();
        assert_eq!(out.logs, ["Für Elise ♪"], "take is UTF-8");
        assert!(out.frame);
        assert!(e
            .eval("throw new Error('boom')", "bad.js")
            .unwrap_err()
            .contains("boom"));
    }

    /// The Hermes compiler of the build this crate links.
    fn hermesc() -> std::path::PathBuf {
        std::path::Path::new(env!("SUPERB_HERMES_BUILD")).join("bin/hermesc")
    }

    #[test]
    fn bytecode_runs_like_its_source() {
        let dir = std::env::temp_dir().join(format!("superb-hbc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (js, hbc) = (dir.join("t.js"), dir.join("t.hbc"));
        std::fs::write(
            &js,
            "class A { n() { return 2; } }\n\
             for (let i = 0; i < 1; i++) __superbLog('bytecode ' + new A().n());",
        )
        .unwrap();
        let ok = std::process::Command::new(hermesc())
            .args([
                "-emit-binary",
                "-O",
                "-g1",
                "-block-scoping",
                "-Xes6-class",
                "-out",
            ])
            .arg(&hbc)
            .arg(&js)
            .status()
            .expect("hermesc (superb setup builds it)")
            .success();
        assert!(ok, "hermesc failed");
        let code = std::fs::read(&hbc).unwrap();
        let mut e = Engine::new();
        e.eval_bytecode(&code, "t.hbc").unwrap();
        assert_eq!(e.take().logs, ["bytecode 2"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
