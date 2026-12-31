#!/bin/sh
# Fetches Open Image Denoise, which cleans up path-traced pictures, into target/oidn.
# Maximus also works without it. Give a Rust target to get the files for another computer:
#   ./get-denoiser.sh aarch64-apple-darwin
set -eu
cd "$(dirname "$0")"

version=2.5.1
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
    aarch64-apple-darwin)
        file=oidn-$version.arm64.macos.tar.gz
        sum=98e0aca8e7ab69e9f4f0191582a500fd8b0d9085d68662f18ab6469e934a6efd
        ;;
    x86_64-pc-windows-msvc)
        file=oidn-$version.x64.windows.zip
        sum=f11f91bc072a5e3a564515724cb72ab8fcfbc445c84a84c197ff9b16cc01396f
        ;;
    x86_64-unknown-linux-gnu)
        file=oidn-$version.x86_64.linux.tar.gz
        sum=743c3e2aff8c220d5d70fe6cb970fb3d36f2702d2693c61d1d148e404cf37cd6
        ;;
    *)
        echo "There is no Open Image Denoise for $target here." >&2
        exit 1
        ;;
esac

if [ "$(cat target/oidn/version 2>/dev/null)" = "$file" ]; then
    echo "target/oidn is up to date"
    exit
fi

mkdir -p target
work=$(mktemp -d target/oidn.XXXXXX)
trap 'rm -rf "$work"' EXIT
curl -sSfL --retry 3 -o "$work/$file" \
    "https://github.com/RenderKit/oidn/releases/download/v$version/$file"
if command -v sha256sum >/dev/null; then
    actual=$(sha256sum "$work/$file")
else
    actual=$(shasum -a 256 "$work/$file")
fi
# Some versions of sha256sum put a backslash in front.
actual=$(echo "$actual" | tr -d '\\' | cut -d ' ' -f 1)
[ "$actual" = "$sum" ] || { echo "$file is not the expected file" >&2; exit 1; }

case "$file" in
    *.zip)
        # Git Bash comes without unzip, but the tar of Windows opens zip files too.
        if command -v unzip >/dev/null; then
            unzip -q "$work/$file" -d "$work"
        else
            "$(cygpath "$SYSTEMROOT")/System32/tar.exe" xf "$work/$file" -C "$work"
        fi
        ;;
    *) tar xzf "$work/$file" -C "$work" ;;
esac
from=$(echo "$work"/oidn-*/)

# Only what runs on the processor and on Apple's graphics cards. The rest is for others and large.
# The libraries look for each other in a folder with this name.
mkdir -p "$work/oidn/lib"
case "$target" in
    *windows*)
        cp "$from"bin/OpenImageDenoise.dll "$from"bin/OpenImageDenoise_core.dll \
            "$from"bin/OpenImageDenoise_device_cpu.dll "$from"bin/tbb12.dll "$work/oidn/lib/"
        ;;
    *darwin)
        cp -P "$from"lib/libOpenImageDenoise.2* "$from"lib/libOpenImageDenoise_core.* \
            "$from"lib/libOpenImageDenoise_device_cpu.* \
            "$from"lib/libOpenImageDenoise_device_metal.* "$from"lib/libtbb.12* "$work/oidn/lib/"
        ;;
    *)
        cp -P "$from"lib/libOpenImageDenoise.so.2* "$from"lib/libOpenImageDenoise_core.* \
            "$from"lib/libOpenImageDenoise_device_cpu.* "$from"lib/libtbb.so.12* "$work/oidn/lib/"
        ;;
esac
cp "$from"doc/LICENSE.txt "$from"doc/third-party-programs.txt \
    "$from"doc/third-party-programs-oneTBB.txt "$work/oidn/"
echo "$file" >"$work/oidn/version"

rm -rf target/oidn
mv "$work/oidn" target/oidn
echo "Open Image Denoise $version is in target/oidn"
