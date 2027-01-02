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
./get-cpu-renderer.sh || echo "Going on without a new library for path tracing on the processor." >&2
./get-steam-audio.sh || echo "Going on without a new library for binaural sound and reflections." >&2

# The app of a release has another name for it.
engine="$app/Contents/MacOS/engine"
[ -f "$engine" ] || engine="$app/Contents/MacOS/maximus"

# Moved into place, because macOS can refuse a signed program that was written over.
cp target/release/maximus "$engine.new"
mv -f "$engine.new" "$engine"
for library in oidn cpu-renderer steam-audio; do
    [ -d "target/$library" ] || continue
    mkdir -p "$app/Contents/Resources"
    rm -rf "$app/Contents/Resources/$library"
    cp -R "target/$library" "$app/Contents/Resources/"
done
# It says which files open with a double click. The app of a release has another program to start.
list="$app/Contents/Info.plist"
starts=$(plutil -extract CFBundleExecutable raw "$list")
icon=$(plutil -extract CFBundleIconFile raw "$list")
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sed "s/VERSION/$version/" assets/macos/Info.plist > "$list.new"
plutil -replace CFBundleExecutable -string "$starts" "$list.new"
plutil -replace CFBundleIconFile -string "$icon" "$list.new"
mv -f "$list.new" "$list"
codesign --force --sign - "$engine"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Updated $app"
