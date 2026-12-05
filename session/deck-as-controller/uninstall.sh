#!/usr/bin/env bash
set -euo pipefail
[[ $# == 0 ]] || { echo "Usage: $0" >&2; exit 2; }
source "$(dirname -- "${BASH_SOURCE[0]}")/owner-common.sh"

if [[ -f $units/deckshell-controller.socket ]]; then
    systemctl disable --now deckshell-controller.socket
fi
if [[ -f $units/deckshell-controller.service ]]; then
    systemctl disable --now deckshell-controller.service
fi
if [[ -x $root_bin/deckshell-controllerd ]]; then
    "$root_bin/deckshell-controllerd" recover
fi
if [[ -f $units/deckshell-controller-power.service ]]; then
    # Keep recovery installed if Steam is unavailable and saved timers are pending.
    systemctl stop deckshell-controller-power.service || [[ -e /var/lib/deckshell-controller-power/timers.json ]]
    if [[ -e /var/lib/deckshell-controller-power/timers.json ]]; then
        systemctl start deckshell-controller-power.service
        echo "Steam idle timer recovery pending. Retry removal after Steam is available." >&2
        exit 1
    fi
    systemctl disable deckshell-controller-power.service
fi

rm -f -- "$units/deckshell-controller.socket" "$units/deckshell-controller.service" \
    "$units/deckshell-controller-power.service" "$root_bin/deckshell-controllerd" \
    "$tools_bin/deckshell-controller-power"
systemctl daemon-reload
printf '%s\n' "Controller service removed. Remembered hosts and AmdSetup backups are retained."
