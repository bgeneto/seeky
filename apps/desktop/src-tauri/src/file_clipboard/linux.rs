//! Linux file clipboard (`text/uri-list` via `wl-copy` on Wayland or `xclip` on X11).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::encode_file_uri;

pub(super) fn copy_file(path: &Path) -> Result<(), String> {
    let payload = format!("{}\r\n", encode_file_uri(path)?);
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();

    let candidates: &[(&str, &[&str])] = if wayland {
        &[
            ("wl-copy", &["--type", "text/uri-list"]),
            ("xclip", &["-selection", "clipboard", "-t", "text/uri-list"]),
        ]
    } else {
        &[
            ("xclip", &["-selection", "clipboard", "-t", "text/uri-list"]),
            ("wl-copy", &["--type", "text/uri-list"]),
        ]
    };

    let mut last_error = String::new();
    for (program, args) in candidates {
        match run_clipboard_tool(program, args, payload.as_bytes()) {
            Ok(()) => return Ok(()),
            Err(err) => last_error = err,
        }
    }
    Err(format!(
        "failed to copy file to clipboard (requires wl-copy or xclip): {last_error}"
    ))
}

fn run_clipboard_tool(program: &str, args: &[&str], payload: &[u8]) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("{program}: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload)
            .map_err(|err| format!("{program} stdin: {err}"))?;
    }
    let status = child
        .wait()
        .map_err(|err| format!("{program} wait: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}
