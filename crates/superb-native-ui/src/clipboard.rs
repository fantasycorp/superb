//! Lightweight cross-platform text clipboard for desktop windows (no GPL
//! dependencies; no-op on `wasm32`).

/// Reads plain UTF-8 text from the OS clipboard, if available.
#[cfg(target_os = "macos")]
pub fn read_text() -> Option<String> {
    let out = std::process::Command::new("pbpaste").output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())
        .flatten()
}

/// Writes plain UTF-8 text to the OS clipboard.
#[cfg(target_os = "macos")]
pub fn write_text(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = std::process::Command::new("pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Reads plain UTF-8 text from the OS clipboard, if available.
#[cfg(target_os = "linux")]
pub fn read_text() -> Option<String> {
    for (cmd, args) in [
        ("wl-paste", &["--no-newline"][..]),
        ("xclip", &["-o", "-selection", "clipboard"][..]),
        ("xsel", &["--clipboard", "--output"][..]),
    ] {
        if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
            if out.status.success() {
                if let Ok(s) = String::from_utf8(out.stdout) {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Writes plain UTF-8 text to the OS clipboard.
#[cfg(target_os = "linux")]
pub fn write_text(text: &str) -> bool {
    use std::io::Write;
    for (cmd, args) in [
        ("wl-copy", &[][..]),
        ("xclip", &["-selection", "clipboard"][..]),
        ("xsel", &["--clipboard", "--input"][..]),
    ] {
        if let Ok(mut child) = std::process::Command::new(cmd)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().is_ok_and(|s| s.success()) {
                return true;
            }
        }
    }
    false
}

/// Reads plain UTF-8 text from the OS clipboard, if available.
#[cfg(target_os = "windows")]
pub fn read_text() -> Option<String> {
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8(out.stdout).ok())
        .flatten()
        .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
}

/// Writes plain UTF-8 text to the OS clipboard.
#[cfg(target_os = "windows")]
pub fn write_text(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = std::process::Command::new("clip")
        .stdin(std::process::Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Reads plain UTF-8 text from the OS clipboard (no-op on unsupported targets).
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn read_text() -> Option<String> {
    None
}

/// Writes plain UTF-8 text to the OS clipboard (no-op on unsupported targets).
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn write_text(_text: &str) -> bool {
    false
}
