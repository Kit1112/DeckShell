#!/usr/bin/env bash
# make-pack.sh [STEAMUI_DIR]  ->  tools/cdp/build/asset-pack (not in Git): the icons and the Russian/English strings that
# crates/steam-assets/build.rs embeds into the binary. Icons come from the local icon cache (extract.mjs; it reads only
# webpack clients, so keep the pack once made), strings from STEAMUI_DIR (default: the local Steam install).
set -eu
cd "$(dirname "$0")/../.."
OUT=tools/cdp/build/asset-pack
CACHE="${DECKSHELL_ASSETS:-${XDG_CACHE_HOME:-$HOME/.cache}/deckshell/assets}"
[ -f "$CACHE/index.json" ] || node tools/extract-assets/extract.mjs
mkdir -p "$OUT/icons" "$OUT/loc"
if [ "$CACHE" != "$OUT" ]; then cp "$CACHE"/icons/*.svg "$OUT/icons/"; cp "$CACHE/index.json" "$OUT/"; fi
cargo run -q -p steam-assets --example dump_strings -- "${1:-${DECKSHELL_STEAM:-$HOME/.local/share/Steam}/steamui}" "$OUT/loc"
# Settings and controller SVGs for app/build.rs on machines without a webpack bundle
SP="${DECKSHELL_SP_JS:-tools/cdp/build/src/sp.js}"
if [ -f "$SP" ]; then mkdir -p "$OUT/svgs"; node tools/extract-assets/internet.mjs "$SP" "$OUT/svgs"; fi
du -sh "$OUT"
