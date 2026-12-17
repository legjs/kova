//! An embedded interactive CLI session for in-app authorization.
//!
//! `gh auth login` and `tea login add` are interactive terminal programs.
//! This runs them behind a pseudo-terminal (macOS `posix_openpt`), reads
//! their output on a thread (stripping ANSI control sequences), lets the
//! dialog feed input lines and wakes the UI when new output or the exit
//! arrives. The CLI keeps owning the token; Kova only shows the session.

use std::sync::{Arc, Mutex};

use cpui::Waker;

use crate::credentials::CommandRun;

/// An interactive process attached to a pseudo-terminal.
#[derive(Clone)]
pub struct AuthSession {
    output: Arc<Mutex<String>>,
    exit: Arc<Mutex<Option<i32>>>,
    #[cfg(target_os = "macos")]
    master: Arc<Mutex<std::fs::File>>,
    #[cfg(target_os = "macos")]
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl AuthSession {
    /// The cleaned output so far.
    pub fn output(&self) -> String {
        self.output
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default()
    }

    /// Whether the process has exited.
    pub fn finished(&self) -> bool {
        self.exit.lock().map(|code| code.is_some()).unwrap_or(false)
    }

    /// The exit code once finished (None while running or if signalled).
    pub fn exit_code(&self) -> Option<i32> {
        self.exit.lock().ok().and_then(|code| *code)
    }

    /// Sends one line to the process' stdin.
    pub fn write_line(&self, line: &str) {
        #[cfg(target_os = "macos")]
        {
            use std::io::Write;
            if let Ok(mut master) = self.master.lock() {
                let _ = master.write_all(line.as_bytes());
                let _ = master.write_all(b"\n");
                let _ = master.flush();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = line;
    }

    /// Ends the process if it is still running.
    pub fn kill(&self) {
        #[cfg(target_os = "macos")]
        if let Ok(mut child) = self.child.lock() {
            if let Some(child) = child.as_mut() {
                let _ = child.kill();
            }
        }
    }
}

/// Starts `program args` behind a pseudo-terminal. `waker` is woken when
/// new output arrives and when the process exits.
#[cfg(target_os = "macos")]
pub fn spawn(program: &str, args: &[&str], waker: Waker) -> Result<AuthSession, String> {
    spawn_with(program, args, waker, false)
}

/// Like [`spawn`], and with `auto` the GitHub web-login prompts are
/// answered automatically: the "Authenticate Git…" confirmation is
/// answered Yes (which also points git at gh's credentials) and the
/// "Press Enter to open…" prompt opens the browser (the device code was
/// already copied to the clipboard by `--clipboard`). The user only does
/// the browser part. Every terminal cursor-position query (`ESC[6n`) is
/// answered too, since gh's prompt library waits for it and a plain pty
/// does not reply.
#[cfg(target_os = "macos")]
pub fn spawn_with(
    program: &str,
    args: &[&str],
    waker: Waker,
    auto: bool,
) -> Result<AuthSession, String> {
    use std::ffi::{c_char, CStr};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::{Command, Stdio};

    const O_RDWR: i32 = 0x2;
    const O_NOCTTY: i32 = 0x20000;

    extern "C" {
        fn posix_openpt(flags: i32) -> i32;
        fn grantpt(fd: i32) -> i32;
        fn unlockpt(fd: i32) -> i32;
        fn ptsname(fd: i32) -> *mut c_char;
    }

    let master_fd = unsafe { posix_openpt(O_RDWR | O_NOCTTY) };
    if master_fd < 0 {
        return Err(crate::i18n::t("后端不支持此操作").to_string());
    }
    unsafe {
        if grantpt(master_fd) != 0 || unlockpt(master_fd) != 0 {
            return Err(crate::i18n::t("后端不支持此操作").to_string());
        }
    }
    let name = unsafe { ptsname(master_fd) };
    if name.is_null() {
        return Err(crate::i18n::t("后端不支持此操作").to_string());
    }
    let slave_path = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .to_string();
    let slave = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NOCTTY)
        .open(&slave_path)
        .map_err(|error| format!("{error}"))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env("TERM", "xterm-256color")
        .env("PATH", tool_path())
        .stdin(Stdio::from(
            slave.try_clone().map_err(|error| format!("{error}"))?,
        ))
        .stdout(Stdio::from(
            slave.try_clone().map_err(|error| format!("{error}"))?,
        ))
        .stderr(Stdio::from(slave));
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(crate::i18n::format_missing(program));
        }
        Err(error) => return Err(error.to_string()),
    };
    let master = unsafe { File::from_raw_fd(master_fd) };
    let mut reader = master.try_clone().map_err(|error| format!("{error}"))?;
    let mut responder = master.try_clone().map_err(|error| format!("{error}"))?;
    let output = Arc::new(Mutex::new(String::new()));
    let exit = Arc::new(Mutex::new(None));
    let session = AuthSession {
        output: Arc::clone(&output),
        exit: Arc::clone(&exit),
        master: Arc::new(Mutex::new(master)),
        child: Arc::new(Mutex::new(Some(child))),
    };
    let child_handle = Arc::clone(&session.child);
    std::thread::spawn(move || {
        let mut strip = AnsiStrip::default();
        let mut buffer = [0u8; 1024];
        let mut auto_seen = String::new();
        let mut git_answered = false;
        let mut enter_sent = false;
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let chunk = &buffer[..count];
                    // Terminal cursor-position report: gh's prompt library
                    // (survey) waits for the terminal's answer before it
                    // repaints and reads input.
                    let queries = chunk
                        .windows(4)
                        .filter(|window| *window == b"\x1b[6n")
                        .count();
                    for _ in 0..queries {
                        let _ = responder.write_all(b"\x1b[1;1R");
                    }
                    let _ = responder.flush();
                    let text = strip.feed(&String::from_utf8_lossy(chunk));
                    if !text.is_empty() {
                        if auto {
                            auto_seen.push_str(&text);
                            if !git_answered
                                && auto_seen
                                    .contains("Authenticate Git with your GitHub credentials")
                            {
                                let _ = responder.write_all(b"Y\r");
                                let _ = responder.flush();
                                git_answered = true;
                            }
                            if !enter_sent && auto_seen.contains("Press Enter to open") {
                                // The browser opens now; the one-time code
                                // is already on the clipboard from --clipboard.
                                let _ = responder.write_all(b"\r");
                                let _ = responder.flush();
                                enter_sent = true;
                            }
                        }
                        if let Ok(mut guard) = output.lock() {
                            guard.push_str(&text);
                        }
                        waker.wake();
                    }
                }
            }
        }
        let leftover = strip.finish();
        if !leftover.is_empty() {
            if let Ok(mut guard) = output.lock() {
                guard.push_str(&leftover);
            }
        }
        if let Ok(mut guard) = child_handle.lock() {
            if let Some(child) = guard.as_mut() {
                let code = child.wait().ok().and_then(|status| status.code());
                if let Ok(mut exit) = exit.lock() {
                    *exit = Some(code.unwrap_or(-1));
                }
            }
        }
        waker.wake();
    });
    Ok(session)
}

