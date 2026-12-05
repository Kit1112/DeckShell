#!/usr/bin/env bash
# owner-switch.sh — switch the Deck from the Decky "Deck as Controller" plugin to the native DeckShell service.
#
# Runs as root, started by the owner through pkexec (the password goes only into the polkit window).
# The launcher (tools/deck-as-controller/switch-on-deck.sh) never runs this file from the deck-writable
# package directory: its pkexec bootstrap first copies this script into a fresh root-only directory and
# checks its SHA-256 there, pinned on the pkexec command line. This script then copies the whole package
# into its own root-only directory, checks the manifest SHA-256 (argument 1, also pinned on the command
# line) and every file listed in it, and from then on uses only the verified copy.
#
#   owner-switch.sh MANIFEST_SHA256
#
# Steps (each one is idempotent):
#   1. install the native service from the verified copy (skipped when the installed files already match);
#   2. check the service, socket and IPC status;
#   3. back up /home/deck/homebrew/plugins/deck-as-controller to /var/lib/deckshell-owner-switch/plugin-backup/
#      and verify the archive by extracting and comparing it;
#   4. remove exactly that plugin directory and restart plugin_loader;
#   5. check again: plugin gone, service and socket up, IPC reports no Decky conflict.
# A failure before step 4 leaves the plugin untouched; a failure after it restores the plugin from the backup.
# The result goes to /var/lib/deckshell-owner-switch/owner-switch.log and .../result (world-readable).
#
# Tests: session/tests/owner-switch-test.sh (DECKSHELL_OWNER_SWITCH_TEST=1, non-root, fake tree and stubs).
# The whole body is a function so bash parses it completely before running anything.

