//! `<port>-<machine>` (docs/31 §2): which machine a forward host names, and the name it is given.

use kampr_core::wire::NodeEntry;

/// The machine a node or pane id belongs to. A named herdr session is `<machine>.<name>` beside an
/// entry for `<machine>` itself, and shares its port space. A child's id can hold a dot of its own
/// (`<host>-c-ssh-box.local`), so a dot means a session only when the herd has the part before it.
pub fn machine_in<'a>(nodes: &[NodeEntry], id: &'a str) -> &'a str {
    let node = id.split_once('/').map_or(id, |(node, _)| node);
    match node.split_once('.') {
        Some((machine, _)) if nodes.iter().any(|n| n.id == machine) => machine,
        _ => node,
    }
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    let out = out.trim_end_matches('-');
    out[..out.len().min(40)].trim_end_matches('-').to_string()
}

/// Every machine in the herd with its label. Two machines whose names reduce alike each take the
/// start of their id, so neither label silently means the other.
pub fn labels(nodes: &[NodeEntry]) -> Vec<(String, String)> {
    let mut machines: Vec<(String, String)> = Vec::new();
    for node in nodes {
        let machine = machine_in(nodes, &node.id);
        let own = node.id == machine;
        match machines.iter_mut().find(|(id, _)| id == machine) {
            Some(entry) if own => entry.1 = slug(&node.name),
            Some(_) => {}
            None => machines.push((machine.to_string(), slug(&node.name))),
        }
    }
    let clashes = |name: &str| machines.iter().filter(|(_, n)| n == name).count() > 1;
    let labelled: Vec<(String, String)> = machines
        .iter()
        .map(|(id, name)| {
            let short = id.to_lowercase().chars().take(6).collect::<String>();
            let label = match (name.is_empty(), clashes(name)) {
                (true, _) => short,
                (false, true) => format!("{name}-{short}"),
                (false, false) => name.clone(),
            };
            (label, id.clone())
        })
        .collect();
    labelled
}

/// `5173-threnody` → (5173, "threnody").
pub fn split(label: &str) -> Option<(u16, &str)> {
    let (port, machine) = label.split_once('-')?;
    let port = port.parse::<u16>().ok().filter(|p| *p != 0)?;
    (!machine.is_empty()).then_some((port, machine))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, name: &str) -> NodeEntry {
        serde_json::from_value(serde_json::json!({ "id": id, "name": name, "kind": "peer", "online": true }))
            .expect("a node entry")
    }

    type Pairs = &'static [(&'static str, &'static str)];

    #[test]
    fn machines_are_named_once_and_clashes_take_their_id() {
        let cases: &[(Pairs, Pairs)] = &[
            (&[("01ABCDEFG", "Threnody")], &[("threnody", "01ABCDEFG")]),
            (
                &[("01A", "giftofthemagi2"), ("01A.work", "work")],
                &[("giftofthemagi2", "01A")],
            ),
            (&[("01A.work", "work"), ("01A", "box")], &[("box", "01A")]),
            (
                &[("01AAAAAA", "Mac Book!"), ("01BBBBBB", "mac-book")],
                &[("mac-book-01aaaa", "01AAAAAA"), ("mac-book-01bbbb", "01BBBBBB")],
            ),
            (&[("01XYZ123", "%%%")], &[("01xyz1", "01XYZ123")]),
        ];
        for (nodes, want) in cases {
            let nodes: Vec<_> = nodes.iter().map(|(id, name)| node(id, name)).collect();
            let got = labels(&nodes);
            let want: Vec<(String, String)> =
                want.iter().map(|(l, i)| (l.to_string(), i.to_string())).collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn a_label_is_a_port_and_a_machine() {
        assert_eq!(split("5173-threnody"), Some((5173, "threnody")));
        assert_eq!(split("8080-mac-book-01aaaa"), Some((8080, "mac-book-01aaaa")));
        for bad in ["threnody", "0-x", "99999-x", "5173-", "x-5173"] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_pane_or_a_session_is_its_machine_and_a_child_is_its_own() {
        let nodes = [
            node("01A", "box"),
            node("01A.work", "work"),
            node("01A-c-ssh-pi.local", "pi"),
        ];
        let cases = [
            ("01A.work/w1:p2", "01A"),
            ("01A", "01A"),
            ("01A-c-ssh-pi.local", "01A-c-ssh-pi.local"),
            ("01A-c-ssh-pi.local/n:1", "01A-c-ssh-pi.local"),
            ("01Z.gone", "01Z.gone"),
        ];
        for (id, machine) in cases {
            assert_eq!(machine_in(&nodes, id), machine, "{id}");
        }
        assert_eq!(
            labels(&nodes),
            vec![
                ("box".to_string(), "01A".to_string()),
                ("pi".to_string(), "01A-c-ssh-pi.local".to_string())
            ]
        );
    }
}
