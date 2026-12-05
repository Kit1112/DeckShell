#!/usr/bin/env bash
# Build the Deck as Controller service binaries (glibc 2.34) and stage the owner package on the Deck:
#   ~/.local/share/deckshell/deck-as-controller/{install.sh,uninstall.sh,owner-common.sh,*.service,*.socket,bin/}
# Copies files as the deck user only. It never runs sudo, systemctl or the installer.
# tools/deck-as-controller/switch-on-deck.sh stages through this script and opens the owner's polkit window.
#   stage-on-deck.sh USER@HOST
set -eu
REMOTE="${1:?usage: stage-on-deck.sh USER@HOST}"
case "$REMOTE" in -*|*[[:space:]]*) echo 'invalid SSH destination' >&2; exit 2;; esac
SELF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd "$SELF/../.." && pwd -P)"
CACHE_ROOT="${CARGO_TARGET_DIR:-$HOME/.cache/deckshell/zig-target}"
KEY="$(printf '%s' "$ROOT" | sha256sum | cut -d' ' -f1)"
export CARGO_TARGET_DIR="$CACHE_ROOT/worktrees/$KEY"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export PATH="$HOME/.local/opt/zig:$PATH"
cd "$ROOT"
cargo zigbuild --release -p deck-as-controller --bins --target x86_64-unknown-linux-gnu.2.34
OUT="$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir "$STAGE/bin"
for b in deckshell-controllerd deckshell-controller-power; do
    "$ROOT/tools/gamescope/check-glibc.sh" "$OUT/$b" 2.34
    install -m 0755 "$OUT/$b" "$STAGE/bin/$b"
done
cp "$ROOT"/session/deck-as-controller/* "$STAGE/"
(cd "$STAGE/bin" && sha256sum deckshell-controllerd deckshell-controller-power >SHA256SUMS)
# Root-level manifest checked by owner-switch.sh; its own SHA-256 is pinned on the pkexec command line.
(cd "$STAGE" && find . -type f ! -name SHA256SUMS -printf '%P\n' | LC_ALL=C sort | xargs sha256sum >SHA256SUMS)
if [ -n "${STAGE_HASHES_OUT:-}" ]; then
    { echo "MANIFEST=$(sha256sum <"$STAGE/SHA256SUMS" | cut -d' ' -f1)"
      echo "SWITCH=$(sha256sum <"$STAGE/owner-switch.sh" | cut -d' ' -f1)"; } >"$STAGE_HASHES_OUT"
fi
DEST=.local/share/deckshell/deck-as-controller
ssh "$REMOTE" "rm -rf $DEST.new && mkdir -p $DEST.new"
tar -C "$STAGE" -cf - . | ssh "$REMOTE" "tar -xf - -C $DEST.new && rm -rf $DEST.old && { [ ! -e $DEST ] || mv $DEST $DEST.old; } && mv $DEST.new $DEST && rm -rf $DEST.old"
cat "$STAGE/bin/SHA256SUMS"
echo "owner command: sudo bash /home/deck/$DEST/install.sh /home/deck/$DEST/bin"