main() {
    set -euo pipefail
    local test_mode=0
    if [[ ${DECKSHELL_OWNER_SWITCH_TEST:-} == 1 && $EUID != 0 ]]; then
        test_mode=1
        T=${DECKSHELL_OWNER_SWITCH_TEST_ROOT:?}
    else
        PATH=/usr/bin:/bin
        export PATH
        T=
        [[ ${DECKSHELL_DRYRUN:-} != 1 ]] || { echo "owner-switch is disabled in dry-run." >&2; exit 1; }
        [[ $EUID == 0 ]] || { echo "owner-switch must run as root (pkexec)." >&2; exit 1; }
    fi
    umask 022

    local manifest_sha=${1:-}
    [[ $# == 1 && $manifest_sha =~ ^[0-9a-f]{64}$ ]] || { echo "usage: owner-switch.sh MANIFEST_SHA256" >&2; exit 2; }

    SRC=$T/home/deck/.local/share/deckshell/deck-as-controller
    PLUGINS=$T/home/deck/homebrew/plugins
    PLUGIN=$PLUGINS/deck-as-controller
    STATE=$T/var/lib/deckshell-owner-switch
    BACKUPS=$STATE/plugin-backup
    LOG=$STATE/owner-switch.log
    RESULT=$STATE/result
    SOCKET=$T/run/deckshell-controller-ipc/controller.sock
    UNITS=$T/etc/systemd/system
    ROOT_BIN=$T/var/lib/deckshell-controller/bin
    TOOLS_BIN=$T/var/lib/deckshell-controller-tools
    TEST_MODE=$test_mode

    install -d -m 0755 -- "$STATE" "$BACKUPS"
    WORK=$(mktemp -d "$T/run/deckshell-owner-switch.XXXXXX")
    chmod 0700 -- "$WORK"
    trap 'rm -rf --one-file-system -- "$WORK"' EXIT
    printf 'RUNNING %s\n' "$(date -Is)" >"$RESULT.tmp" && mv -f -- "$RESULT.tmp" "$RESULT"
    log "start pid=$$ manifest=$manifest_sha"

    verify_package "$manifest_sha" || finish FAIL "package verification failed; nothing changed"
    preflight || finish FAIL "Decky plugin is active; nothing changed"

    if service_matches_package && service_healthy; then
        log "service already installed from this package and healthy; install skipped"
    else
        log "installing native service"
        run_install >>"$LOG" 2>&1 || finish FAIL "install.sh failed; plugin untouched"
    fi
    wait_for service_healthy 20 || finish FAIL "service not healthy after install; plugin untouched"
    log "service healthy"

    local backup
    if [[ -e $PLUGIN || -L $PLUGIN ]]; then
        check_plugin_path || finish FAIL "unexpected plugin path; plugin untouched"
        backup=$(backup_plugin) || finish FAIL "plugin backup failed; plugin untouched"
        log "backup verified: $backup"
        printf '%s\n' "$backup" >"$BACKUPS/latest"
        rm -rf --one-file-system -- "$PLUGIN"
        [[ ! -e $PLUGIN ]] || { restore_plugin "$backup"; finish FAIL "plugin removal failed; plugin restored"; }
        log "plugin directory removed: $PLUGIN"
        restart_loader || log "WARN plugin_loader restart reported failure"
    else
        backup=$(cat -- "$BACKUPS/latest" 2>/dev/null) || backup=
        log "plugin directory already absent; last backup: ${backup:-none}"
    fi

    if ! wait_for final_checks 20; then
        if [[ -n $backup && -f $backup ]]; then
            restore_plugin "$backup"
            finish FAIL "final checks failed; plugin restored from $backup"
        fi
        finish FAIL "final checks failed; no backup to restore"
    fi
    finish OK "native service active, plugin removed (backup: ${backup:-none})"
}

log() { printf '%s %s\n' "$(date -Is)" "$*" | tee -a "$LOG" >&2; }

finish() {
    log "RESULT $1: $2"
    printf '%s %s %s\n' "$1" "$(date -Is)" "$2" >"$RESULT.tmp" && mv -f -- "$RESULT.tmp" "$RESULT"
    chmod 0644 -- "$LOG" "$RESULT"
    [[ $1 == OK ]] && exit 0
    exit 1
}

# Copy the package into the root-only work directory and verify it there; never read it again from $SRC.
verify_package() {
    local want=$1 pkg=$WORK/pkg got f
    mkdir -m 0700 -- "$pkg"
    cp -R --no-preserve=ownership -- "$SRC/." "$pkg/" || { log "cannot copy $SRC"; return 1; }
    if [[ -n $(find "$pkg" -type l -print -quit) ]]; then log "package contains a symlink"; return 1; fi
    got=$(sha256sum <"$pkg/SHA256SUMS" | cut -d' ' -f1)
    [[ $got == "$want" ]] || { log "manifest SHA-256 $got != pinned $want"; return 1; }
    for f in owner-switch.sh install.sh uninstall.sh owner-common.sh deckshell-controller.socket \
        deckshell-controller.service deckshell-controller-power.service \
        bin/deckshell-controllerd bin/deckshell-controller-power; do
        awk -v f="$f" '$2 == f { found = 1 } END { exit !found }' "$pkg/SHA256SUMS" \
            || { log "manifest lacks $f"; return 1; }
    done
    (cd -- "$pkg" && sha256sum --strict --quiet -c SHA256SUMS) >>"$LOG" 2>&1 \
        || { log "package file SHA-256 mismatch"; return 1; }
    chmod 0755 -- "$pkg/bin/deckshell-controllerd" "$pkg/bin/deckshell-controller-power"
    log "package verified ($(wc -l <"$pkg/SHA256SUMS") files)"
}

# The plugin backend must be idle: never delete it under a running sdcd or its BlueZ/gadget state.
preflight() {
    local cmd p
    if [[ -e $T/run/systemd/system/bluetooth.service.d/sd-controller.conf ]]; then log "sdcd BlueZ drop-in present"; return 1; fi
    if [[ -e $T/sys/kernel/config/usb_gadget/deck_as_controller ]]; then log "sdcd USB gadget present"; return 1; fi
    for p in "$T"/proc/[0-9]*/cmdline; do
        cmd=$(tr '\0' ' ' <"$p" 2>/dev/null) || continue
        case " $cmd " in *" -m sdcd "*) log "sdcd running: ${p%/cmdline}"; return 1 ;; esac
    done
    return 0
}

service_matches_package() {
    cmp -s -- "$WORK/pkg/bin/deckshell-controllerd" "$ROOT_BIN/deckshell-controllerd" &&
        cmp -s -- "$WORK/pkg/bin/deckshell-controller-power" "$TOOLS_BIN/deckshell-controller-power" &&
        cmp -s -- "$WORK/pkg/deckshell-controller.socket" "$UNITS/deckshell-controller.socket" &&
        cmp -s -- "$WORK/pkg/deckshell-controller.service" "$UNITS/deckshell-controller.service" &&
        cmp -s -- "$WORK/pkg/deckshell-controller-power.service" "$UNITS/deckshell-controller-power.service"
}

service_healthy() {
    local u
    for u in deckshell-controller.socket deckshell-controller-power.service deckshell-controller.service; do
        sysctl is-active --quiet "$u" || return 1
    done
    [[ -S $SOCKET && ! -L $SOCKET ]] || return 1
    if [[ $TEST_MODE == 0 ]]; then
        [[ $(stat -c '%U %a' -- "$SOCKET") == "deck 600" ]] || return 1
    fi
}

final_checks() {
    [[ ! -e $PLUGIN && ! -L $PLUGIN ]] || return 1
    service_healthy || return 1
    local reply
    reply=$(ipc_status) || return 1
    [[ $reply == ok ]]
}

wait_for() {
    local check=$1 seconds=$2 i
    for ((i = 0; i < seconds; i++)); do
        "$check" && return 0
        sleep 1
    done
    "$check"
}

check_plugin_path() {
    [[ ! -L $PLUGIN && -d $PLUGIN ]] || { log "$PLUGIN is not a plain directory"; return 1; }
    [[ $(realpath -e -- "$PLUGIN") == "$PLUGIN" ]] || { log "$PLUGIN resolves elsewhere"; return 1; }
    grep -q '"name": *"Deck as Controller"' -- "$PLUGIN/plugin.json" || { log "$PLUGIN/plugin.json is not Deck as Controller"; return 1; }
}

# Prints the verified archive path.
backup_plugin() {
    local name archive check
    name=deck-as-controller-$(date +%Y%m%dT%H%M%S).tar.gz
    archive=$BACKUPS/$name
    tar -C "$PLUGINS" --one-file-system -czf "$WORK/$name" deck-as-controller >>"$LOG" 2>&1 || return 1
    check=$WORK/check
    mkdir -- "$check"
    tar -C "$check" -xzf "$WORK/$name" >>"$LOG" 2>&1 || return 1
    diff -r --no-dereference -- "$PLUGIN" "$check/deck-as-controller" >>"$LOG" 2>&1 || { log "backup differs from plugin"; return 1; }
    install -m 0644 -- "$WORK/$name" "$archive"
    cmp -s -- "$WORK/$name" "$archive" || return 1
    printf '%s\n' "$archive"
}

restore_plugin() {
    log "restoring plugin from $1"
    rm -rf --one-file-system -- "$PLUGIN"
    if tar -C "$PLUGINS" -xzpf "$1" >>"$LOG" 2>&1 && [[ -f $PLUGIN/plugin.json ]]; then
        log "plugin restored"
    else
        log "ERROR plugin restore failed; archive kept at $1"
    fi
    restart_loader || log "WARN plugin_loader restart reported failure"
}

restart_loader() {
    if ! sysctl cat plugin_loader.service >/dev/null 2>&1; then
        log "plugin_loader.service not installed; restart skipped"
        return 0
    fi
    sysctl restart plugin_loader.service >>"$LOG" 2>&1 || return 1
    wait_for loader_active 15 && log "plugin_loader restarted"
}

loader_active() { sysctl is-active --quiet plugin_loader.service; }

sysctl() {
    if [[ $TEST_MODE == 1 ]]; then "$DECKSHELL_OWNER_SWITCH_TEST_SYSTEMCTL" "$@"; else systemctl "$@"; fi
}

run_install() {
    if [[ $TEST_MODE == 1 ]]; then "$DECKSHELL_OWNER_SWITCH_TEST_INSTALL" "$WORK/pkg"; return; fi
    bash -- "$WORK/pkg/install.sh" "$WORK/pkg/bin"
}

# Asks the service for its status as the deck user (the socket accepts only deck); prints "ok" when the
# reply is a state without a Decky conflict.
ipc_status() {
    if [[ $TEST_MODE == 1 ]]; then "$DECKSHELL_OWNER_SWITCH_TEST_IPC"; return; fi
    runuser -u deck -- /usr/bin/python3 -I -c '
import json, socket, struct, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(3)
s.connect(sys.argv[1])
body = json.dumps({"version": 1, "op": "status"}).encode()
s.sendall(struct.pack(">I", len(body)) + body)
def read(n):
    data = b""
    while len(data) < n:
        chunk = s.recv(n - len(data))
        if not chunk:
            raise SystemExit("short reply")
        data += chunk
    return data
(size,) = struct.unpack(">I", read(4))
reply = json.loads(read(size))
status = reply.get("status") or {}
print("ok" if reply.get("result") == "state" and status.get("decky_conflict") is False else "reply " + json.dumps(reply))
' "$SOCKET"
}

main "$@"
exit
