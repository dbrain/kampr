#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

# --dropdown starts a hidden drop-down at login that F12 shows and hides, on the screen the pointer
# is on; --height=N and --width=N are percentages of that screen. --no-dropdown takes it away again.
DROPDOWN=""
DROPDOWN_ARGS=""
for arg in "$@"; do
    case "$arg" in
        --dropdown) DROPDOWN=on ;;
        --no-dropdown) DROPDOWN=off ;;
        --height=* | --width=*) DROPDOWN_ARGS+=" $arg" ;;
        *) echo "usage: $0 [--dropdown [--height=PERCENT] [--width=PERCENT] | --no-dropdown]" >&2; exit 2 ;;
    esac
done

PREFIX="${PREFIX:-$HOME/.local}"
APP_DIR="$PREFIX/share/kampr-desktop"
BIN_DIR="$PREFIX/bin"
DESKTOP_DIR="$PREFIX/share/applications"
AUTOSTART="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/kampr-desktop.desktop"
BUILT="desktopApp/build/compose/binaries/main/app/kampr"

# A GRADLE_HOME on this machine silently overrides the wrapper (#67).
env -u GRADLE_HOME ./gradlew :desktopApp:createDistributable --console=plain
if [[ ! -x "$BUILT/bin/kampr" ]]; then
    echo "error: gradle did not produce $BUILT" >&2
    exit 1
fi

mkdir -p "$APP_DIR" "$BIN_DIR" "$DESKTOP_DIR"
rsync -a --delete "$BUILT/" "$APP_DIR/"

CFG="$APP_DIR/lib/app/kampr.cfg"
AOT_LINE='java-options=-XX:AOTCache=$APPDIR/kampr.aot'

cfg_with() {
    awk -v line="$AOT_LINE" -v opts="$(printf 'java-options=%s\n' "$@")" \
        '$0 == line { print opts; next } 1' "$CFG.orig" >"$CFG"
}

# The launcher ignores JDK_JAVA_OPTIONS, and the jlinked runtime has no bin/java for the JVM's
# one-step AOTCacheOutput to fork, so record and create run through the launcher with its cfg
# swapped. The record run is a real launch to the first screen, which doubles as a smoke test.
train_aot() {
    local seconds="${KAMPR_TRAIN_SECONDS:-15}" log="$APP_DIR/aot-training.log" pid
    cp "$CFG" "$CFG.orig"
    trap 'mv -f "$CFG.orig" "$CFG"' EXIT

    echo "training startup cache: Kampr opens for ${seconds}s and closes on its own"
    cfg_with '-XX:AOTMode=record' '-XX:AOTConfiguration=$APPDIR/kampr.aotconf'
    "$APP_DIR/bin/kampr" >"$log" 2>&1 &
    pid=$!
    sleep "$seconds"
    if ! kill -TERM "$pid" 2>/dev/null; then
        echo "error: Kampr exited during its first ${seconds}s; see $log" >&2
        exit 1
    fi
    wait "$pid" || true

    cfg_with '-XX:AOTMode=create' '-XX:AOTConfiguration=$APPDIR/kampr.aotconf' '-XX:AOTCache=$APPDIR/kampr.aot'
    "$APP_DIR/bin/kampr" >>"$log" 2>&1
    rm -f "$APP_DIR/lib/app/kampr.aotconf"
}

if ! grep -qxF "$AOT_LINE" "$CFG"; then
    echo "error: $CFG has no '$AOT_LINE' to train against" >&2
    exit 1
elif [[ -n "${KAMPR_NO_TRAIN:-}" || -z "${DISPLAY:-}" ]]; then
    echo "skipping startup cache training (needs DISPLAY and KAMPR_NO_TRAIN unset)"
else
    train_aot
fi

# The node's CLI is also called kampr, so the launcher takes a name of its own.
ln -sf "$APP_DIR/bin/kampr" "$BIN_DIR/kampr-desktop"

cat >"$DESKTOP_DIR/kampr-desktop.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Kampr
Comment=Remote access to your herd
Exec=$APP_DIR/bin/kampr
Icon=$APP_DIR/lib/kampr.png
Categories=Development;System;TerminalEmulator;
Terminal=false
StartupWMClass=dev-kampr-desktop-MainKt
EOF

case "$DROPDOWN" in
    on)
        mkdir -p "$(dirname "$AUTOSTART")"
        cat >"$AUTOSTART" <<EOF
[Desktop Entry]
Type=Application
Name=Kampr drop-down
Exec=$APP_DIR/bin/kampr --dropdown$DROPDOWN_ARGS
Icon=$APP_DIR/lib/kampr.png
Terminal=false
X-GNOME-Autostart-enabled=true
EOF
        ;;
    off) rm -f "$AUTOSTART" ;;
esac

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi

echo
echo "kampr desktop installed to $APP_DIR"
echo "  launcher: $BIN_DIR/kampr-desktop"
echo "  desktop entry: $DESKTOP_DIR/kampr-desktop.desktop"
if [[ -f "$AUTOSTART" ]]; then
    echo "  drop-down: starts at login; F12 (or kampr-desktop --toggle) shows and hides it"
    echo "  start it now with: kampr-desktop --dropdown &"
fi
echo "re-run this script to update."
