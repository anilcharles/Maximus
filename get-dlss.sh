#!/bin/sh
# Fetches NVIDIA's DLSS SDK into target/dlss, for building with `--features dlss` on Linux or Windows.
# By using it, you agree to NVIDIA's license, which is then in target/dlss/LICENSE.txt. It is no
# open-source license: never add these files to this repository, or to a release of Maximus.
set -eu
cd "$(dirname "$0")"

# The commits of DLSS v310.9.16, and of the Vulkan headers that it is built with. Git checks that
# what it gets is exactly that.
sdk=9981c6350dc58c0ce21f024fd65e31e851c31689
headers=b32b336a4e540ca06c830c48deee337b6f5bca20
case "$(uname -s)" in
    Linux) system=Linux_$(uname -m) ;;
    MINGW* | MSYS*) system=Windows_x86_64 ;;
    *)
        echo "DLSS only works on Linux and Windows, with a graphics card from NVIDIA." >&2
        exit 1
        ;;
esac

if [ "$(cat target/dlss/version 2>/dev/null)" = "$sdk $system" ]; then
    echo "target/dlss is up to date"
    exit
fi

# Gets some folders of one commit: fetch FOLDER REPOSITORY COMMIT PATTERN...
fetch() {
    folder=$1 repository=$2 commit=$3
    shift 3
    git init -q "$folder"
    git -C "$folder" remote add origin "https://github.com/$repository"
    git -C "$folder" config core.autocrlf false
    git -C "$folder" sparse-checkout set --no-cone "$@"
    git -C "$folder" fetch -q --depth 1 --filter=blob:none origin "$commit"
    git -C "$folder" checkout -q "$commit"
    rm -rf "$folder/.git"
}

mkdir -p target
work=$(mktemp -d target/dlss.XXXXXX)
trap 'rm -rf "$work"' EXIT
fetch "$work/dlss" NVIDIA/DLSS "$sdk" \
    /LICENSE.txt /include/ "/lib/$system/*.a" "/lib/$system/x64/" "/lib/$system/rel/"
fetch "$work/dlss/vulkan" KhronosGroup/Vulkan-Headers "$headers" /include/
echo "$sdk $system" >"$work/dlss/version"

rm -rf target/dlss
mv "$work/dlss" target/dlss
echo "DLSS is in target/dlss. Its license: target/dlss/LICENSE.txt"
