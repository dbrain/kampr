use super::Act;
use super::rows::{Pick, Row, Seen, facts, left};
use kampr_client::admin::Change;

pub(super) fn rows(seen: &Seen<'_>) -> Vec<Row> {
    let Some(hello) = &seen.state.hello else {
        return vec![Row::note("not connected yet", seen)];
    };
    let entry = seen.state.herd.node(&hello.node_id);
    let gate = seen.session.gate.as_ref().map(|_| "behind a gate".to_string());
    let mut rows = vec![
        Row::fact("node", &hello.node_name, seen),
        Row::fact("address", &facts([Some(seen.session.origin.clone()), gate]), seen),
        Row::fact("kampr", &hello.build, seen),
        Row::fact(
            "herdr",
            entry
                .and_then(|n| n.herdr_version.as_deref())
                .unwrap_or("not running here"),
            seen,
        ),
    ];
    if let Some(trouble) = entry.and_then(|n| n.trouble()) {
        rows.push(Row::warn(trouble, seen));
    }
    if let Some(update) = entry.and_then(|n| n.update.as_deref()) {
        rows.push(update_row(&hello.node_name, update, seen));
    }
    if !hello.security.encrypted {
        rows.push(Row::warn(
            "Plain HTTP: anybody on the way between here and the node can read what you type and see.",
            seen,
        ));
    }
    if !hello.security.passkeys {
        rows.push(Row::note(
            "A hostname with a certificate, through any reverse proxy, turns on passkeys, notifications and \
             installing to a home screen for phones and browsers.",
            seen,
        ));
    }

    rows.push(Row::head("This device", seen));
    let device = &hello.device;
    rows.push(
        Row::named(
            &device.name,
            seen.state.role.as_str(),
            &facts([device
                .expires_at
                .map(|at| format!("its token is good for {}", left(at, seen.now)))]),
            seen,
        )
        .picks(vec![
            Pick::new('x', "sign out", Act::Change(Change::SignOut, "signed out".into())).sure(
                "Sign this device out? The node revokes its token, and coming back takes a pairing code."
                    .into(),
            ),
        ]),
    );

    rows.push(Row::head("Kept elsewhere", seen));
    rows.push(Row::note(
        "Keys, toasts and filters are in tui.toml. The check for destructive commands is the app's: it guards \
         against a slip of the thumb on glass, and here what you type goes straight to the pane. Passkeys and \
         push are turned on in a phone or a browser.",
        seen,
    ));
    rows
}

/// No route updates a node: the binary on that machine replaces itself.
pub(super) fn update_row(name: &str, update: &str, seen: &Seen<'_>) -> Row {
    Row::fact(
        "update",
        &format!("{update} is out · run `kampr update` on {name}"),
        seen,
    )
    .picks(vec![Pick::new(
        'c',
        "copy the command",
        Act::Copy("kampr update".into()),
    )])
}
