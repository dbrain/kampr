use serde::Serialize;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Every write a device makes, one JSON object per line.
///
/// Mode 0600 because the detail field carries what was typed — an answer to a permission prompt,
/// a command, a reply. This file is as sensitive as the terminals it describes.
/// One previous generation is kept. This is a forensic trail, not an archive: keeping more of it
/// than the operator has disk for is how the trail stops existing at all.
pub const DEFAULT_MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct AuditLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
    written: Mutex<u64>,
    max_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry<'a> {
    pub at: String,
    pub action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<serde_json::Value>,
}

impl<'a> Entry<'a> {
    pub fn new(action: &'a str) -> Self {
        Self {
            at: OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default(),
            action,
            device: None,
            device_name: None,
            role: None,
            peer: None,
            pane: None,
            detail: None,
        }
    }

    pub fn device(mut self, id: &'a str, name: &'a str, role: &'a str) -> Self {
        self.device = Some(id);
        self.device_name = Some(name);
        self.role = Some(role);
        self
    }

    pub fn peer(mut self, peer: &'a str) -> Self {
        self.peer = Some(peer);
        self
    }

    pub fn pane(mut self, pane: &'a str) -> Self {
        self.pane = Some(pane);
        self
    }

    pub fn detail(mut self, detail: serde_json::Value) -> Self {
        self.detail = Some(detail);
        self
    }
}

impl AuditLog {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        Self::with_max_bytes(path, DEFAULT_MAX_BYTES)
    }

    pub fn with_max_bytes(path: &Path, max_bytes: u64) -> std::io::Result<Self> {
        if let Some(dir) = path.parent() {
            crate::files::private_dir(dir)?;
        }
        let log = Self {
            path: path.to_path_buf(),
            file: Mutex::new(None),
            written: Mutex::new(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)),
            max_bytes,
        };
        log.with_file(|_| Ok(()))?;
        Ok(log)
    }

    /// Drops every record. For tests and for a node that has no state directory yet.
    pub fn disabled() -> Self {
        Self {
            path: PathBuf::new(),
            file: Mutex::new(None),
            written: Mutex::new(0),
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    pub fn record(&self, entry: &Entry<'_>) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let line = match serde_json::to_string(entry) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, "audit entry would not serialise");
                return;
            }
        };
        if let Err(e) = self.with_file(|f| {
            f.write_all(line.as_bytes())?;
            f.write_all(b"\n")
        }) {
            tracing::warn!(error = %e, path = %self.path.display(), "audit write failed");
            return;
        }
        let mut written = self.written.lock().unwrap();
        *written += line.len() as u64 + 1;
        if *written >= self.max_bytes {
            *written = 0;
            drop(written);
            if let Err(e) = self.rotate() {
                tracing::warn!(error = %e, "audit rotation failed");
            }
        }
    }

    /// The newest `limit` records, newest first, from this generation and the one before it;
    /// one device's alone when `device` names it. Blocking: it reads the files.
    pub fn recent(&self, device: Option<&str>, limit: usize) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        for path in [self.path.clone(), self.path.with_extension("jsonl.1")] {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let records = text
                .lines()
                .rev()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|r| device.is_none_or(|d| r["device"] == d));
            for record in records {
                if out.len() == limit {
                    return out;
                }
                out.push(record);
            }
        }
        out
    }

    fn rotate(&self) -> std::io::Result<()> {
        let mut slot = self.file.lock().unwrap();
        slot.take();
        let rolled = self.path.with_extension("jsonl.1");
        std::fs::rename(&self.path, &rolled)?;
        crate::files::chmod(&rolled, 0o600)?;
        *slot = Some(open_private(&self.path)?);
        Ok(())
    }

    fn with_file<T>(&self, f: impl FnOnce(&mut File) -> std::io::Result<T>) -> std::io::Result<T> {
        let mut slot = self.file.lock().unwrap();
        if slot.is_none() {
            *slot = Some(open_private(&self.path)?);
        }
        f(slot.as_mut().expect("just opened"))
    }
}

