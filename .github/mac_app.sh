#!/bin/sh
# Makes Maximus.app from a program that was built. Runs on a Mac.
#   mac_app.sh PROGRAM VERSION FOLDER
set -eu
program=$1 version=${2#v} app=$3/Maximus.app
assets=$(dirname "$0")/../assets

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/maximus"
cp "$(dirname "$0")/../LICENSE" "$app/Contents/Resources/"
sed "s/VERSION/$version/" "$assets/macos/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

icons=$(mktemp -d)/Maximus.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
    sips -z $size $size "$assets/logo.png" --out "$icons/icon_${size}x$size.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double "$assets/logo.png" --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Maximus.icns"

# For path-traced pictures and sounds in 3D. Maximus also works without them: see get-denoiser.sh,
# get-cpu-renderer.sh and get-steam-audio.sh.
for name in oidn cpu-renderer steam-audio; do
    if [ -d "$assets/../target/$name" ]; then
        rm -rf "$app/Contents/Resources/$name"
        cp -R "$assets/../target/$name" "$app/Contents/Resources/"
    fi
done

# Without a certificate from Apple. Apple silicon Macs refuse to start a program without this.
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose "$app"
