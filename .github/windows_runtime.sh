#!/bin/sh
# Puts Microsoft's Visual C++ runtime next to Open Image Denoise, which needs it and comes without it.
# Not every computer has it. Visual Studio brings the files that may be passed on.
set -eu
where="$(cygpath "$PROGRAMFILES (x86)")/Microsoft Visual Studio/Installer/vswhere.exe"
studio=$("$where" -latest -products '*' -property installationPath | tr -d '\r')
found=
for folder in "$(cygpath "$studio")"/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT; do
    [ -f "$folder/msvcp140.dll" ] && found=$folder
done
[ -n "$found" ] || { echo "Visual Studio has no runtime to pass on" >&2; exit 1; }
cp "$found/msvcp140.dll" "$found/vcruntime140.dll" "$found/vcruntime140_1.dll" target/oidn/lib/
echo "$found is in target/oidn/lib"
