#!/usr/bin/env bash
# Runs native-frame-test.c under Wine on a hidden display:
#   nix develop .#windows -c nix/windows/gtk/native-frame-test.sh build
#   WINE=.../bin nix develop -c nix/windows/gtk/native-frame-test.sh run [percent]
# GTK_DLL_DIR takes another build of GTK, WINDOWS_TEST_DIR another folder.
set -e
here=$(cd "$(dirname "$0")" && pwd)
dir=${WINDOWS_TEST_DIR:-$here/../../../target/native-frame-test}
mkdir -p "$dir"
if [ "$1" = build ]; then
    # shellcheck disable=SC2046
    x86_64-w64-mingw32-clang -O1 -Wall -o "$dir/test.exe" "$here/native-frame-test.c" \
        $(x86_64-w64-mingw32-pkg-config --cflags --libs gtk4 | sed 's/-mms-bitfields//') -luser32
    printf '%s\n%s\n' "${GTK_DLL_DIR:-$WINDOWS_GTK/bin}" "$WINDOWS_SYSROOT/bin" > "$dir/dlls"
    exit
fi
if [ "$1" = run ]; then
    exec "$here/../../../scripts/headless" "$0" inside "${2:-100}"
fi
unset GDK_BACKEND DISPLAY
wine=${WINE:+$WINE/}
# One for each scale: Wine resizes its screen when the scale changes.
export WINEPREFIX=$dir/prefix-$2 WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
if [ ! -f "$WINEPREFIX/ready" ]; then
    mkdir -p "$WINEPREFIX"
    "${wine}wineboot" -i
    # No display at all: with one, its window manager sizes windows as well,
    # and only Wine's own rules are of interest.
    "${wine}wine" reg add 'HKCU\Software\Wine\Drivers' /v Graphics /d null /f
    "${wine}wine" reg add 'HKCU\Control Panel\Desktop' /v LogPixels /t REG_DWORD /d $(($2 * 96 / 100)) /f > /dev/null
    "${wine}wineserver" -k || true
    touch "$WINEPREFIX/ready"
fi
WINEPATH=$(sed 's|/|\\|g; s|^|Z:|' "$dir/dlls" | paste -sd ';')
export WINEPATH
result=0
timeout 120 "${wine}wine" "$dir/test.exe" || result=$?
"${wine}wineserver" -k || true
exit $result
