//! A recording played on this machine, by whichever player it has.
//!
//! **What is played was named by a transcript**, which anything an agent read may have written. So a
//! player is only ever given a private file whose bytes begin as sound does, under a name made here,
//! with playlists, network and its own scripts off: a player asked to open a playlist opens what the
//! playlist says.

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use std::fs::DirBuilder;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Mpv,
    Ffplay,
    /// Plays a file from its start, and is paused by being stopped.
    Plain(&'static str),
}

const TOOLS: [Tool; 5] = [
    Tool::Mpv,
    Tool::Ffplay,
    Tool::Plain("afplay"),
    Tool::Plain("pw-play"),
    Tool::Plain("paplay"),
];

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Mpv => "mpv",
            Self::Ffplay => "ffplay",
            Self::Plain(name) => name,
        }
    }
}

/// What a press on the row of the recording being played asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    Toggle,
    Stop,
    By(i32),
    /// How far through, in thousandths.
    To(u16),
}

/// By the type a node or a record gave it, or by the name where that says nothing.
pub fn named(mime: Option<&str>, name: Option<&str>) -> bool {
    if mime.is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("audio/")) {
        return true;
    }
    let ext = name
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("mp3" | "wav" | "ogg" | "oga" | "opus" | "flac" | "m4a" | "aac" | "aif" | "aiff" | "weba")
    )
}

/// The extension of a sound by how its bytes begin, which no playlist or script does.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    let at = |from: usize, what: &[u8]| bytes.get(from..from + what.len()) == Some(what);
    Some(match bytes {
        _ if at(0, b"RIFF") && at(8, b"WAVE") => "wav",
        _ if at(0, b"OggS") => "ogg",
        _ if at(0, b"fLaC") => "flac",
        _ if at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) => "aiff",
        _ if at(4, b"ftyp") => "m4a",
        _ if at(0, b"\x1a\x45\xdf\xa3") => "weba",
        _ if at(0, b"ID3") => "mp3",
        [0xff, second, ..] if second & 0xf6 == 0xf0 => "aac",
        [0xff, second, ..] if second & 0xe0 == 0xe0 => "mp3",
        _ => return None,
    })
}

/// A directory of this client's own, gone with the recording in it.
struct Kept(PathBuf);

