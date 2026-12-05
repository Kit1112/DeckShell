#!/usr/bin/env bash
# Sandbox test for session/deck-as-controller/owner-switch.sh: non-root, fake tree, stub systemctl/install/IPC.
# Run: DECKSHELL_DRYRUN=1 bash session/tests/owner-switch-test.sh
set -euo pipefail
HERE=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
SCRIPT=$HERE/../deck-as-controller/owner-switch.sh
[[ $EUID != 0 ]] || { echo "run as a normal user" >&2; exit 1; }
TMP=$(mktemp -d)
trap 'chmod -R u+w "$TMP" 2>/dev/null; rm -rf "$TMP"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }

# Dry-run as root path: the real mode refuses under DECKSHELL_DRYRUN=1 before touching anything.
out=$(env -u DECKSHELL_OWNER_SWITCH_TEST DECKSHELL_DRYRUN=1 bash "$SCRIPT" "$(printf '0%.0s' {1..64})" 2>&1) && fail "dry-run accepted"
[[ $out == *dry-run* ]] || fail "dry-run message: $out"

setup() {
    R=$TMP/$1
    mkdir -p "$R"/{run,etc/systemd/system,var/lib,proc,home/deck/homebrew/plugins/deck-as-controller/dist,home/deck/homebrew/plugins/other}
    R=$(cd "$R" && pwd -P)
    local p=$R/home/deck/homebrew/plugins/deck-as-controller
    printf '{\n  "name": "Deck as Controller",\n  "author": "x"\n}\n' >"$p/plugin.json"
    echo main >"$p/main.py"
    echo js >"$p/dist/index.js"
    echo keep >"$R/home/deck/homebrew/plugins/other/plugin.json"
    PKG=$R/home/deck/.local/share/deckshell/deck-as-controller
    mkdir -p "$PKG/bin"
    cp "$HERE"/../deck-as-controller/* "$PKG/"
    printf '#!/bin/sh\necho d\n' >"$PKG/bin/deckshell-controllerd"
    printf '#!/bin/sh\necho p\n' >"$PKG/bin/deckshell-controller-power"
    chmod +x "$PKG/bin/"*
    (cd "$PKG" && find . -type f ! -name SHA256SUMS -printf '%P\n' | sort | xargs sha256sum >SHA256SUMS)
    MANIFEST=$(sha256sum <"$PKG/SHA256SUMS" | cut -d' ' -f1)
    STUBS=$R/stubs
    mkdir -p "$STUBS"
    # systemctl: units are "active" when $R/active/<unit> exists; restart of plugin_loader is recorded.
    cat >"$STUBS/systemctl" <<EOF
#!/usr/bin/env bash
R=$R
case "\$1" in
    is-active) [[ -e \$R/active/\${@: -1} ]] ;;
    cat) [[ \$2 == plugin_loader.service ]] ;;
    restart) echo "\$2" >>\$R/restarts; mkdir -p \$R/active; touch \$R/active/\$2 ;;
    *) exit 1 ;;
esac
EOF
    # install: copies binaries/units like install.sh, marks units active, creates the socket.
    cat >"$STUBS/install" <<EOF
#!/usr/bin/env bash
set -e
R=$R
[[ -e \$R/install-fails ]] && exit 1
echo install >>\$R/installs
mkdir -p \$R/var/lib/deckshell-controller/bin \$R/var/lib/deckshell-controller-tools \$R/active \$R/run/deckshell-controller-ipc
cp "\$1/bin/deckshell-controllerd" \$R/var/lib/deckshell-controller/bin/
cp "\$1/bin/deckshell-controller-power" \$R/var/lib/deckshell-controller-tools/
for u in deckshell-controller.socket deckshell-controller.service deckshell-controller-power.service; do
    cp "\$1/\$u" \$R/etc/systemd/system/; touch \$R/active/\$u
done
rm -f \$R/run/deckshell-controller-ipc/controller.sock
python3 -I -c 'import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' \$R/run/deckshell-controller-ipc/controller.sock
EOF
    cat >"$STUBS/ipc" <<EOF
#!/usr/bin/env bash
R=$R
if [[ -e \$R/ipc-conflict ]]; then echo 'reply {"decky_conflict":true}'; else echo ok; fi
EOF
    chmod +x "$STUBS"/*
}

run() {
    DECKSHELL_OWNER_SWITCH_TEST=1 DECKSHELL_OWNER_SWITCH_TEST_ROOT=$R \
        DECKSHELL_OWNER_SWITCH_TEST_SYSTEMCTL=$STUBS/systemctl \
        DECKSHELL_OWNER_SWITCH_TEST_INSTALL=$STUBS/install \
        DECKSHELL_OWNER_SWITCH_TEST_IPC=$STUBS/ipc \
        bash "$SCRIPT" "$@" 2>>"$R/stderr"
}
result() { cut -d' ' -f1 "$R/var/lib/deckshell-owner-switch/result"; }
plugin=home/deck/homebrew/plugins/deck-as-controller

# 1. Success, then idempotent rerun.
setup ok
run "$MANIFEST" || fail "ok run: $(cat "$R/stderr")"
[[ $(result) == OK ]] || fail "ok result"
[[ ! -e $R/$plugin ]] || fail "plugin still present"
[[ -e $R/home/deck/homebrew/plugins/other/plugin.json ]] || fail "other plugin touched"
[[ $(cat "$R/restarts") == plugin_loader.service ]] || fail "plugin_loader not restarted"
backup=$(cat "$R/var/lib/deckshell-owner-switch/plugin-backup/latest")
[[ $backup == "$R"/var/lib/deckshell-owner-switch/plugin-backup/deck-as-controller-*.tar.gz ]] || fail "backup path $backup"
tar -tzf "$backup" | grep -qx 'deck-as-controller/main.py' || fail "backup content"
[[ $(stat -c %a "$backup") == 644 ]] || fail "backup not readable"
[[ $(stat -c %a "$R/var/lib/deckshell-owner-switch/owner-switch.log") == 644 ]] || fail "log not readable"
ls "$R"/run | grep -q deckshell-owner-switch && fail "work dir left behind"
run "$MANIFEST" || fail "rerun: $(cat "$R/stderr")"
[[ $(result) == OK ]] || fail "rerun result"
[[ $(wc -l <"$R/installs") == 1 ]] || fail "rerun reinstalled the matching service"
[[ $(wc -l <"$R/restarts") == 1 ]] || fail "rerun restarted plugin_loader"

# 2. Wrong pinned manifest and tampered package: nothing changes.
setup tamper
run "$(printf 'a%.0s' {1..64})" && fail "wrong manifest accepted"
[[ $(result) == FAIL && -e $R/$plugin/main.py && ! -e $R/installs ]] || fail "wrong manifest changed state"
echo evil >>"$PKG/install.sh"
run "$MANIFEST" && fail "tampered package accepted"
[[ -e $R/$plugin/main.py && ! -e $R/installs ]] || fail "tampered package changed state"
setup symlink
ln -s /etc/passwd "$PKG/link"
run "$MANIFEST" && fail "symlink in package accepted"
[[ -e $R/$plugin/main.py ]] || fail "symlink package changed state"

# 3. Install failure leaves the plugin.
setup installfail
touch "$R/install-fails"
run "$MANIFEST" && fail "install failure accepted"
[[ -e $R/$plugin/main.py && ! -e $R/restarts ]] || fail "plugin touched after install failure"

# 4. Final check failure restores the plugin from the backup.
setup restore
touch "$R/ipc-conflict"
run "$MANIFEST" && fail "conflict accepted"
[[ $(result) == FAIL ]] || fail "restore result"
[[ $(cat "$R/$plugin/main.py") == main && $(cat "$R/$plugin/dist/index.js") == js ]] || fail "plugin not restored"
grep -q 'plugin restored' "$R/var/lib/deckshell-owner-switch/owner-switch.log" || fail "restore not logged"

# 5. Running sdcd or a symlinked plugin dir: refuse without touching anything.
setup sdcd
mkdir -p "$R/proc/4242"
printf '/usr/bin/python3\0-m\0sdcd\0--settings-dir\0/x\0' >"$R/proc/4242/cmdline"
run "$MANIFEST" && fail "running sdcd accepted"
[[ -e $R/$plugin/main.py && ! -e $R/installs ]] || fail "sdcd run changed state"
setup plink
mv "$R/$plugin" "$R/elsewhere"
ln -s "$R/elsewhere" "$R/$plugin"
run "$MANIFEST" && fail "symlinked plugin dir accepted"
[[ -e $R/elsewhere/main.py && -L $R/$plugin ]] || fail "symlinked plugin touched"
setup wrongplugin
printf '{"name": "Something Else"}\n' >"$R/$plugin/plugin.json"
run "$MANIFEST" && fail "foreign plugin.json accepted"
[[ -e $R/$plugin/main.py ]] || fail "foreign plugin removed"

echo "owner-switch tests passed"
