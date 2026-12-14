use crate::api::{Inspect, unix};
use crate::directory::Directory;
use crate::journal::Entry;
use crate::logs::{self, LogLine};
use crate::stats::{self, Stats};
use anyhow::Result;
use kampr_core::docker_detail::{EVENTS, LOGS};
use kampr_core::wire::ContainerEntry;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

/// What an answer leaves out while it has not changed since the cursor, in groups that change
/// together: the health log moves every probe, the rest only when the container is recreated.
const KEPT: [&[&str]; 2] = {
    let (fixed, health) = KEPT_KEYS.split_at(8);
    [fixed, health]
};

pub const KEPT_KEYS: [&str; 9] = [
    "command",
    "created",
    "restart_policy",
    "limits",
    "env",
    "labels",
    "mounts",
    "networks",
    "health_log",
];

/// Where an answer left off, so the next carries only what moved (docs/19). Opaque to clients.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Cursor {
    /// The newest log line's stamp, and how many lines carried exactly that stamp: Docker's `since`
    /// is inclusive and a burst stamps several lines alike.
    logs: i128,
    same: usize,
    events: i64,
    kept: [u64; KEPT.len()],
}

impl Cursor {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut next = || parts.next();
        let cursor = Self {
            logs: next()?.parse().ok()?,
            same: next()?.parse().ok()?,
            events: next()?.parse().ok()?,
            kept: [
                u64::from_str_radix(next()?, 16).ok()?,
                u64::from_str_radix(next()?, 16).ok()?,
            ],
        };
        next().is_none().then_some(cursor)
    }

    fn text(&self) -> String {
        format!(
            "{}.{}.{}.{:x}.{:x}",
            self.logs, self.same, self.events, self.kept[0], self.kept[1]
        )
    }
}

/// Read fresh rather than from the directory: the health log changes every probe and the
/// directory does not follow it. With `since`, a cursor an earlier answer gave, the answer is a
/// delta that [`kampr_core::docker_detail::merge`] lays over that earlier one.
pub async fn detail(directory: &Directory, id: &str, since: Option<&str>) -> Result<Value> {
    let since = since.and_then(Cursor::parse);
    let client = directory.client();
    let inspect = client.inspect(id).await?;
    let (logs, stats) = tokio::join!(
        client.logs(&inspect.id, LOGS, since.map(|c| c.logs).filter(|&n| n > 0)),
        async {
            match inspect.state.running {
                true => client.stats(&inspect.id).await.ok().filter(stats::sampled),
                false => None,
            }
        }
    );
    let entry = directory
        .containers()
        .into_iter()
        .find(|c| c.id == inspect.id)
        .unwrap_or_else(|| crate::entry::entry(&inspect, None));
    // A `none` logging driver cannot be read back; the rest of the sheet still can.
    let logs = logs
        .map(|raw| logs::parse(&raw, inspect.config.tty))
        .unwrap_or_default();
    Ok(answer(
        &inspect,
        &entry,
        &logs,
        stats.as_ref().map(stats::parse).as_ref(),
        &directory.events_of(&inspect.id, EVENTS),
        since,
    ))
}

