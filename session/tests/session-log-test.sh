#!/usr/bin/env bash
# session-log.py: rotation, and a log that cannot be written never ends the reader (its end would kill the session).
set -eu
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; LOGGER="$HERE/../session-log.py"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }

printf 'one\ntwo\n' | python3 "$LOGGER" "$T/a.log"
printf 'three\n' | python3 "$LOGGER" "$T/a.log"
[ "$(cat "$T/a.log")" = "$(printf 'one\ntwo\nthree')" ] || fail "append"

head -c 5000000 /dev/zero | python3 "$LOGGER" "$T/b.log"
[ "$(stat -c %s "$T/b.log.old")" = 4194304 ] && [ "$(stat -c %s "$T/b.log")" = 805696 ] || fail "rotation"

# the writer must survive: a full disk, a directory that is not there, a rotation that is refused
survives() { # name, log path
    { head -c 200000 /dev/zero && sleep 0.3 && head -c 200000 /dev/zero && echo written >"$T/$1"; } 2>/dev/null | python3 "$LOGGER" "$2" 2>"$T/err" || fail "$1: logger failed"
    [ -e "$T/$1" ] || fail "$1: the writer was killed"
    [ ! -s "$T/err" ] || fail "$1: $(cat "$T/err")"
}
survives full-disk /dev/full
survives no-directory "$T/missing/x.log"
truncate -s 4194304 "$T/c.log"; mkdir -p "$T/c.log.old/busy"
survives refused-rotation "$T/c.log"
echo "ok: session-log"
