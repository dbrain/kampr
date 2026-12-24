use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use kampr_journal::{
    AgyAdapter, ClaudeAdapter, CodexAdapter, JournalAdapter, Ledger, OmpAdapter, Said, TranscriptRoot, said,
};
use serde_json::json;

use crate::common;

fn root(at: PathBuf) -> TranscriptRoot {
    TranscriptRoot::new(at).unwrap()
}

#[test]
fn every_harness_lists_its_conversations_and_not_the_ones_they_launched() {
    let omp = common::scratch_dir("omp-listed");
    let bucket = omp.join("sessions/-u-demo");
    std::fs::create_dir_all(bucket.join("launched")).unwrap();
    std::fs::write(bucket.join("1_a.jsonl"), "").unwrap();
    std::fs::write(bucket.join("launched/2_b.jsonl"), "").unwrap();
    let adapters: [(Box<dyn JournalAdapter>, usize); 4] = [
        (Box::new(ClaudeAdapter::new(root(common::claude_root()))), 2),
        (Box::new(CodexAdapter::new(root(common::codex_root()))), 2),
        (Box::new(AgyAdapter::new(root(common::agy_root()))), 1),
        (Box::new(OmpAdapter::new(root(omp.to_path_buf()))), 1),
    ];
    for (adapter, wanted) in adapters {
        let found = adapter.transcripts();
        assert_eq!(found.len(), wanted, "{}: {found:?}", adapter.agent());
        assert!(
            found
                .iter()
                .all(|p| adapter.root().contain(&p.to_string_lossy()).is_ok())
        );
    }
}

#[test]
fn a_turn_says_its_words_and_heads_its_tools_and_not_what_they_printed() {
    let mut scratch = common::scratch_claude(
        "said",
        &[
            json!({"type":"user","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","cwd":"/u/demo",
                "message":{"role":"user","content":"why is the relay slow"}}),
            json!({"type":"assistant","uuid":"a1","timestamp":"2026-01-01T00:00:01Z",
                "message":{"id":"m1","role":"assistant","content":[
                    {"type":"text","text":"Looking at the relay."},
                    {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cat relay.rs"}}]}}),
            json!({"type":"user","uuid":"u2","timestamp":"2026-01-01T00:00:02Z",
                "message":{"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"t1","content":"printed-by-the-tool"}]}}),
        ],
    );
    let said: Vec<Said> = scratch.turns().iter().filter_map(said).collect();
    let words = said
        .iter()
        .map(|s| format!("{}|{}", s.text, s.cards))
        .collect::<Vec<_>>();
    assert_eq!(words[0], "why is the relay slow|");
    assert!(
        words[1..].iter().any(|w| w.starts_with("Looking at the relay.")),
        "{words:?}"
    );
    assert!(words.iter().any(|w| w.contains("cat relay.rs")), "{words:?}");
    assert!(
        !words.iter().any(|w| w.contains("printed-by-the-tool")),
        "{words:?}"
    );
}

#[test]
fn a_summary_the_harness_wrote_is_nobodys_words() {
    let mut scratch = common::scratch_claude(
        "summary",
        &[
            json!({"type":"user","uuid":"u1","timestamp":"2026-01-01T00:00:00Z","isCompactSummary":true,
            "message":{"role":"user","content":"They asked about the relay."}}),
        ],
    );
    let said: Vec<Said> = scratch.turns().iter().filter_map(said).collect();
    assert_eq!(
        (said[0].text.as_str(), said[0].cards.as_str()),
        ("", "They asked about the relay.")
    );
}

/// What reading every conversation on a machine costs, and what is left of it to search.
/// `KAMPR_PROBE_HOME=~ cargo test --release -p kampr-journal --test it probe_said -- --ignored --nocapture`
#[test]
#[ignore = "reads the transcripts of the home the environment names"]
fn probe_said_cost() {
    let home = PathBuf::from(std::env::var("KAMPR_PROBE_HOME").expect("KAMPR_PROBE_HOME"));
    let threads: usize = std::env::var("KAMPR_PROBE_THREADS").map_or(4, |n| n.parse().unwrap());
    let registry = kampr_journal::registry_from_home(&home, Ledger::ephemeral());
    let files: Vec<_> = registry
        .adapters()
        .flat_map(|a| a.transcripts().into_iter().map(move |p| (a, p)))
        .collect();
    let bytes: u64 = files
        .iter()
        .map(|(_, p)| std::fs::metadata(p).unwrap().len())
        .sum();
    let (next, slowest) = (AtomicUsize::new(0), Mutex::new((0u128, 0u64)));
    let (text, cards, turns) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((adapter, path)) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let one = Instant::now();
                    let mut journal = adapter.open_path(path.clone());
                    for said in journal.poll().unwrap_or_default().iter().filter_map(said) {
                        text.fetch_add(said.text.len(), Ordering::Relaxed);
                        cards.fetch_add(said.cards.len(), Ordering::Relaxed);
                        turns.fetch_add(1, Ordering::Relaxed);
                    }
                    let took = (one.elapsed().as_millis(), std::fs::metadata(path).unwrap().len());
                    let mut slowest = slowest.lock().unwrap();
                    *slowest = (*slowest).max(took);
                }
            });
        }
    });
    println!(
        "{} transcripts, {} MiB, {threads} threads: {:?}; {turns:?} turns, {text:?} bytes of words, {cards:?} of cards; slowest {:?} (ms, bytes)",
        files.len(),
        bytes >> 20,
        started.elapsed(),
        slowest.lock().unwrap(),
    );
}