impl Kept {
    fn new(bytes: &[u8], ext: &str) -> std::io::Result<(Self, PathBuf)> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let under = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = under.join(format!("kampr-sound-{}-{nanos}-{n}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir)?;
        let kept = Self(dir);
        let file = kept.0.join(format!("sound.{ext}"));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?
            .write_all(bytes)?;
        Ok((kept, file))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Playing {
    pub name: String,
    tool: Tool,
    program: PathBuf,
    file: PathBuf,
    child: Child,
    /// What was played before the clock last started, and when that was; none while paused.
    played: Duration,
    since: Option<Instant>,
    length: Option<Duration>,
    /// Asked for the length, for a player that does not say.
    probe: Option<Child>,
    wire: Option<UnixStream>,
    heard: Vec<u8>,
    kept: Kept,
}

#[derive(Default)]
pub struct Sounds {
    players: Vec<(Tool, PathBuf)>,
    probe: Option<PathBuf>,
    /// The speakers are not where this client runs.
    remote: bool,
    playing: Option<Playing>,
}

fn find(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().map(|dir| dir.join(name)).find(|p| p.is_file())
}

pub fn over_ssh() -> bool {
    ["SSH_CONNECTION", "SSH_TTY", "SSH_CLIENT"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

impl Sounds {
    pub fn system() -> Self {
        let dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).filter(|p| p.is_absolute()).collect())
            .unwrap_or_default();
        Self::with(&dirs, over_ssh())
    }

    pub fn with(dirs: &[PathBuf], remote: bool) -> Self {
        Self {
            players: TOOLS
                .into_iter()
                .filter_map(|tool| Some((tool, find(tool.name(), dirs)?)))
                .collect(),
            probe: find("ffprobe", dirs),
            remote,
            playing: None,
        }
    }

    pub fn playing(&self) -> Option<&Playing> {
        self.playing.as_ref()
    }

    /// `Err` is why it stays a file, for somebody to save.
    pub fn play(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.playing = None;
        if self.remote {
            return Err("this client is over ssh, where its sound would not reach you".into());
        }
        let Some((tool, program)) = self.players.first().cloned() else {
            return Err("no player here (mpv, ffplay, afplay, pw-play or paplay)".into());
        };
        let ext = kind(bytes).ok_or("it does not begin as a recording does")?;
        let (kept, file) = Kept::new(bytes, ext).map_err(|e| e.to_string())?;
        let child = spawn(tool, &program, &file, &kept.0, Duration::ZERO)
            .map_err(|e| format!("{} would not start: {e}", tool.name()))?;
        let probe = self
            .probe
            .as_ref()
            .filter(|_| tool != Tool::Mpv)
            .and_then(|probe| {
                Command::new(probe)
                    .args(["-v", "error", "-protocol_whitelist", "file"])
                    .args(["-show_entries", "format=duration", "-of", "csv=p=0"])
                    .arg(&file)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            });
        self.playing = Some(Playing {
            name: name.to_string(),
            tool,
            program,
            file,
            child,
            played: Duration::ZERO,
            since: Some(Instant::now()),
            length: None,
            probe,
            wire: None,
            heard: Vec::new(),
            kept,
        });
        Ok(())
    }

    /// Takes in what the player says. `Some` is what to tell somebody about one that gave up.
    pub fn poll(&mut self) -> Option<String> {
        let playing = self.playing.as_mut()?;
        playing.listen();
        let status = playing.child.try_wait().ok().flatten()?;
        let playing = self.playing.take()?;
        (!status.success()).then(|| format!("{} could not play {}", playing.tool.name(), playing.name))
    }

    /// `false` is a player that cannot do it.
    pub fn turn(&mut self, knob: Knob) -> bool {
        let Some(playing) = self.playing.as_mut() else {
            return true;
        };
        match knob {
            Knob::Stop => {
                self.playing = None;
                true
            }
            Knob::Toggle => playing.toggle(),
            Knob::By(seconds) => {
                let by = Duration::from_secs(seconds.unsigned_abs().into());
                let at = match seconds < 0 {
                    true => playing.at().saturating_sub(by),
                    false => playing.at() + by,
                };
                playing.seek(at)
            }
            Knob::To(thousandths) => match playing.length {
                Some(length) => playing.seek(length * thousandths.min(1000).into() / 1000),
                None => false,
            },
        }
    }
}

fn spawn(tool: Tool, program: &Path, file: &Path, dir: &Path, from: Duration) -> std::io::Result<Child> {
    let mut command = Command::new(program);
    match tool {
        Tool::Mpv => {
            let socket = format!("--input-ipc-server={}", dir.join("mpv").display());
            command
                .args(["--no-config", "--no-video", "--no-terminal", "--load-scripts=no"])
                .args(["--ytdl=no", "--autoload-files=no", "--access-references=no"])
                .args(["--demuxer=lavf", "--demuxer-lavf-o=protocol_whitelist=[file]"])
                .arg(socket)
                .arg("--");
        }
        Tool::Ffplay => {
            command
                .args(["-nodisp", "-autoexit", "-vn", "-loglevel", "quiet"])
                .args(["-protocol_whitelist", "file"])
                .args(["-ss", &format!("{:.1}", from.as_secs_f32())])
                .arg("-i");
        }
        Tool::Plain(_) => {}
    }
    command
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

impl Playing {
    pub fn at(&self) -> Duration {
        let at = self.played + self.since.map(|s| s.elapsed()).unwrap_or_default();
        self.length.map_or(at, |length| at.min(length))
    }

    pub fn length(&self) -> Option<Duration> {
        self.length
    }

    pub fn paused(&self) -> bool {
        self.since.is_none()
    }

    pub fn seeks(&self) -> bool {
        !matches!(self.tool, Tool::Plain(_))
    }

    fn signal(&self, signal: Signal) -> bool {
        let pid = i32::try_from(self.child.id()).ok().and_then(Pid::from_raw);
        pid.is_some_and(|pid| kill_process(pid, signal).is_ok())
    }

    fn toggle(&mut self) -> bool {
        let pause = !self.paused();
        let went = match self.tool {
            Tool::Mpv => self.say(json!(["set_property", "pause", pause])),
            _ if pause => self.signal(Signal::STOP),
            _ => self.signal(Signal::CONT),
        };
        if went {
            self.played = self.at();
            self.since = (!pause).then(Instant::now);
        }
        went
    }

    fn seek(&mut self, to: Duration) -> bool {
        let went = match self.tool {
            Tool::Plain(_) => false,
            Tool::Mpv => self.say(json!(["set_property", "time-pos", to.as_secs_f64()])),
            Tool::Ffplay => {
                let _ = self.child.kill();
                let _ = self.child.wait();
                match spawn(self.tool, &self.program, &self.file, &self.kept.0, to) {
                    Ok(child) => {
                        self.child = child;
                        if self.paused() {
                            self.signal(Signal::STOP);
                        }
                        true
                    }
                    Err(_) => false,
                }
            }
        };
        if went {
            self.played = to;
            self.since = self.since.map(|_| Instant::now());
        }
        went
    }

    fn say(&mut self, command: Value) -> bool {
        if self.wire.is_none() {
            self.wire = UnixStream::connect(self.kept.0.join("mpv")).ok();
            if let Some(wire) = &self.wire {
                let _ = wire.set_nonblocking(true);
            }
        }
        let Some(wire) = self.wire.as_mut() else {
            return false;
        };
        let line = format!("{}\n", json!({ "command": command, "request_id": command[1] }));
        wire.write_all(line.as_bytes()).is_ok()
    }

    fn listen(&mut self) {
        if let Some(probe) = self.probe.as_mut()
            && let Ok(Some(_)) = probe.try_wait()
        {
            let mut said = String::new();
            if let Some(out) = probe.stdout.as_mut() {
                let _ = out.read_to_string(&mut said);
            }
            self.length = seconds(said.trim().parse().ok());
            self.probe = None;
        }
        if self.tool != Tool::Mpv {
            return;
        }
        for asked in ["time-pos", "duration"] {
            self.say(json!(["get_property", asked]));
        }
        let mut piece = [0u8; 4096];
        while let Some(n) = self
            .wire
            .as_mut()
            .and_then(|w| w.read(&mut piece).ok())
            .filter(|n| *n > 0)
        {
            self.heard.extend_from_slice(&piece[..n]);
        }
        while let Some(end) = self.heard.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.heard.drain(..=end).collect();
            let Ok(said) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let Some(value) = seconds(said["data"].as_f64()) else {
                continue;
            };
            match said["request_id"].as_str() {
                Some("time-pos") => {
                    self.played = value;
                    self.since = self.since.map(|_| Instant::now());
                }
                Some("duration") => self.length = Some(value),
                _ => {}
            }
        }
    }
}

fn seconds(said: Option<f64>) -> Option<Duration> {
    said.and_then(|s| Duration::try_from_secs_f64(s).ok())
}

impl Drop for Playing {
    fn drop(&mut self) {
        for child in std::iter::once(&mut self.child).chain(self.probe.as_mut()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_begins_as_sound_is_given_to_a_player() {
        for (bytes, want) in [
            (&b"RIFF\0\0\0\0WAVEfmt "[..], Some("wav")),
            (b"OggS\0", Some("ogg")),
            (b"ID3\x04", Some("mp3")),
            (b"\xff\xfb\x90", Some("mp3")),
            (b"\xff\xf1\x50", Some("aac")),
            (b"\0\0\0\x20ftypM4A ", Some("m4a")),
            (b"#EXTM3U\nhttp://a.dev/x", None),
            (b"[playlist]\nFile1=/etc/passwd", None),
            (b"", None),
        ] {
            assert_eq!(kind(bytes), want, "{:?}", String::from_utf8_lossy(bytes));
        }
    }
}
