use super::rows::{Pick, Row, Seen, facts};
use super::{Act, Admin, Asked};
use crate::sidebar::ago;
use kampr_client::admin::{Change, Mesh, MeshNode};
use kampr_core::wire::NodeEntry;

pub(super) fn rows(admin: &Admin, seen: &Seen<'_>) -> Vec<Row> {
    let mesh = admin.mesh.here();
    let peers = mesh.map_or(&[][..], |m| m.peers.as_slice());
    let herd = &seen.state.herd;
    let mut rows: Vec<Row> = herd
        .nodes
        .iter()
        .map(|node| machine(node, peers.iter().find(|p| p.node_id == node.id), seen))
        .collect();
    if !seen.full() {
        rows.push(Row::note(
            "This device is read-only. Machines are added and revoked from a full one.",
            seen,
        ));
        return rows;
    }
    let Some(mesh) = mesh else {
        rows.extend(Row::absent(&admin.mesh, seen));
        return rows;
    };
    rows.extend(
        peers
            .iter()
            .filter(|p| herd.node(&p.node_id).is_none())
            .map(|peer| unseen(peer, seen)),
    );
    if !mesh.hubs.is_empty() {
        rows.push(Row::head("Hubs this node dials", seen));
        rows.extend(mesh.hubs.iter().map(|hub| {
            let place = facts([hub.url.clone(), Some(standing(hub, seen))]);
            Row::named(&hub.name, "", &place, seen)
        }));
    }
    rows.push(Row::head("Add a machine", seen));
    rows.extend(adding(admin, mesh, seen));
    rows
}

fn standing(peer: &MeshNode, seen: &Seen<'_>) -> String {
    match (peer.revoked_at, peer.online, peer.last_seen_at) {
        (Some(at), ..) => format!("revoked {}", ago(at, seen.now)),
        (None, true, _) => "connected".into(),
        (None, false, Some(at)) => format!("seen {}", ago(at, seen.now)),
        (None, false, None) => "never connected".into(),
    }
}

fn machine(node: &NodeEntry, peer: Option<&MeshNode>, seen: &Seen<'_>) -> Row {
    let tags: Vec<String> = node.tags.iter().map(|tag| format!("#{tag}")).collect();
    let known = facts([
        node.build.as_ref().map(|build| format!("kampr {build}")),
        node.update
            .as_ref()
            .map(|to| format!("{to} is out, `kampr update` there")),
        node.herdr_version.as_ref().map(|v| format!("herdr {v}")),
        peer.map(|p| p.fingerprint.clone()),
        Some(tags.join(" ")),
    ]);
    let mut picks = Vec::new();
    let caps = seen.state.caps();
    if caps.herd_tags && caps.manage && seen.state.role.writes() {
        picks.push(Pick::new('t', "tags", Act::Tag(node.id.clone())));
    }
    picks.extend(peer.filter(|p| p.revoked_at.is_none()).map(revoke));
    Row::named(&node.name, &crate::host::reach(node), &known, seen).picks(picks)
}

fn unseen(peer: &MeshNode, seen: &Seen<'_>) -> Row {
    let known = facts([Some(standing(peer, seen)), Some(peer.fingerprint.clone())]);
    let row = Row::named(&peer.name, "not in the herd", &known, seen);
    match peer.revoked_at {
        Some(_) => {
            let command = format!("kampr mesh forget {}", peer.node_id);
            row.picks(vec![Pick::new(
                'c',
                "copy the command that forgets it",
                Act::Copy(command),
            )])
        }
        None => row.picks(vec![revoke(peer)]),
    }
}

fn revoke(peer: &MeshNode) -> Pick {
    let act = Act::Change(
        Change::RevokeMachine(peer.node_id.clone()),
        format!("{} is cut off", peer.name),
    );
    Pick::new('x', "revoke", act).sure(format!(
        "Revoke {}? Its link drops now, and joining again takes a new code.",
        peer.name
    ))
}

fn adding(admin: &Admin, mesh: &Mesh, seen: &Seen<'_>) -> Vec<Row> {
    if !mesh.accepts {
        return vec![Row::note(
            "This node is not a hub. Set `accept = true` under `[mesh]` in its config.toml and restart it, and \
             other machines can join it from here.",
            seen,
        )];
    }
    let mut rows = vec![
        Row::named(
            "Join code",
            "",
            "Install Kampr there and run one command. It dials out, so it needs no open port.",
            seen,
        )
        .picks(vec![Pick::new('i', "get a join code", Act::InviteMachine)]),
    ];
    match &admin.invite {
        None => {}
        Some(Asked::Here(code)) => {
            let invite = &code.minted;
            let gate = seen.session.gate.as_ref();
            let command = format!(
                "kampr mesh join --hub {} --code {} --fingerprint {}{}",
                invite.url,
                invite.code,
                invite.fingerprint,
                gate.map(|secret| format!(" --gate {secret}")).unwrap_or_default(),
            );
            let left = code.left();
            let beside = match left {
                0 => "run out".into(),
                _ => format!("good for {}:{:02}", left / 60, left % 60),
            };
            rows.push(Row::named(&invite.code, &beside, &command, seen).picks(vec![
                Pick::new('c', "copy command", Act::Copy(command.clone())),
                Pick::new('y', "copy code", Act::Copy(invite.code.clone())),
            ]));
        }
        Some(asked) => rows.extend(Row::absent(asked, seen)),
    }
    rows
}
