#!/bin/sh
# Makes the files of the website's Assets page from the V8 demo: every level of detail in every file
# format, and what the 3D viewer loads. They go to a GitHub release, not into the repository.
#
#   python3 -m pip install bpy pillow
#   (cd site/models && npm ci)
#   site/models/build.sh assets-1
#
# Then upload target/models/out/* to a release with that tag, marked as a pre-release so that nobody
# takes it for a version of the app, and commit site/src/models.json. Use a new tag every time.
# Then bake the viewer's soft shadows again, and commit them too: see shade.mjs.
set -eu
: "${1:?Give the tag of the new release, such as assets-2}"
here=$(cd "$(dirname "$0")" && pwd)
work=$here/../../target/models
v8=$work/v8
mkdir -p "$v8" "$work/web"
[ -f "$v8/v8.json" ] || curl -fsSL https://github.com/anilcharles/Maximus/releases/download/demo-v8-1/maximus-demo-v8.tar.gz | tar xz -C "$v8"
[ -f "$work/web/studio.hdr" ] || curl -fsSL -o "$work/web/studio.hdr" https://dl.polyhaven.org/file/ph-assets/HDRIs/hdr/1k/studio_small_08_1k.hdr
python3 "$here/blender.py" source "$work" "$v8"
for model in $(node -p "Object.keys(require('$here/models.json')).join(' ')"); do
  node "$here/lods.mjs" "$work" "$model"
  python3 "$here/blender.py" export "$work" "$model"
done
node "$here/publish.mjs" "$work" "$1"
