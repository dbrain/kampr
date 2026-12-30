use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// A keymap that persists. **Copy mode and resize mode are modal** — a second keymap that wins
/// until it is closed, taking no prefix — and so is the navigate mode a workspace picker opens
/// (#289, #290). A router that assumes "prefix, then one key, then back to the pane" is wrong
/// for all three, which is why this is a stack rather than a flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Pane,
    Prefix,
    Copy,
    Resize,
    Navigate,
    /// What a transcript search leaves behind. It is modal for the same reason copy mode is: the
    /// surface underneath is a reply box, and `n` at a conversation is a letter somebody is
    /// writing unless something has taken the keyboard and said so.
    Results,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Down,
    Up,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Keybinds,
    Settings,
    Detach,
    ReloadConfig,
    OpenNotificationTarget,
    NewWorkspace,
    NewWorktree,
    RenameWorkspace,
    CloseWorkspace,
    NewTab,
    RenameTab,
    PreviousTab,
    NextTab,
    SwitchTab(u8),
    CloseTab,
    SplitVertical,
    SplitHorizontal,
    ClosePane,
    RenamePane,
    EditScrollback,
    ZoomPane,
    ToggleSidebar,
    /// The triage screen a desk cannot draw: every node, every workspace, every pane, blocked
    /// first. #289's table binds no `prefix+shift+h`, so this is one of the handful Kampr claims
    /// for itself rather than a departure from herdr's keymap.
    HerdView,
    /// The fleet board. `prefix+shift+f` is unbound in #289's table, like `shift+h`.
    FleetView,
    /// Take the line half-typed at the pane's own keyboard into the reply box, and empty it
    /// there. `prefix+shift+c` is unbound in #289's table; plain `c` is herdr's own new-tab.
    TakeDeskLine,
    /// Read the conversation this pane's agent launched. `prefix+shift+o` is unbound in #289's
    /// table; plain `o` is this client's own link-opener and is not free.
    OpenLaunched,
    /// One command, every online node. `prefix+shift+e` for execute.
    FleetRun,
    FocusPane(Dir),
    CyclePaneNext,
    CyclePanePrevious,
    LastPane,
    ToggleView,
    ToggleMouse,
    Pan(Dir),
    PanEdge(Dir),
    /// Up out of the live viewport and into the ring. Scrollback and the live grid are one
    /// surface, so this is the same window moving rather than a second panel.
    Scroll(Dir),
    PanReset,
    Move(Dir),
    WordNext,
    WordBack,
    WordEnd,
    ParagraphNext,
    ParagraphBack,
    LineStart,
    FirstNonBlank,
    LineEnd,
    HistoryTop,
    HistoryBottom,
    HalfPageUp,
    HalfPageDown,
    SearchForward,
    SearchBack,
    RepeatSearch,
    RepeatSearchBack,
    Select,
    SelectLine,
    Copy,
    OpenWorkspace,
    /// The sidebar's sessions/machines switch, from the navigator.
    ToggleOrder,
    /// herdr's `goto`: type a few letters of any pane on any node and go there.
    Switcher,
    /// The same box over the commands themselves. `prefix+:` is unbound in #289's table.
    Commands,
    /// A code for another device, from the herd this client is signed in to.
    PairDevice,
    /// The navigator's cursor to the nth machine.
    SwitchWorkspace(u8),
    /// Kampr's own mosaic: put the pane the navigator is on beside the one already on screen.
    /// It may come from a different session on a different host, which is the whole reason this
    /// client exists — and it needs no protocol support beyond watching several panes at once.
    PinPane,
    ClearMosaic,
    Wider,
    Narrower,
    Taller,
    Shorter,
    /// Tiled, side by side, stacked: kampr's own arrangement, for a mosaic with no tree to mirror.
    Arrange,
    Docker(crate::docker::Op),
    /// The list under the navigator's host: terminals, containers or background sessions.
    CycleArea(i8),
    HostMenu,
    /// The focused pane's folder, and what git says of it.
    Files,
    Changes,
    Ports,
    QuickSession,
    MakeOnHost,
    /// The navigator's machine among the others, for every client of the hub.
    MoveMachine(i8),
    /// The sidebar narrowed to the navigator's machine until the focus is cleared (docs/30 §2).
    FocusMachine,
    ClearFocus,
    CopyReply,
    CopyExchange,
    FoldAll,
    ToggleWrap,
    Pictures,
    Usage,
    PlayPause,
    SeekBack,
    SeekOn,
    StopSound,
    /// The hits of a transcript search as a list, or as the one line again.
    ListMatches,
    /// The next pane waiting on the operator, and the machine before or after this one. Their
    /// prefix keys, and those of the two boxes below, are unbound in #289's table.
    NeedsYou,
    StepMachine(i8),
    Themes,
    Layouts,
    /// What every agent did since this desk was last looked at (docs/35).
    Away,
    /// docs/37. Its key is unbound in #289's table too.
    Pulls,
    /// docs/38. Its key is unbound in #289's table too.
    Automations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    Do(Action),
    /// Push a keymap that persists until it is closed.
    Enter(Mode),
    /// Close the keymap on top of the stack.
    Leave,
}

/// herdr's own prefix, and this client's default. It is a value rather than a constant because
/// the escape hatch moves it: a prefix kampr does not claim is a prefix the pane's own program
/// gets, which is as close as a cell-grid client can come to "take the node's keymap instead".
pub const HERDR_PREFIX: KeyEvent = KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL);

pub const GOTO: KeyEvent = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::ALT);

/// Terminal ⇄ conversation with no prefix.
pub const SWAP: KeyEvent = KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT);

