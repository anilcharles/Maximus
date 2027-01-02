#!/bin/sh
# Fetches Steam Audio, which lets sounds come from all around and back from walls, into target/steam-audio.
# Maximus also works without it. Give a Rust target to get the files for another computer:
#   ./get-steam-audio.sh aarch64-apple-darwin
set -eu
cd "$(dirname "$0")"

version=4.8.1
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
    aarch64-apple-darwin) library=lib/osx/libphonon.dylib ;;
    x86_64-pc-windows-msvc) library=lib/windows-x64/phonon.dll ;;
    x86_64-unknown-linux-gnu) library=lib/linux-x64/libphonon.so ;;
    *)
        echo "There is no Steam Audio for $target here." >&2
        exit 1
        ;;
esac

if [ "$(cat target/steam-audio/version 2>/dev/null)" = "$version $library" ]; then
    echo "target/steam-audio is up to date"
    exit
fi

mkdir -p target
work=$(mktemp -d target/steam-audio.XXXXXX)
trap 'rm -rf "$work"' EXIT

# Downloads a file, and stops if it is not the expected one.
fetch() {
    curl -sSfL --retry 3 -o "$work/$1" "$2"
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum "$work/$1")
    else
        actual=$(shasum -a 256 "$work/$1")
    fi
    # Some versions of sha256sum put a backslash in front.
    actual=$(echo "$actual" | tr -d '\\' | cut -d ' ' -f 1)
    [ "$actual" = "$3" ] || { echo "$1 is not the expected file" >&2; exit 1; }
}
from=https://github.com/ValveSoftware/steam-audio/releases/download/v$version
fetch all.zip "$from/steamaudio_$version.zip" \
    4a0aa5ec1176f38f0b0993a37c2259d9e86f27e22d5e24f83ec4c3cb9a1d5449
fetch LICENSE.txt "https://raw.githubusercontent.com/ValveSoftware/steam-audio/v$version/LICENSE.md" \
    cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30

# The rest is for other computers and large.
files="steamaudio/$library steamaudio/THIRDPARTY.md"
# Git Bash comes without unzip, but the tar of Windows opens zip files too.
if command -v unzip >/dev/null; then
    # shellcheck disable=SC2086
    unzip -q "$work/all.zip" $files -d "$work"
else
    # shellcheck disable=SC2086
    "$(cygpath "$SYSTEMROOT")/System32/tar.exe" xf "$work/all.zip" -C "$work" $files
fi
mkdir -p "$work/new/lib"
cp "$work/steamaudio/$library" "$work/new/lib/"
cp "$work/steamaudio/THIRDPARTY.md" "$work/LICENSE.txt" "$work/new/"
echo "$version $library" >"$work/new/version"

rm -rf target/steam-audio
mv "$work/new" target/steam-audio
echo "Steam Audio $version is in target/steam-audio"
