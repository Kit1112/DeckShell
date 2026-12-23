#!/usr/bin/env bash
# allow_bridge of session/deckshell-session.sh, and its removal by rollback.sh / uninstall.sh. Temp HOME only.
set -eu
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $1" >&2; exit 1; }
export HOME="$T"; unset XDG_DATA_HOME XDG_CONFIG_HOME DECKSHELL_STEAM_ROOT
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 0\n' >"$T/bin/systemctl"; chmod +x "$T/bin/systemctl"; PATH="$T/bin:$PATH"
log() { :; }
eval "$(sed -n '/^STEAM_ROOT=/p;/^CEF_MARK=/p;/^allow_bridge() {/,/^}/p' "$HERE/../deckshell-session.sh")"
F="$T/.local/share/Steam/.cef-enable-remote-debugging"
allow_bridge; [ ! -e "$T/.local/share/Steam" ] || fail "created a Steam folder"
mkdir -p "$T/.local/share/Steam"
for undo in rollback uninstall; do
    allow_bridge; [ -e "$F" ] && [ -e "$CEF_MARK" ] || fail "file or marker missing"
    allow_bridge; bash "$HERE/../$undo.sh" >/dev/null 2>&1; [ ! -e "$F" ] && [ ! -e "$CEF_MARK" ] || fail "$undo left it"
    : >"$F"; allow_bridge; [ ! -e "$CEF_MARK" ] || fail "claimed a foreign file"
    bash "$HERE/../$undo.sh" >/dev/null 2>&1; [ -e "$F" ] || fail "$undo removed a foreign file"; rm "$F"
done
sed -n '/^start_steam() {/,/^}/p' "$HERE/../deckshell-session.sh" | grep -q '^    allow_bridge$' || fail "start_steam does not call it"
echo ok
