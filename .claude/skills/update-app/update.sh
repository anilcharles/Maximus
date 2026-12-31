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
./get-denoiser.sh || echo "Going on without a new denoiser for path-traced pictures." >&2

# The app of a release has another name for it.
engine="$app/Contents/MacOS/engine"
[ -f "$engine" ] || engine="$app/Contents/MacOS/maximus"

# Moved into place, because macOS can refuse a signed program that was written over.
cp target/release/maximus "$engine.new"
mv -f "$engine.new" "$engine"
if [ -d target/oidn ]; then
    mkdir -p "$app/Contents/Resources"
    rm -rf "$app/Contents/Resources/oidn"
    cp -R target/oidn "$app/Contents/Resources/"
fi
codesign --force --sign - "$engine"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Updated $app"
