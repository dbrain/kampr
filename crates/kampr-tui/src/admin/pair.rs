use super::rows::{Pick, Row, Seen};
use super::{Act, Admin, Asked, qr};
use kampr_client::Role;

/// What the app and a phone's camera read: the address, or its unlock link, and the code.
pub(super) fn join_link(address: &str, code: &str) -> String {
    format!("{address}#pair={code}")
}

pub(super) fn command(address: &str, code: &str) -> String {
    format!("kampr connect {address} --code {code}")
}

fn expiry(left: u64) -> String {
    match left {
        0 => "run out".into(),
        left => format!("good for {}:{:02}", left / 60, left % 60),
    }
}

pub(super) fn rows(admin: &Admin, seen: &Seen<'_>) -> Vec<Row> {
    if !seen.full() {
        return vec![Row::note(
            "This device is read-only. Another device is paired from a full one.",
            seen,
        )];
    }
    let mut rows = vec![
        Row::named(
            "A full device",
            "",
            "Sees every pane, types into them and pairs others.",
            seen,
        )
        .picks(vec![Pick::new('f', "get a code", Act::Mint(Role::Full))]),
        Row::named(
            "A read-only device",
            "",
            "Sees every pane and changes nothing.",
            seen,
        )
        .picks(vec![Pick::new('o', "get a code", Act::Mint(Role::Readonly))]),
    ];
    if seen.session.origin.starts_with("http://") {
        rows.push(Row::warn(
            "This address is plain HTTP, so the code and everything after it cross the network readable.",
            seen,
        ));
    }
    match &admin.code {
        None => {}
        Some(Asked::Here(code)) => {
            let (minted, role) = &code.minted;
            let address = seen.session.address().link();
            let picks = vec![
                Pick::new('y', "copy code", Act::Copy(minted.code.clone())),
                Pick::new('c', "copy command", Act::Copy(command(&address, &minted.code))),
                Pick::new('v', "whole QR", Act::Qr),
            ];
            rows.push(Row::text(vec![Default::default()]));
            let beside = format!("{} · {}", role.as_str(), expiry(code.left()));
            rows.push(Row::named(&minted.code, &beside, "", seen).picks(picks));
            rows.push(Row::note(
                "It works once, as it stands. In a terminal on the other machine:",
                seen,
            ));
            rows.push(Row::text(super::rows::wrapped(
                &command(&address, &minted.code),
                seen.theme.text,
                seen,
            )));
            rows.push(Row::note(
                "In the app or a browser, type the code where it asks for one, or scan this:",
                seen,
            ));
            let drawn = qr::lines(&join_link(&address, &minted.code));
            rows.push(
                match drawn.first().is_some_and(|line| line.width() <= seen.width) {
                    true => Row::text(drawn),
                    false => Row::note("(this window is too narrow for the QR)", seen),
                },
            );
        }
        Some(asked) => rows.extend(Row::absent(asked, seen)),
    }
    rows
}

pub(super) fn drawn(admin: &Admin, seen: &Seen<'_>) -> Vec<ratatui::text::Line<'static>> {
    match &admin.code {
        Some(Asked::Here(code)) => qr::lines(&join_link(&seen.session.address().link(), &code.minted.0.code)),
        _ => Vec::new(),
    }
}