/// #290's footer is the whole grammar: `h/j/k/l w/b/e { } move - / ? search - n/N repeat -
/// v/space select - y/enter copy - q/esc exit`. The rest are vi's, which herdr's footer does not
/// list and #289 does not contradict.
pub fn copy(key: KeyEvent) -> Option<Bind> {
    use Action::*;
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('u') => Some(Bind::Do(HalfPageUp)),
            KeyCode::Char('d') => Some(Bind::Do(HalfPageDown)),
            _ => None,
        };
    }
    let bind = match key.code {
        KeyCode::Esc => Bind::Leave,
        KeyCode::Enter => Bind::Do(Copy),
        KeyCode::Left => Bind::Do(Move(Dir::Left)),
        KeyCode::Down => Bind::Do(Move(Dir::Down)),
        KeyCode::Up => Bind::Do(Move(Dir::Up)),
        KeyCode::Right => Bind::Do(Move(Dir::Right)),
        KeyCode::PageUp => Bind::Do(Scroll(Dir::Up)),
        KeyCode::PageDown => Bind::Do(Scroll(Dir::Down)),
        KeyCode::Home => Bind::Do(LineStart),
        KeyCode::End => Bind::Do(LineEnd),
        KeyCode::Char(c) => match c {
            'q' => Bind::Leave,
            'h' => Bind::Do(Move(Dir::Left)),
            'j' => Bind::Do(Move(Dir::Down)),
            'k' => Bind::Do(Move(Dir::Up)),
            'l' => Bind::Do(Move(Dir::Right)),
            'w' => Bind::Do(WordNext),
            'b' => Bind::Do(WordBack),
            'e' => Bind::Do(WordEnd),
            '{' => Bind::Do(ParagraphBack),
            '}' => Bind::Do(ParagraphNext),
            '0' => Bind::Do(LineStart),
            '^' => Bind::Do(FirstNonBlank),
            '$' => Bind::Do(LineEnd),
            'g' => Bind::Do(HistoryTop),
            'G' => Bind::Do(HistoryBottom),
            'V' => Bind::Do(SelectLine),
            '/' => Bind::Do(SearchForward),
            '?' => Bind::Do(SearchBack),
            'n' => Bind::Do(RepeatSearch),
            'N' => Bind::Do(RepeatSearchBack),
            'v' | ' ' => Bind::Do(Select),
            'y' => Bind::Do(Copy),
            _ => return None,
        },
        _ => return None,
    };
    Some(bind)
}

/// #290's footer: `h/l width - j/k height - esc done`, and `space` for the arrangement. **What it resizes is kampr's own mosaic
/// split, never the pane** — ADR 0002 — so a herdr user's fingers land somewhere honest instead
/// of on a code path that does not exist.
pub fn resize(key: KeyEvent) -> Option<Bind> {
    use Action::*;
    let bind = match key.code {
        KeyCode::Esc => Bind::Leave,
        KeyCode::Left => Bind::Do(Narrower),
        KeyCode::Right => Bind::Do(Wider),
        KeyCode::Down => Bind::Do(Shorter),
        KeyCode::Up => Bind::Do(Taller),
        KeyCode::Char('h') => Bind::Do(Narrower),
        KeyCode::Char('l') => Bind::Do(Wider),
        KeyCode::Char('j') => Bind::Do(Shorter),
        KeyCode::Char('k') => Bind::Do(Taller),
        KeyCode::Char(' ') => Bind::Do(Arrange),
        KeyCode::Char('q') => Bind::Leave,
        _ => return None,
    };
    Some(bind)
}

/// The keymaps that are fixed; the prefix and navigate modes are [`crate::keys::Keymap`]'s.
pub fn lookup(mode: Mode, key: KeyEvent) -> Option<Bind> {
    match mode {
        Mode::Pane | Mode::Prefix | Mode::Navigate => None,
        Mode::Copy => copy(key),
        Mode::Resize => resize(key),
        Mode::Results => results(key),
    }
}

/// Stepping the hits a transcript search found. `enter` leaves rather than opening anything: the
/// step *is* the opening — the transcript is already on the turn.
pub fn results(key: KeyEvent) -> Option<Bind> {
    use Action::*;
    let bind = match key.code {
        KeyCode::Esc | KeyCode::Enter => Bind::Leave,
        KeyCode::Down | KeyCode::Char('n') | KeyCode::Char('j') => Bind::Do(RepeatSearch),
        KeyCode::Up | KeyCode::Char('N') | KeyCode::Char('k') => Bind::Do(RepeatSearchBack),
        KeyCode::Char('l') => Bind::Do(ListMatches),
        KeyCode::Char('q') => Bind::Leave,
        _ => return None,
    };
    Some(bind)
}

/// The footers herdr draws for the keymaps `[keys]` does not reach, word for word (#290), so the strip under a Kampr pane says what the
/// strip under a herdr pane says — copy mode's with the vi motions herdr's does not list added.
pub fn footer(mode: Mode) -> Option<&'static str> {
    match mode {
        Mode::Pane | Mode::Prefix | Mode::Navigate => None,
        Mode::Copy => Some(
            "COPY  h/j/k/l w/b/e { } 0 ^ $ g G ^u ^d move · / ? search · n/N repeat · v/space V select · y/enter copy · q/esc exit",
        ),
        Mode::Resize => Some("RESIZE  h/l width · j/k height · space arrange · esc done"),
        // None: this mode's own row is the result line, which says both what was found and which
        // keys step it. A footer over the top of that would cover the answer with the question.
        Mode::Results => None,
    }
}