/// Non-macOS stub: no pty sessions here.
#[cfg(not(target_os = "macos"))]
pub fn spawn(_program: &str, _args: &[&str], _waker: Waker) -> Result<AuthSession, String> {
    Err(crate::i18n::t("后端不支持此操作").to_string())
}

/// Non-macOS stub.
#[cfg(not(target_os = "macos"))]
pub fn spawn_with(
    _program: &str,
    _args: &[&str],
    _waker: Waker,
    _auto: bool,
) -> Result<AuthSession, String> {
    Err(crate::i18n::t("后端不支持此操作").to_string())
}

/// PATH with the usual tool directories added (the same directories the
/// credential runner uses).
#[cfg(target_os = "macos")]
fn tool_path() -> String {
    let mut path = std::env::var("PATH").unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        for extra in [
            std::path::PathBuf::from("/usr/local/bin"),
            std::path::PathBuf::from("/opt/homebrew/bin"),
            home.join(".cargo/bin"),
        ] {
            let entry = extra.display().to_string();
            if !path.split(':').any(|part| part == entry) {
                path = format!("{entry}:{path}");
            }
        }
    }
    path
}

/// Strips ANSI escape sequences and control characters from terminal
/// output, keeping newlines and tabs; a lone carriage return becomes a
/// newline (progress lines stay readable).
#[derive(Default)]
struct AnsiStrip {
    state: StripState,
    pending: String,
}

