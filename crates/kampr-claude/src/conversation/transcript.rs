use kampr_core::conversation::{BlockAt, Update};
use kampr_journal::carried::piece;
use kampr_journal::claude::ClaudeParser;
use kampr_journal::{FileJournal, Journal, Page, Role};

use super::machine::Machine;

/// How many turns one page of the transcript holds, opening on and paging back through it.
const PAGE: usize = 200;

/// Reads what the session has recorded since the last read: the history the pane opens on, the
/// pages it pages back through and the turns a run adds. The file is looked for by the
/// id the session reported last: a new conversation has none until its first turn, and a `/clear`
/// moves it. `true` when the agent has said something new.
fn read(machine: &mut Machine, tell: bool) -> bool {
    let id = &machine.st.session_id;
    let held = machine.journal.as_ref().map(FileJournal::path);
    let moved = held
        .and_then(|path| path.file_stem())
        .is_none_or(|stem| stem != id.as_str());
    if moved {
        let Some(path) = machine.settings.store.find(id) else {
            return false;
        };
        machine.journal = Some(FileJournal::new(path, Box::new(ClaudeParser::default()), None));
    }
    let journal = machine.journal.as_mut().expect("just opened");
    let turns = journal.poll().unwrap_or_default();
    let spoke = turns.iter().any(|t| t.role == Role::Assistant);
    if tell && !turns.is_empty() {
        let update = match moved {
            true => Update::Page(journal.page_before(None, PAGE)),
            false => Update::Turns(turns),
        };
        machine.tell(update);
    }
    spoke
}

/// What has been recorded goes to the pane, and leaves the live edge.
pub(super) fn records(machine: &mut Machine) {
    if !machine.replaying && read(machine, true) {
        machine.st.edge.recorded();
        machine.say_edge();
    }
}

pub(super) fn history(machine: &mut Machine) -> Option<Page> {
    read(machine, false);
    Some(machine.journal.as_ref()?.page_before(None, PAGE))
}

pub(super) fn older(machine: &mut Machine, before: Option<&str>) {
    records(machine);
    if let Some(page) = machine.journal.as_ref().map(|j| j.page_before(before, PAGE)) {
        machine.tell(Update::Older(page));
    }
}

pub(super) fn find(machine: &mut Machine, query: String, cap: usize) {
    records(machine);
    if let Some(found) = machine.journal.as_ref().map(|j| j.search(&query, cap)) {
        machine.tell(Update::Found { query, found });
    }
}

pub(super) fn whole(machine: &mut Machine, slot: BlockAt) {
    let journal = machine.journal.as_ref().filter(|_| slot.sub.is_none());
    let turn = journal.and_then(|journal| journal.turn(&slot.turn));
    let part = turn.and_then(|turn| piece(&turn, slot.block, slot.at));
    machine.tell(Update::Whole(slot, part));
}
