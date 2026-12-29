#!/bin/sh
# Builds Maximus and puts it into the installed app.
set -eu
app=/Applications/Maximus.app
cd "$(dirname "$0")/../../.."

[ -d "$app" ] || { echo "$app doesn't exist." >&2; exit 1; }
if pgrep -f "^$app/Contents/MacOS/" >/dev/null; then
    echo "Maximus is open. Save your scene and quit it first." >&2
    exit 1
fi

cargo build --locked --release

# Moved into place, because macOS can refuse a signed program that was written over.
cp target/release/maximus "$app/Contents/MacOS/engine.new"
mv -f "$app/Contents/MacOS/engine.new" "$app/Contents/MacOS/engine"
codesign --force --sign - "$app/Contents/MacOS/engine"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Updated $app"
