#!/usr/bin/env bash
set -euo pipefail
STUDIO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$STUDIO_ROOT"
python3 FerroUI/scripts/apps/sync-workspace.py --check .
export FERROUI_BROWSER_WORKSPACE="$STUDIO_ROOT"
FerroUI/scripts/build-browser.sh pdf-studio --out "$STUDIO_ROOT/dist" "$@"
npm ci
npm run build -- --out "$STUDIO_ROOT/dist"
touch "$STUDIO_ROOT/dist/.nojekyll"
