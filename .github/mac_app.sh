#!/bin/sh
# Makes Maximus.app from a program that was built. Runs on a Mac.
#   mac_app.sh PROGRAM VERSION FOLDER
set -eu
program=$1 version=${2#v} app=$3/Maximus.app
assets=$(dirname "$0")/../assets

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$program" "$app/Contents/MacOS/maximus"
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

# For path-traced pictures. Maximus also works without it: see get-denoiser.sh.
if [ -d "$assets/../target/oidn" ]; then
    rm -rf "$app/Contents/Resources/oidn"
    cp -R "$assets/../target/oidn" "$app/Contents/Resources/"
fi

# Without a certificate from Apple. Apple silicon Macs refuse to start a program without this.
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose "$app"
