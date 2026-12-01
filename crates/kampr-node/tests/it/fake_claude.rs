// A `claude` for the boot-hold tests: it draws a boot screen with no composer until the ready
// file exists, then draws the composer the node's listening reader recognises. Every byte it is
// sent is appended to the log file from the moment it arrives — in a reader of its own, because
// the tests also cover the pane that never draws its composer, and the ground truth a test
// asserts arrival and order against must not sit behind the composer.
//
// The binary is compiled to the name `claude`, because the booting classification turns on the
// foreground process's name, and that is what herdr labels the pane with.

//
// `FAKE_CLAUDE_BOX` makes the composer one that holds what it is sent, in the way the mode names.

use std::fs;
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::Duration;

fn main() {
    let ready = std::env::var("FAKE_CLAUDE_READY").expect("FAKE_CLAUDE_READY");
    let log = std::env::var("FAKE_CLAUDE_LOG").expect("FAKE_CLAUDE_LOG");

    let boxed = std::env::var("FAKE_CLAUDE_BOX").ok();
    if boxed.is_some() {
        raw();
    }

    let (typed, keys) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .expect("the input log");
        let mut stdin = std::io::stdin().lock();
        let mut byte = [0u8; 1];
        while let Ok(1) = stdin.read(&mut byte) {
            out.write_all(&byte).expect("the input log");
            let _ = typed.send(byte[0]);
        }
    });

    // A screen the operator's real harness draws — the trust prompt, verbatim — for the tests that
    // need the thing itself rather than a stand-in for it.
    if let Ok(screen) = std::env::var("FAKE_CLAUDE_SCREEN") {
        let text = fs::read_to_string(&screen).expect("the screen to draw");
        print!("\x1b[2J\x1b[H{text}");
        io_flush();
        // Raw, as the real harness is at a dialog: an answer is a lone digit or an arrow with no
        // newline behind it, and a line discipline would hold either back from the log. After the
        // draw, because raw also stops `\n` returning the carriage.
        raw();
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    // The boot screen: nothing a listening reader would accept, the caret parked below the text.
    print!("\x1b[2J\x1b[Hbooting\u{2026}\n");
    io_flush();
    while !fs::metadata(&ready).is_ok() {
        std::thread::sleep(Duration::from_millis(50));
    }
    // The order test's trigger: quit without drawing the composer, leaving the shell behind.
    if std::env::var("FAKE_CLAUDE_QUIT_ON_READY").is_ok() {
        std::process::exit(0);
    }

    if let Some(mode) = boxed {
        hold(&mode, keys);
    }

    // The composer: the marked row, the caret on it, nothing else on the screen.
    print!("\x1b[2J\x1b[H\u{276f} ");
    io_flush();

    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn raw() {
    std::process::Command::new("stty")
        .args(["raw", "-echo"])
        .status()
        .expect("stty");
}

fn hold(mode: &str, keys: mpsc::Receiver<u8>) -> ! {
    let mut text = String::new();
    let mut returns = 0;
    if mode != "blind" {
        draw_box(&text);
    }
    for byte in keys {
        returns += usize::from(byte == b'\r');
        match (mode, byte) {
            ("blind", _) => continue,
            ("dialog", _) => {
                print!("\x1b[2J\x1b[1;1HDo you want to proceed?\x1b[2;1H\u{276f} 1. Yes\x1b[3;1H  2. No");
                io_flush();
                continue;
            }
            ("deaf", b'\r') => {
                submitted(&text);
                continue;
            }
            ("stuck", b'\r') => text.push('\n'),
            ("newline", b'\r') if returns == 1 => text.push('\n'),
            (_, b'\r' | 3) => text.clear(),
            (_, byte) => text.push(byte as char),
        }
        draw_box(&text);
    }
    std::process::exit(0)
}

fn draw_box(text: &str) {
    let rule = "\u{2500}".repeat(40);
    let mut out = format!("\x1b[2J\x1b[1;1H{rule}\x1b[2;1H\u{276f}\u{a0}");
    let lines: Vec<&str> = text.split('\n').collect();
    for (at, line) in lines.iter().enumerate() {
        out += &format!("\x1b[{};3H{line}", at + 2);
    }
    let (last, caret) = (lines.len() + 1, lines[lines.len() - 1].chars().count() + 3);
    out += &format!("\x1b[{};1H{rule}\x1b[{last};{caret}H", last + 1);
    print!("{out}");
    io_flush();
}

/// `kampr hook`, run from inside the pane as Claude runs it.
fn submitted(prompt: &str) {
    let Ok(hook) = std::env::var("FAKE_CLAUDE_HOOK") else {
        return;
    };
    let parts: Vec<&str> = hook.split('|').collect();
    let mut child = std::process::Command::new(parts[0])
        .args(["hook", "--socket", parts[1]])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("the hook");
    let event = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"{}","prompt":"{prompt}"}}"#,
        parts[2]
    );
    child
        .stdin
        .take()
        .expect("its stdin")
        .write_all(event.as_bytes())
        .expect("the event");
    child.wait().expect("the hook");
}

fn io_flush() {
    let _ = std::io::stdout().flush();
}
