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

# Without this, macOS can run an app at half the resolution of a Retina screen and stretch it.
plist="$app/Contents/Info.plist"
sharp=$(plutil -extract NSHighResolutionCapable raw -o - "$plist" 2>/dev/null) || sharp=missing
if [ "$sharp" != true ]; then
    plutil -replace NSHighResolutionCapable -bool true "$plist"
    # So that macOS reads the file again.
    touch "$app"
    echo "Turned on full resolution for Retina screens (NSHighResolutionCapable was $sharp)."
fi

# Moved into place, because macOS can refuse a signed program that was written over.
cp target/release/maximus "$app/Contents/MacOS/engine.new"
mv -f "$app/Contents/MacOS/engine.new" "$app/Contents/MacOS/engine"
codesign --force --sign - "$app/Contents/MacOS/engine"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Updated $app"
