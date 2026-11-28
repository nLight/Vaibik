//! The approval gesture: a short double action on the transmitter (HID reports 2 = arm,
//! 3 = commit, carrying the same token) presses Send on the focused Codex or ChatGPT
//! prompt. "Arm" starts the helper (`--approval`), which locates the prompt and answers
//! "true" when it can act; "commit" within the lifetime tells it to send. Anything else
//! (a late commit, a new press) cancels. Moved over from the former Tauri companion.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_millis(575);

#[derive(Default)]
struct State {
    pending: Option<Pending>,
    last_token: Option<u32>,
}

struct Pending {
    token: u32,
    at: Instant,
    child: Child,
    stdin: Option<ChildStdin>,
    ready: Arc<AtomicBool>,
    committed: bool,
}

fn state() -> &'static Arc<Mutex<State>> {
    static STATE: OnceLock<Arc<Mutex<State>>> = OnceLock::new();
    STATE.get_or_init(|| Arc::new(Mutex::new(State::default())))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Arm,
    Commit,
}

/// Decodes an approval report: `[1, 2|3, token u32 LE, 0, 0]`.
pub fn decode(data: &[u8]) -> Option<(Edge, u32)> {
    if data.len() != 8 || data[0] != 1 || data[6] != 0 || data[7] != 0 {
        return None;
    }
    let edge = match data[1] {
        2 => Edge::Arm,
        3 => Edge::Commit,
        _ => return None,
    };
    Some((edge, u32::from_le_bytes(data[2..6].try_into().unwrap())))
}

pub fn edge(edge: Edge, token: u32) {
    let now = Instant::now();
    let mut guard = state().lock().unwrap();
    match edge {
        Edge::Commit => {
            let Some(pending) = guard.pending.as_mut() else { return };
            if pending.token != token || pending.committed {
                return;
            }
            if !pending.ready.load(Ordering::Relaxed) || now.duration_since(pending.at) > LIFETIME {
                if let Some(mut pending) = guard.pending.take() {
                    let _ = pending.child.kill();
                    let _ = pending.child.wait();
                }
                return;
            }
            pending.committed = true;
            if let Some(stdin) = pending.stdin.as_mut() {
                let _ = stdin.write_all(b"commit\n");
                let _ = stdin.flush();
            }
        }
        Edge::Arm => {
            if guard.last_token == Some(token) {
                return;
            }
            if let Some(mut pending) = guard.pending.take() {
                let _ = pending.child.kill();
                let _ = pending.child.wait();
            }
            guard.last_token = Some(token);
            let Some(helper) = crate::engine::helper() else { return };
            let Ok(mut child) = Command::new(helper)
                .arg("--approval")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            let stdin = child.stdin.take();
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return;
            };
            let ready = Arc::new(AtomicBool::new(false));
            guard.pending = Some(Pending { token, at: now, child, stdin, ready: ready.clone(), committed: false });
            drop(guard);
            std::thread::spawn(move || {
                let mut line = String::new();
                if BufReader::new(stdout).read_line(&mut line).is_ok() && line.trim() == "true" {
                    ready.store(true, Ordering::Relaxed);
                } else {
                    cancel_token(token);
                }
            });
            std::thread::spawn(move || {
                std::thread::sleep(LIFETIME);
                cancel_token(token);
            });
        }
    }
}

/// A PTT press or a recording cancels a pending approval.
pub fn cancel() {
    if let Some(mut pending) = state().lock().unwrap().pending.take() {
        let _ = pending.child.kill();
        let _ = pending.child.wait();
    }
}

fn cancel_token(token: u32) {
    let mut guard = state().lock().unwrap();
    // A committed approval is left to finish sending; the helper exits on its own.
    if guard.pending.as_ref().is_some_and(|pending| pending.token == token && !pending.committed) {
        if let Some(mut pending) = guard.pending.take() {
            let _ = pending.child.kill();
            let _ = pending.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_reports_decode() {
        assert_eq!(decode(&[1, 2, 0x78, 0x56, 0x34, 0x12, 0, 0]), Some((Edge::Arm, 0x12345678)));
        assert_eq!(decode(&[1, 3, 1, 0, 0, 0, 0, 0]), Some((Edge::Commit, 1)));
        assert_eq!(decode(&[1, 2, 1, 0, 0, 0, 1, 0]), None, "non-zero tail is not an approval");
        assert_eq!(decode(&[1, 1, 0, 0, 0, 0, 0, 0]), None);
    }
}