/// `logs` as Docker gave them since the cursor's stamp, inclusive; `events` the journal's last.
pub fn answer(
    inspect: &Inspect,
    entry: &ContainerEntry,
    logs: &[LogLine],
    stats: Option<&Stats>,
    events: &[Entry],
    since: Option<Cursor>,
) -> Value {
    let from = since.unwrap_or_default();
    let mut repeats = 0;
    let fresh: Vec<LogLine> = logs
        .iter()
        .filter(|l| match l.nanos.cmp(&from.logs) {
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => {
                repeats += 1;
                repeats > from.same || since.is_none()
            }
            std::cmp::Ordering::Greater => true,
        })
        .cloned()
        .collect();
    // The newest stamp, not the last line: Docker writes stdout and stderr to its file in the order
    // their copiers get there, which is not always the order they were stamped in. A line stamped
    // before this one and written after the read is missed; that window is the copier's own.
    let newest = logs.iter().map(|l| l.nanos).fold(from.logs, i128::max);
    let same = match logs.iter().filter(|l| l.nanos == newest).count() {
        0 => from.same,
        n => n,
    };
    let events: Vec<Entry> = events.iter().filter(|e| e.nano > from.events).cloned().collect();
    let mut detail = build(inspect, entry, &fresh, stats, &events);
    let mut cursor = Cursor {
        logs: newest,
        same,
        events: events.last().map_or(from.events, |e| e.nano),
        kept: [0; KEPT.len()],
    };
    let mut kept = Vec::new();
    for (n, group) in KEPT.iter().enumerate() {
        let mut hasher = DefaultHasher::new();
        group
            .iter()
            .for_each(|key| detail[*key].to_string().hash(&mut hasher));
        cursor.kept[n] = hasher.finish();
        if since.is_some_and(|c| c.kept[n] == cursor.kept[n]) {
            let map = detail.as_object_mut().expect("an object");
            group.iter().for_each(|key| {
                map.remove(*key);
            });
            kept.extend_from_slice(group);
        }
    }
    detail["cursor"] = json!(cursor.text());
    if let Some(since) = since {
        detail["delta"] = json!(true);
        detail["since"] = json!(since.text());
        detail["kept"] = json!(kept);
        // A delta's absent field is a field that is gone, so a stopped container says so.
        if detail.get("stats").is_none() {
            detail["stats"] = Value::Null;
        }
    }
    detail
}

pub fn build(
    inspect: &Inspect,
    entry: &ContainerEntry,
    logs: &[LogLine],
    stats: Option<&Stats>,
    events: &[Entry],
) -> Value {
    let mut detail = serde_json::to_value(entry).unwrap_or_else(|_| json!({}));
    let policy = &inspect.host_config.restart_policy;
    let fields = [
        ("command", json!(command(inspect))),
        ("created", json!(unix(&inspect.created))),
        (
            "restart_policy",
            json!(match policy.maximum_retry_count {
                0 => policy.name.clone(),
                n => format!("{}:{n}", policy.name),
            }),
        ),
        (
            "limits",
            json!({ "memory": inspect.host_config.memory, "nano_cpus": inspect.host_config.nano_cpus }),
        ),
        ("env", json!(inspect.config.env)),
        ("labels", json!(inspect.config.labels)),
        (
            "mounts",
            inspect
                .mounts
                .iter()
                .map(|m| {
                    json!({ "src": m.source, "dst": m.destination, "mode": if m.rw { "rw" } else { "ro" } })
                })
                .collect(),
        ),
        (
            "networks",
            json!(inspect.network_settings.networks.keys().collect::<Vec<_>>()),
        ),
        (
            "health_log",
            inspect
                .state
                .health
                .iter()
                .flat_map(|h| &h.log)
                .map(|p| {
                    json!({ "start": unix(&p.start), "end": unix(&p.end),
                            "exit_code": p.exit_code, "output": p.output })
                })
                .collect(),
        ),
        ("logs", json!(logs)),
        (
            "events",
            events
                .iter()
                .map(|e| {
                    let mut event = json!({ "at": e.at, "action": e.action });
                    for (key, value) in [
                        ("exit_code", json!(e.exit_code)),
                        ("signal", json!(e.signal)),
                        ("health", json!(e.health)),
                    ] {
                        if !value.is_null() {
                            event[key] = value;
                        }
                    }
                    event
                })
                .collect(),
        ),
    ];
    for (key, value) in fields {
        detail[key] = value;
    }
    if let Some(stats) = stats {
        detail["stats"] = json!(stats);
    }
    detail
}

