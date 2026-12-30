use crate::docker::Op;
use crate::keymap::{Action, Bind, Dir, Mode};

pub type Default = (Bind, &'static [&'static str]);

/// #289's table, verbatim, plus the handful of binds herdr ships **unbound** that Kampr needs
/// for panning, the view swap and the mouse toggle. `prefix+space` is `last_pane`, which is the
/// operator's own config rather than the shipped default (#289).
pub fn prefix() -> Vec<Default> {
    use Action::*;
    let mut table: Vec<Default> = vec![
        (Bind::Do(Keybinds), &["?"]),
        (Bind::Do(Commands), &[":"]),
        (Bind::Do(Settings), &["s"]),
        (Bind::Do(Detach), &["q"]),
        (Bind::Do(ReloadConfig), &["shift+r"]),
        (Bind::Do(OpenNotificationTarget), &["o"]),
        (Bind::Enter(Mode::Navigate), &["w"]),
        (Bind::Do(Switcher), &["g"]),
        (Bind::Do(NewWorkspace), &["shift+n"]),
        (Bind::Do(NewWorktree), &["shift+g"]),
        (Bind::Do(RenameWorkspace), &["shift+w"]),
        (Bind::Do(CloseWorkspace), &["shift+d"]),
        (Bind::Do(NewTab), &["c"]),
        (Bind::Do(RenameTab), &[",", "shift+t"]),
        (Bind::Do(PreviousTab), &["p"]),
        (Bind::Do(NextTab), &["n"]),
        (Bind::Do(CloseTab), &["shift+x"]),
        (Bind::Do(SplitVertical), &["v"]),
        (Bind::Do(SplitHorizontal), &["-"]),
        (Bind::Do(ClosePane), &["x"]),
        (Bind::Do(RenamePane), &["shift+p"]),
        (Bind::Do(EditScrollback), &["e"]),
        (Bind::Enter(Mode::Copy), &["["]),
        (Bind::Do(Copy), &["y"]),
        (Bind::Do(SearchForward), &["/"]),
        (Bind::Do(ZoomPane), &["z"]),
        (Bind::Do(Files), &["f"]),
        (Bind::Do(Changes), &["d"]),
        (Bind::Do(Ports), &["i"]),
        (Bind::Enter(Mode::Resize), &["r"]),
        (Bind::Do(ToggleSidebar), &["b"]),
        (Bind::Do(HerdView), &["shift+h"]),
        (Bind::Do(FleetView), &["shift+f"]),
        (Bind::Do(FleetRun), &["shift+e"]),
        (Bind::Do(TakeDeskLine), &["shift+c"]),
        (Bind::Do(OpenLaunched), &["shift+o"]),
        (Bind::Do(ToggleView), &["shift+v"]),
        (Bind::Do(PairDevice), &["shift+a"]),
        (Bind::Do(ToggleMouse), &["m"]),
        (Bind::Do(ClearMosaic), &["shift+m"]),
        (Bind::Do(LastPane), &["space"]),
        (Bind::Do(ClearFocus), &["u"]),
        (Bind::Do(CopyReply), &["shift+y"]),
        (Bind::Do(CopyExchange), &["ctrl+y"]),
        (Bind::Do(FoldAll), &["shift+z"]),
        (Bind::Do(ToggleWrap), &["\\"]),
        (Bind::Do(Pictures), &["shift+i"]),
        (Bind::Do(Usage), &["shift+u"]),
        (Bind::Do(PlayPause), &[";"]),
        (Bind::Do(SeekBack), &["<"]),
        (Bind::Do(SeekOn), &[">"]),
        (Bind::Do(StopSound), &["."]),
        (Bind::Do(NeedsYou), &["a"]),
        (Bind::Do(StepMachine(-1)), &["shift+k"]),
        (Bind::Do(StepMachine(1)), &["shift+j"]),
        (Bind::Do(Themes), &["t"]),
        (Bind::Do(Layouts), &["shift+l"]),
        (Bind::Do(Away), &["shift+b"]),
        (Bind::Do(Pulls), &["ctrl+p"]),
        (Bind::Do(Automations), &["ctrl+w"]),
        (Bind::Do(PanReset), &["0"]),
        (Bind::Do(FocusPane(Dir::Left)), &["h"]),
        (Bind::Do(FocusPane(Dir::Down)), &["j"]),
        (Bind::Do(FocusPane(Dir::Up)), &["k"]),
        (Bind::Do(FocusPane(Dir::Right)), &["l"]),
        (Bind::Do(CyclePaneNext), &["tab"]),
        (Bind::Do(CyclePanePrevious), &["shift+tab"]),
        (Bind::Do(Pan(Dir::Left)), &["left"]),
        (Bind::Do(Pan(Dir::Right)), &["right"]),
        (Bind::Do(Pan(Dir::Up)), &["up"]),
        (Bind::Do(Pan(Dir::Down)), &["down"]),
        (Bind::Do(PanEdge(Dir::Left)), &["home"]),
        (Bind::Do(PanEdge(Dir::Right)), &["end"]),
        (Bind::Do(Scroll(Dir::Up)), &["pgup"]),
        (Bind::Do(Scroll(Dir::Down)), &["pgdn"]),
    ];
    table.extend(
        DIGITS
            .iter()
            .zip(1u8..)
            .map(|(key, n)| (Bind::Do(SwitchTab(n)), *key)),
    );
    table
}

/// #289's navigate mode: the second keymap that wins while `prefix+w` is open, and takes no prefix.
pub fn navigate() -> Vec<Default> {
    use Action::*;
    let mut table: Vec<Default> = vec![
        (Bind::Leave, &["q"]),
        (Bind::Do(OpenWorkspace), &["enter"]),
        (Bind::Do(CyclePaneNext), &["tab"]),
        (Bind::Do(CyclePanePrevious), &["shift+tab"]),
        (Bind::Do(Move(Dir::Up)), &["up", "k"]),
        (Bind::Do(Move(Dir::Down)), &["down", "j"]),
        (Bind::Do(Move(Dir::Left)), &["left", "h"]),
        (Bind::Do(Move(Dir::Right)), &["right", "l"]),
        (Bind::Do(MoveMachine(-1)), &["shift+k"]),
        (Bind::Do(MoveMachine(1)), &["shift+j"]),
        (Bind::Do(ToggleOrder), &["o"]),
        (Bind::Do(PinPane), &["space"]),
        (Bind::Do(Docker(Op::Shell)), &["s"]),
        (Bind::Do(Docker(Op::Restart)), &["r"]),
        (Bind::Do(Docker(Op::Power)), &["x"]),
        (Bind::Do(Docker(Op::Adopt)), &["a"]),
        (Bind::Do(CycleArea(-1)), &["["]),
        (Bind::Do(CycleArea(1)), &["]"]),
        (Bind::Do(HostMenu), &[".", "m"]),
        (Bind::Do(QuickSession), &["n"]),
        (Bind::Do(MakeOnHost), &["shift+n"]),
        (Bind::Do(FocusMachine), &["f"]),
        (Bind::Do(ClearFocus), &["u"]),
    ];
    table.extend(
        DIGITS
            .iter()
            .zip(1u8..)
            .map(|(key, n)| (Bind::Do(SwitchWorkspace(n)), *key)),
    );
    table
}

const DIGITS: [&[&str]; 9] = [
    &["1"],
    &["2"],
    &["3"],
    &["4"],
    &["5"],
    &["6"],
    &["7"],
    &["8"],
    &["9"],
];