#[cfg(unix)]
fn open_private(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// A quiet gap this long makes the next refusal a fresh incident rather than more of the last
/// one, so an occasional refusal is never the one that goes unrecorded.
pub const REFUSAL_INCIDENT: Duration = Duration::from_secs(60);

/// Incidents held at once. A refusal is keyed by device and verb and **never by pane** — the pane
/// is the client's to choose, and a key per pane is a key per request.
const MAX_INCIDENTS: usize = 1024;

/// Which refusals reach the log.
///
/// A refusal is exactly what an audit log exists to notice, and a client retrying in a loop is
/// exactly what would bury it: forty thousand identical lines are a flood, and one line for all
/// of them is a count nobody can read off the log. So an incident is recorded on attempts 1, 2,
/// 4, 8 … with the running total on the line — a loop costs a line per doubling, and the log
/// still says how many times it happened.
#[derive(Debug)]
pub struct Refusals {
    incident: Duration,
    seen: Mutex<HashMap<String, Attempt>>,
}

#[derive(Debug, Clone, Copy)]
struct Attempt {
    count: u64,
    at: Instant,
}

impl Default for Refusals {
    fn default() -> Self {
        Self::new(REFUSAL_INCIDENT)
    }
}

impl Refusals {
    pub fn new(incident: Duration) -> Self {
        Self {
            incident,
            seen: Mutex::new(HashMap::new()),
        }
    }

    /// `Some(n)` means record this refusal and say it is the `n`th of its incident.
    pub fn attempt(&self, key: &str) -> Option<u64> {
        self.attempt_at(key, Instant::now())
    }

    pub fn attempt_at(&self, key: &str, now: Instant) -> Option<u64> {
        let mut seen = self.seen.lock().unwrap();
        if seen.len() >= MAX_INCIDENTS && !seen.contains_key(key) {
            evict_oldest(&mut seen);
        }
        let attempt = seen
            .entry(key.to_string())
            .or_insert(Attempt { count: 0, at: now });
        if now.duration_since(attempt.at) >= self.incident {
            attempt.count = 0;
        }
        attempt.at = now;
        attempt.count += 1;
        attempt.count.is_power_of_two().then_some(attempt.count)
    }

    pub fn len(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn evict_oldest(seen: &mut HashMap<String, Attempt>) {
    if let Some(key) = seen.iter().min_by_key(|(_, a)| a.at).map(|(k, _)| k.clone()) {
        seen.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_record_is_one_json_line_at_0600() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");
        let log = AuditLog::open(&path).unwrap();
        log.record(&Entry::new("input").device("d1", "phone", "full").pane("n/w1:p1"));
        log.record(&Entry::new("answer").detail(serde_json::json!({ "key": "1" })));

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(first["action"], "input");
        assert_eq!(first["device"], "d1");
        assert_eq!(first["pane"], "n/w1:p1");
        assert!(first["at"].as_str().unwrap().contains('T'));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "the audit log echoes reply text");
        }
    }

    #[test]
    fn recent_reads_newest_first_across_the_rotation_for_one_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");
        let log = AuditLog::with_max_bytes(&path, 2048).unwrap();
        for n in 0..40 {
            let device = if n % 2 == 0 { "agent" } else { "phone" };
            log.record(
                &Entry::new("input")
                    .device(device, device, "full")
                    .detail(serde_json::json!({ "n": n })),
            );
        }
        assert!(
            path.with_extension("jsonl.1").exists(),
            "the test spans a rotation"
        );
        let recent = log.recent(Some("agent"), 30);
        let ns: Vec<i64> = recent
            .iter()
            .map(|r| r["detail"]["n"].as_i64().unwrap())
            .collect();
        assert_eq!(ns[..3], [38, 36, 34]);
        assert!(ns.windows(2).all(|w| w[0] > w[1]), "{ns:?}");
        assert!(recent.iter().all(|r| r["device"] == "agent"));
        assert_eq!(log.recent(None, 5).len(), 5);
    }

    #[test]
    fn the_log_rotates_instead_of_growing_until_the_disk_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.jsonl");
        let log = AuditLog::with_max_bytes(&path, 4096).unwrap();
        for n in 0..4000 {
            log.record(&Entry::new("input").detail(serde_json::json!({ "n": n })));
        }
        let live = std::fs::metadata(&path).unwrap().len();
        assert!(live <= 4096, "the live log grew to {live}");
        let rolled = path.with_extension("jsonl.1");
        assert!(rolled.exists(), "the previous generation is kept");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&rolled).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn a_disabled_log_writes_nothing_and_does_not_panic() {
        AuditLog::disabled().record(&Entry::new("input"));
    }

    #[test]
    fn a_retry_loop_costs_a_line_per_doubling_and_the_line_carries_the_count() {
        let r = Refusals::default();
        let t = Instant::now();
        let recorded: Vec<u64> = (0..40).filter_map(|_| r.attempt_at("d1\u{1f}input", t)).collect();
        assert_eq!(recorded, vec![1, 2, 4, 8, 16, 32]);
    }

    #[test]
    fn a_quiet_minute_makes_the_next_refusal_its_own_incident() {
        let r = Refusals::default();
        let t = Instant::now();
        for _ in 0..40 {
            r.attempt_at("d1\u{1f}input", t);
        }
        assert_eq!(
            r.attempt_at("d1\u{1f}input", t + REFUSAL_INCIDENT),
            Some(1),
            "an occasional refusal must never be the one that goes unrecorded"
        );
    }

    #[test]
    fn verbs_and_devices_do_not_share_an_incident() {
        let r = Refusals::default();
        let t = Instant::now();
        assert_eq!(r.attempt_at("d1\u{1f}input", t), Some(1));
        assert_eq!(r.attempt_at("d1\u{1f}manage", t), Some(1));
        assert_eq!(r.attempt_at("d2\u{1f}input", t), Some(1));
    }

    #[test]
    fn a_client_choosing_fresh_keys_cannot_grow_the_map_without_bound() {
        let r = Refusals::new(Duration::from_secs(3600));
        let t = Instant::now();
        for n in 0..(MAX_INCIDENTS * 3) {
            r.attempt_at(&format!("device-{n}\u{1f}input"), t);
        }
        assert!(r.len() <= MAX_INCIDENTS, "the map grew to {}", r.len());
    }
}
