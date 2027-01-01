#!/bin/sh
# Fetches what lets the processor follow paths of light, into target/cpu-renderer: lavapipe for a
# Mac, and Microsoft's shader compiler for Windows. Linux has lavapipe as a package. Maximus also
# works without it, but on Windows, graphics cards without Vulkan then can't trace rays. Give a Rust
# target to get the files for another computer:
#   ./get-cpu-renderer.sh x86_64-pc-windows-msvc
# The files for a Mac can only be prepared on a Mac.
set -eu
cd "$(dirname "$0")"

target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
    aarch64-apple-darwin) version="mesa 26.3.3_1, llvm 23.1.8" ;;
    x86_64-pc-windows-msvc) version="dxc 1.9.2609.5" ;;
    *)
        echo "$target needs nothing from here. On Linux, install lavapipe:" >&2
        echo "it is often in the package mesa-vulkan-drivers." >&2
        exit 1
        ;;
esac
if [ "$(cat target/cpu-renderer/version 2>/dev/null)" = "$version" ]; then
    echo "target/cpu-renderer is up to date"
    exit
fi

mkdir -p target
work=$(mktemp -d target/cpu-renderer.XXXXXX)
trap 'rm -rf "$work"' EXIT
new=$work/cpu-renderer
mkdir -p "$new/lib"

# fetch FILE SHA256 URL [curl options]: stops if it is not the expected file.
fetch() {
    file=$work/$1 sum=$2 url=$3
    shift 3
    curl -sSfL --retry 3 -o "$file" "$@" "$url"
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum "$file")
    else
        actual=$(shasum -a 256 "$file")
    fi
    # Some versions of sha256sum put a backslash in front.
    actual=$(echo "$actual" | tr -d '\\' | cut -d ' ' -f 1)
    [ "$actual" = "$sum" ] || { echo "$url is not the expected file" >&2; exit 1; }
}

# bottle NAME SHA256: a package that Homebrew built for macOS 15.
bottle() {
    token=$(curl -sSfL --retry 3 "https://ghcr.io/token?service=ghcr.io&scope=repository:homebrew/core/$1:pull" |
        sed 's/.*"token":"\([^"]*\)".*/\1/')
    fetch "$1.tar.gz" "$2" "https://ghcr.io/v2/homebrew/core/$1/blobs/sha256:$2" \
        -H "Authorization: Bearer $token"
    tar xzf "$work/$1.tar.gz" -C "$work/bottles"
    rm "$work/$1.tar.gz"
}

mac() {
    mkdir "$work/bottles"
    bottle mesa d9a8853afc1ce99da55c5f6be9e98da64186eec9b6260b30b0c46b33aeaa4658
    bottle llvm a5ff1288cd2bcfbc23d809ff2622aaf34f4ed73fbf9f9d433d128cc50732a164
    bottle spirv-tools 0e75973d0d4c58585e857ebd2038889a65e09719eaef4a0e18e6a7ceb79728a1
    bottle zstd 7c49194de54641895c5c965446472552d4619e30170eb8fd9d10eef223919730
    bottle z3 9d81b4530fdd9a5c98cd0874f992f960fecc1408c2f367784b6ac513706d2326
    # It could also draw to a window of X11, so it doesn't load without these.
    bottle libxcb cce8d9e12c3f0b2fdbffbb3f7ba02f7e25cf3fa495b3e759d34a6264599543b3
    bottle libx11 fdc6503c67fb5814bf7de665629b8dbda0807eda7b07d3c2668807768b4ae103
    bottle libxau e8a5fedbd9e5c49f10006171decc5b1e56c48fbd4267e7668f813e47c0da984f
    bottle libxdmcp b09a915dae5b45371a86f20a4ccce13c16c7a8eadc843b665e91bc5b2d2143ce
    bottle xcb-util-keysyms bf1324e90b7abdb41f7a6dfa41ce477627ad5d069a09dcfeb51491c5a559b274
    # Copies the driver, then what it needs, and so on. All of them look for each other in their folder.
    todo=libvulkan_lvp.dylib
    while [ -n "$todo" ]; do
        next=
        for name in $todo; do
            [ -e "$new/lib/$name" ] && continue
            found=$(find "$work/bottles" -name "$name" | head -n 1)
            [ -n "$found" ] || { echo "$name is in none of the packages" >&2; exit 1; }
            cp -L "$found" "$new/lib/$name"
            chmod u+w "$new/lib/$name"
            install_name_tool -id "@rpath/$name" "$new/lib/$name" 2>/dev/null
            for needed in $(otool -L "$new/lib/$name" | tail -n +2 | awk '{print $1}'); do
                case "$needed" in
                    /usr/lib/* | /System/* | "@rpath/$name") continue ;;
                esac
                install_name_tool -change "$needed" "@loader_path/$(basename "$needed")" \
                    "$new/lib/$name" 2>/dev/null
                next="$next $(basename "$needed")"
            done
        done
        todo=$next
    done
    strip -x "$new"/lib/*.dylib 2>/dev/null
    codesign --force --sign - "$new"/lib/*.dylib
    for folder in "$work/bottles"/*; do
        name=$(basename "$folder")
        for file in "$folder"/*/LICENSE* "$folder"/*/license.rst "$folder"/*/COPYING; do
            [ -f "$file" ] && cp "$file" "$new/$name-$(basename "$file")"
        done
        ls "$new/$name"-* >/dev/null # Its license has to be there.
    done
}

windows() {
    fetch dxc.zip 73cfa082245918c2cc1ec6740250eb7377e83a757b3b3a3e16e0d71535bfbfc3 \
        https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.dxc/1.9.2609.5/microsoft.direct3d.dxc.1.9.2609.5.nupkg
    mkdir "$work/dxc"
    # Git Bash comes without unzip, but the tar of Windows opens zip files too.
    if command -v unzip >/dev/null; then
        unzip -q "$work/dxc.zip" -d "$work/dxc"
    else
        "$(cygpath "$SYSTEMROOT")/System32/tar.exe" xf "$work/dxc.zip" -C "$work/dxc"
    fi
    # The rest is under a license of Microsoft's own, and not needed.
    cp "$work/dxc/build/native/bin/x64/dxcompiler.dll" "$new/lib/"
    cp "$work/dxc/LICENCE-MIT.txt" "$work/dxc/LICENSE-LLVM.txt" "$new/"
}

case "$target" in
    *darwin) mac ;;
    *) windows ;;
esac
echo "$version" >"$new/version"
rm -rf target/cpu-renderer
mv "$new" target/cpu-renderer
echo "$version is in target/cpu-renderer"
