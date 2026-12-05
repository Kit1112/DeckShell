#!/usr/bin/env bash
# Opens the owner's polkit password window on the Deck for owner-switch.sh (Desktop Mode, KDE polkit agent).
# Runs on the PC. It stages the package (stage-on-deck.sh), pins the SHA-256 of owner-switch.sh and of the
# package manifest from the PC-side stage on the pkexec command line, and starts pkexec as a user unit so
# the graphical session's agent shows the window. The agent never sees, asks for or types the password.
#   switch-on-deck.sh USER@HOST            stage, then launch and wait (up to 10 min) for the owner
#   switch-on-deck.sh USER@HOST --no-stage launch again with the hashes of the previous stage
# Exit: pkexec's status (0 done, 126 dismissed/denied, 127 no agent or auth failure) or 1 on a launcher error.
# Result: /var/lib/deckshell-owner-switch/result and owner-switch.log on the Deck.
set -euo pipefail
REMOTE="${1:?usage: switch-on-deck.sh USER@HOST [--no-stage]}"
case "$REMOTE" in -*|*[[:space:]]*) echo 'invalid SSH destination' >&2; exit 2;; esac
SELF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
HASHES="${XDG_STATE_HOME:-$HOME/.local/state}/deckshell/owner-switch-hashes"
mkdir -p "$(dirname "$HASHES")"
if [ "${2:-}" != --no-stage ]; then
    STAGE_HASHES_OUT="$HASHES" bash "$SELF/stage-on-deck.sh" "$REMOTE"
fi
# shellcheck disable=SC1090
. "$HASHES"
[[ $MANIFEST =~ ^[0-9a-f]{64}$ && $SWITCH =~ ^[0-9a-f]{64}$ ]] || { echo "bad hashes in $HASHES" >&2; exit 1; }

PKG=/home/deck/.local/share/deckshell/deck-as-controller
# Root bootstrap: copy owner-switch.sh into a fresh root-only directory, check it there, run the copy.
BOOT="set -eu; umask 077; d=\$(mktemp -d /run/deckshell-owner-switch-boot.XXXXXX); trap 'rm -rf -- \"\$d\"' EXIT; cp -- $PKG/owner-switch.sh \"\$d/owner-switch.sh\"; [ \"\$(sha256sum <\"\$d/owner-switch.sh\" | cut -d' ' -f1)\" = $SWITCH ] || { echo 'owner-switch.sh SHA-256 mismatch' >&2; exit 1; }; /usr/bin/bash \"\$d/owner-switch.sh\" $MANIFEST"
UNIT="deckshell-owner-switch-$(date +%s)"
echo "unit $UNIT, manifest $MANIFEST, owner-switch.sh $SWITCH"
# shellcheck disable=SC2029
ssh "$REMOTE" "export XDG_RUNTIME_DIR=/run/user/\$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/\$(id -u)/bus
cd $PKG && sha256sum --quiet -c SHA256SUMS && [ \"\$(sha256sum <SHA256SUMS | cut -d' ' -f1)\" = $MANIFEST ] || { echo 'staged package differs from the PC stage' >&2; exit 1; }
systemd-run --user --unit=$UNIT --property=RemainAfterExit=yes --description='DeckShell owner switch (polkit window)' \
    /usr/bin/pkexec /usr/bin/bash -c $(printf '%q' "$BOOT")
for i in \$(seq 600); do
    s=\$(systemctl --user show -P ActiveState $UNIT); r=\$(systemctl --user show -P SubState $UNIT)
    [ \"\$r\" = running ] || break
    sleep 1
done
rc=\$(systemctl --user show -P ExecMainStatus $UNIT)
systemctl --user stop $UNIT >/dev/null 2>&1 || true
systemctl --user reset-failed $UNIT >/dev/null 2>&1 || true
echo \"pkexec status \$rc\"; cat /var/lib/deckshell-owner-switch/result 2>/dev/null || true
exit \"\${rc:-1}\""