fn command(inspect: &Inspect) -> String {
    std::iter::once(&inspect.path)
        .chain(&inspect.args)
        .filter(|a| !a.is_empty())
        .map(|a| {
            match a
                .chars()
                .any(|c| c.is_whitespace() || "'\"$;&|<>()`\\".contains(c))
            {
                true => format!("'{}'", a.replace('\'', r"'\''")),
                false => a.clone(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::tests::journalled;

    fn running() -> Inspect {
        serde_json::from_str(include_str!("../tests/fixtures/inspect-running.json")).unwrap()
    }

    #[test]
    fn a_detail_is_the_entry_and_everything_the_sheet_shows() {
        let inspect = running();
        let entry = crate::entry::entry(&inspect, None);
        let logs = logs::parse(include_bytes!("../tests/fixtures/logs-mux.bin"), false);
        let stats =
            stats::parse(&serde_json::from_str(include_str!("../tests/fixtures/stats.json")).unwrap());
        let events = journalled(include_str!("../tests/fixtures/events.jsonl"));
        let mine: Vec<Entry> = events.into_iter().filter(|e| e.id == inspect.id).collect();
        let d = build(&inspect, &entry, &logs, Some(&stats), &mine);

        assert_eq!(d["name"], "kt-fx-run");
        assert_eq!(d["health"], "healthy");
        assert!(
            d["command"].as_str().unwrap().starts_with("sh -c 'i=0;"),
            "{}",
            d["command"]
        );
        assert_eq!(d["created"], 1794219833);
        assert_eq!(d["restart_policy"], "no");
        assert_eq!(d["limits"]["memory"], 64 << 20);
        assert!(d["env"].as_array().unwrap().contains(&json!("FOO=bar")));
        assert_eq!(d["labels"]["com.docker.compose.service"], "web");
        assert_eq!(d["networks"], json!(["bridge"]));
        assert_eq!(d["health_log"].as_array().unwrap().len(), 4);
        assert_eq!(d["health_log"][0]["output"], "ok\n");
        assert_eq!(d["logs"].as_array().unwrap().len(), 6);
        assert_eq!(d["logs"][0]["stream"], "stdout");
        assert_eq!(d["stats"]["mem_limit"], 67108864);
        let actions: Vec<_> = d["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].clone())
            .collect();
        assert_eq!(actions, vec![json!("start"), json!("health_status")]);
        assert_eq!(d["events"][1]["health"], "healthy");
        assert!(d["events"][0].get("exit_code").is_none());

        let stopped = build(&inspect, &entry, &[], None, &[]);
        assert!(stopped.get("stats").is_none());
    }

    fn line(nanos: i128, stream: &'static str, text: &str) -> LogLine {
        LogLine {
            at: (nanos / 1_000_000_000) as i64,
            nanos,
            stream,
            line: text.into(),
        }
    }

    fn lines(answer: &Value) -> Vec<&str> {
        answer["logs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["line"].as_str().unwrap())
            .collect()
    }

    /// The streams reach Docker's file in the order their copiers get there, so the last line in
    /// it can be stamped before the one above it.
    #[test]
    fn a_line_stamped_after_the_last_one_in_the_file_is_not_sent_twice() {
        let inspect = running();
        let entry = crate::entry::entry(&inspect, None);
        let first = [
            line(10, "stdout", "a"),
            line(30, "stderr", "c"),
            line(20, "stdout", "b"),
        ];
        let whole = answer(&inspect, &entry, &first, None, &[], None);
        let cursor = Cursor::parse(whole["cursor"].as_str().unwrap()).unwrap();
        let later = [line(30, "stderr", "c"), line(40, "stdout", "d")];
        let delta = answer(&inspect, &entry, &later, None, &[], Some(cursor));
        assert_eq!(lines(&delta), vec!["d"], "{delta}");
    }

    #[test]
    fn a_mount_says_where_it_comes_from_and_whether_it_is_writable() {
        let inspect: Inspect =
            serde_json::from_str(include_str!("../tests/fixtures/inspect-mounted.json")).unwrap();
        let d = build(&inspect, &crate::entry::entry(&inspect, None), &[], None, &[]);
        assert_eq!(
            d["mounts"],
            json!([{ "src": "/tmp", "dst": "/host-tmp", "mode": "ro" }])
        );
    }
}
