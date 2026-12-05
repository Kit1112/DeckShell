#!/usr/bin/env bash
# Sourced by the owner-operated installation scripts.
PATH=/usr/bin:/bin
export PATH
[[ ${DECKSHELL_DRYRUN:-} != 1 ]] || { echo "Controller installation is disabled in dry-run." >&2; exit 1; }
[[ $EUID == 0 ]] || { echo "Run this script as the Deck owner from an elevated shell." >&2; exit 1; }
[[ $(</sys/class/dmi/id/sys_vendor) == Valve ]] || { echo "Valve Steam Deck required." >&2; exit 1; }
case $(</sys/class/dmi/id/product_name) in
    Jupiter|Galileo) ;;
    *) echo "Valve Steam Deck required." >&2; exit 1 ;;
esac
id deck >/dev/null
owner_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
units=/etc/systemd/system
root_bin=/var/lib/deckshell-controller/bin
tools_bin=/var/lib/deckshell-controller-tools
