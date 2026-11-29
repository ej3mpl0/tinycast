//! One running extension command: a `node raycast-runtime.js` child process spoken to over
//! newline-delimited JSON (host → runtime on stdin; runtime → host on stdout, each protocol line
//! prefixed with `\x1e` so stray output from the extension can't be mistaken for protocol).

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const RUNTIME_JS: &str = include_str!("../../assets/raycast-runtime.js");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// Writes the embedded runtime next to the other caches, once per version of its contents.
fn runtime_path() -> std::io::Result<PathBuf> {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in RUNTIME_JS.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let path = crate::paths::cache_dir().join(format!("raycast-runtime-{hash:016x}.js"));
    if !path.exists() {
        crate::paths::write_atomic(&path, RUNTIME_JS.as_bytes())?;
    }
    Ok(path)
}

pub struct Session {
    pub id: u64,
    child: Option<Child>,
    stdin: ChildStdin,
}

impl Session {
    /// `deliver(session_id, message)` runs on a reader thread for every protocol message; it gets
    /// `{"t":"exit"}` once the process is gone.
    pub fn spawn(
        node: &Path,
        cwd: &Path,
        start: Value,
        deliver: impl Fn(u64, Value) + Send + Clone + 'static,
    ) -> Result<Self, String> {
        let runtime = runtime_path().map_err(|e| format!("could not write the extension runtime: {e}"))?;
        let mut child = Command::new(node)
            .arg("--enable-source-maps")
            .arg(&runtime)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NODE_NO_WARNINGS", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("could not start Node.js ({}): {e}", node.display()))?;
        let id = NEXT_SESSION.fetch_add(1, Ordering::SeqCst);
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;

        let out_deliver = deliver.clone();
        std::thread::Builder::new()
            .name(format!("ext-{id}-out"))
            .spawn(move || {
                let reader = BufReader::with_capacity(1 << 16, stdout);
                for line in reader.split(b'\n').map_while(Result::ok) {
                    let Some(rest) = line.strip_prefix(b"\x1e") else {
                        let text = String::from_utf8_lossy(&line);
                        if !text.trim().is_empty() {
                            crate::logging::info(&format!("ext[{id}] stdout: {}", text.trim_end()));
                        }
                        continue;
                    };
                    match serde_json::from_slice::<Value>(rest) {
                        Ok(message) => out_deliver(id, message),
                        Err(err) => crate::logging::error(&format!("ext[{id}] bad message: {err}")),
                    }
                }
                out_deliver(id, json!({ "t": "exit" }));
            })
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name(format!("ext-{id}-err"))
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        crate::logging::info(&format!("ext[{id}] stderr: {line}"));
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let mut line = serde_json::to_vec(&start).map_err(|e| e.to_string())?;
        line.push(b'\n');
        stdin.write_all(&line).map_err(|e| e.to_string())?;
        stdin.flush().ok();
        Ok(Self { id, child: Some(child), stdin })
    }

    pub fn send(&mut self, message: Value) {
        if let Ok(mut line) = serde_json::to_vec(&message) {
            line.push(b'\n');
            if self.stdin.write_all(&line).is_err() || self.stdin.flush().is_err() {
                crate::logging::error(&format!("ext[{}] runtime is gone", self.id));
            }
        }
    }

    pub fn dispatch(&mut self, handler: &str, args: Vec<Value>, completes: bool) {
        self.send(json!({ "t": "dispatch", "handler": handler, "args": args, "completes": completes }));
    }

    pub fn settle(&mut self, id: u64, result: Result<Value, String>) {
        let message = match result {
            Ok(value) => json!({ "t": "settle", "id": id, "ok": true, "value": value }),
            Err(error) => json!({ "t": "settle", "id": id, "ok": false, "error": error }),
        };
        self.send(message);
    }

    pub fn pop(&mut self) {
        self.send(json!({ "t": "pop" }));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.send(json!({ "t": "stop" }));
        let Some(mut child) = self.child.take() else { return };
        // Give the runtime a moment to unmount cleanly, then make sure it is gone.
        std::thread::spawn(move || {
            for _ in 0..20 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}