#[derive(Default, PartialEq)]
enum StripState {
    #[default]
    Text,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

impl AnsiStrip {
    fn feed(&mut self, input: &str) -> String {
        self.pending.push_str(input);
        let chars: Vec<char> = self.pending.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            match self.state {
                StripState::Text => match c {
                    '\u{1b}' => {
                        self.state = StripState::Esc;
                        i += 1;
                    }
                    '\r' => {
                        // A CRLF pair is one newline.
                        if chars.get(i + 1) == Some(&'\n') {
                            i += 1;
                        } else {
                            out.push('\n');
                            i += 1;
                        }
                    }
                    '\n' | '\t' => {
                        out.push(c);
                        i += 1;
                    }
                    c if c.is_control() => i += 1,
                    c => {
                        out.push(c);
                        i += 1;
                    }
                },
                StripState::Esc => match c {
                    '[' => {
                        self.state = StripState::Csi;
                        i += 1;
                    }
                    ']' => {
                        self.state = StripState::Osc;
                        i += 1;
                    }
                    _ => {
                        self.state = StripState::Text;
                        i += 1;
                    }
                },
                StripState::Csi => {
                    i += 1;
                    if ('@'..='~').contains(&c) {
                        self.state = StripState::Text;
                    }
                }
                StripState::Osc => {
                    if c == '\u{7}' {
                        self.state = StripState::Text;
                        i += 1;
                    } else if c == '\u{1b}' {
                        self.state = StripState::OscEsc;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                StripState::OscEsc => {
                    i += 1;
                    if c == '\\' {
                        self.state = StripState::Text;
                    } else {
                        self.state = StripState::Osc;
                    }
                }
            }
        }
        // Keep any trailing partial escape sequence for the next chunk.
        if self.state == StripState::Text {
            self.pending.clear();
        } else if let Some(pos) = self.pending.rfind('\u{1b}') {
            self.pending = self.pending[pos..].to_string();
        } else {
            self.pending.clear();
        }
        out
    }

    fn finish(&mut self) -> String {
        self.pending.clear();
        String::new()
    }
}

/// A `CommandRun` adapter used by the dialog to check whether the CLI is
/// installed; kept here so the session module owns the tool search paths.
pub fn tool_available(program: &str, run: &dyn CommandRun) -> bool {
    let args: &[&str] = match program {
        "gh" => &["--version"],
        "tea" => &["--version"],
        _ => return true,
    };
    matches!(
        run.run(program, args),
        Ok(Some(captured)) if captured.success
    )
}

/// Builds the display text for a session's state (used by the dialog).
pub fn session_status(session: &AuthSession) -> String {
    if !session.finished() {
        return crate::i18n::t("授权中…").to_string();
    }
    match session.exit_code() {
        Some(0) => crate::i18n::t("授权完成").to_string(),
        Some(code) => format!("{} ({code})", crate::i18n::t("授权失败")),
        None => crate::i18n::t("授权失败").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    fn waker_signal() -> (Waker, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(false));
        let cloned = Arc::clone(&flag);
        let waker = Waker::new(move || cloned.store(true, Ordering::Relaxed));
        (waker, flag)
    }

    fn wait_until(mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if check() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting");
    }

    #[test]
    fn ansi_sequences_and_control_characters_are_stripped() {
        let mut strip = AnsiStrip::default();
        let out = strip.feed("\u{1b}[31mred\u{1b}[0m\r\nplain\rnext\u{1b}]0;title\u{7}!");
        assert_eq!(out, "red\nplain\nnext!");
    }

    #[test]
    fn an_escape_sequence_split_across_chunks_still_disappears() {
        let mut strip = AnsiStrip::default();
        let first = strip.feed("a\u{1b}[3");
        let second = strip.feed("1mb");
        assert!(!format!("{first}{second}").contains('\u{1b}'));
        assert!(format!("{first}{second}").contains('a'));
        assert!(format!("{first}{second}").contains('b'));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pty_session_round_trips_input_output_and_exit() {
        let (waker, woken) = waker_signal();
        let session = spawn(
            "/bin/sh",
            &[
                "-c",
                "printf 'ready\\n'; read line; echo \"got:$line\"; exit 0",
            ],
            waker,
        )
        .expect("spawn pty");
        wait_until(|| session.output().contains("ready"));
        session.write_line("hello");
        wait_until(|| session.finished());
        let out = session.output();
        assert!(out.contains("got:hello"), "{out:?}");
        assert_eq!(session.exit_code(), Some(0));
        assert!(woken.load(Ordering::Relaxed), "the waker was called");
        assert_eq!(session_status(&session), "授权完成");
    }

    /// Automatic mode answers gh's two prompts: the git-credentials
    /// confirmation (Y) and the Enter-to-open-browser prompt.
    #[cfg(target_os = "macos")]
    #[test]
    fn auto_mode_answers_the_github_login_prompts() {
        let (waker, _) = waker_signal();
        let session = spawn_with(
            "/bin/sh",
            &[
                "-c",
                "printf '? Authenticate Git with your GitHub credentials? (Y/n) '; read a; echo \"git:$a\"; printf 'Press Enter to open https://github.com/login/device in your browser... '; read b; echo \"opened\"",
            ],
            waker,
            true,
        )
        .expect("spawn pty");
        wait_until(|| session.finished());
        let out = session.output();
        assert!(out.contains("git:Y"), "{out:?}");
        assert!(out.contains("opened"), "{out:?}");
        assert_eq!(session.exit_code(), Some(0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn missing_programs_are_reported_as_an_error() {
        let (waker, _) = waker_signal();
        let error = spawn("/no/such/program", &[], waker).err().expect("error");
        assert!(!error.is_empty());
    }
}
