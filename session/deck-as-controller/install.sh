#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: $0 DIRECTORY_WITH_BUILT_CONTROLLER_BINARIES" >&2
    exit 2
fi
source "$(dirname -- "${BASH_SOURCE[0]}")/owner-common.sh"
input_dir=$1
for binary in deckshell-controllerd deckshell-controller-power; do
    [[ -f $input_dir/$binary && -x $input_dir/$binary ]] || { echo "Missing binary: $binary" >&2; exit 1; }
done

# Stop the old listener/broker before replacing an installed version.
if [[ -f $units/deckshell-controller.socket ]]; then
    systemctl stop deckshell-controller.socket deckshell-controller.service
fi
if [[ -f $units/deckshell-controller-power.service ]]; then
    systemctl stop deckshell-controller-power.service
fi

install -d -o root -g root -m 0700 /var/lib/deckshell-controller "$root_bin"
install -d -o root -g root -m 0755 "$tools_bin"
install -o root -g root -m 0700 -- "$input_dir/deckshell-controllerd" "$root_bin/deckshell-controllerd"
install -o root -g root -m 0755 -- "$input_dir/deckshell-controller-power" "$tools_bin/deckshell-controller-power"
for unit in deckshell-controller.socket deckshell-controller.service deckshell-controller-power.service; do
    install -o root -g root -m 0644 -- "$owner_dir/$unit" "$units/$unit"
done
systemctl daemon-reload
systemctl enable --now deckshell-controller.socket deckshell-controller-power.service deckshell-controller.service
