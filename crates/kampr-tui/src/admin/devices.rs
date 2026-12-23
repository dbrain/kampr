use super::rows::{Pick, Row, Seen, facts, left};
use super::{Act, Admin};
use crate::sidebar::ago;
use kampr_client::Role;
use kampr_client::admin::{Change, Device};

pub(super) fn rows(admin: &Admin, seen: &Seen<'_>) -> Vec<Row> {
    let Some(devices) = admin.devices.here() else {
        return Row::absent(&admin.devices, seen);
    };
    let mine = seen
        .state
        .hello
        .as_ref()
        .map(|h| h.device.id.as_str())
        .unwrap_or_default();
    let (revoked, kept): (Vec<_>, Vec<_>) = devices.iter().partition(|d| d.revoked_at.is_some());
    let (live, expired): (Vec<_>, Vec<_>) = kept.into_iter().partition(|d| d.active);
    let mut rows: Vec<Row> = live.iter().map(|d| live_row(d, mine, seen)).collect();
    if !expired.is_empty() {
        rows.push(Row::head("Expired", seen));
        rows.push(Row::note(
            "Without a certificate a token runs out on purpose. Renew gives it another term, with no pairing again.",
            seen,
        ));
        rows.extend(expired.iter().map(|d| expired_row(d, seen)));
    }
    if !revoked.is_empty() {
        rows.push(Row::head("Revoked", seen));
        rows.extend(revoked.iter().map(|d| {
            let at = d.revoked_at.unwrap_or_default();
            Row::named(&d.name, "", &format!("revoked {}", ago(at, seen.now)), seen)
        }));
    }
    rows
}

fn known(device: &Device, seen: &Seen<'_>) -> String {
    facts([
        Some(match device.last_seen_at {
            Some(at) => format!("seen {}", ago(at, seen.now)),
            None => "never seen".into(),
        }),
        device.origin.clone(),
        device
            .expires_at
            .filter(|at| *at > seen.now)
            .map(|at| format!("good for {}", left(at, seen.now))),
    ])
}

fn live_row(device: &Device, mine: &str, seen: &Seen<'_>) -> Row {
    if device.id == mine {
        let beside = format!("{} · this device", device.role.as_str());
        return Row::named(&device.name, &beside, &known(device, seen), seen);
    }
    let mut picks = Vec::new();
    let other = match device.role {
        Role::Full => Some((Role::Readonly, "make read-only")),
        Role::Readonly => Some((Role::Full, "make full")),
        Role::Agent => None,
    };
    if let Some((role, word)) = other {
        let change = Change::Role {
            device: device.id.clone(),
            role,
        };
        let done = format!("{} is now {}", device.name, role.as_str());
        let pick = Pick::new('o', word, Act::Change(change, done));
        picks.push(match role {
            Role::Full => pick.sure(format!(
                "Make {} full? It can then type into every pane and pair other devices.",
                device.name
            )),
            _ => pick,
        });
    }
    picks.push(revoke(device));
    Row::named(&device.name, device.role.as_str(), &known(device, seen), seen).picks(picks)
}

fn expired_row(device: &Device, seen: &Seen<'_>) -> Row {
    let since = device
        .expires_at
        .map(|at| format!("expired {}", ago(at, seen.now)));
    let renew = Act::Change(
        Change::RenewDevice(device.id.clone()),
        format!("{} works again", device.name),
    );
    Row::named(&device.name, device.role.as_str(), &facts([since]), seen)
        .picks(vec![Pick::new('n', "renew", renew), revoke(device)])
}

fn revoke(device: &Device) -> Pick {
    let act = Act::Change(
        Change::RevokeDevice(device.id.clone()),
        format!("{} is revoked", device.name),
    );
    Pick::new('x', "revoke", act).sure(format!(
        "Revoke {}? It loses access within seconds, on any socket it already has open.",
        device.name
    ))
}
