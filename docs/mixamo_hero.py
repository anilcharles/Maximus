"""Builds the shooter's character from your own Mixamo downloads, one mesh for each pose, as
target/shooter/hero/hero.gltf. docs/shooter_game.py runs it, and falls back to docs/hero.py when a
file or Blender is missing.

Put these in ~/Downloads/mixamo, or in the folder that MIXAMO names:
  - a character, downloaded as FBX (MIXAMO_CHARACTER names it, else the Vanguard one is taken)
  - the "Pistol/Handgun Locomotion Pack", unzipped
  - "Reloading.fbx" and "Death.fbx" (both optional)

Mixamo's files may be used in a game but not handed on, so neither they nor anything made from them
may be committed. Everything is written under target/.
"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

SOURCE = Path(os.environ.get("MIXAMO", Path.home() / "Downloads" / "mixamo"))
CHARACTER = os.environ.get("MIXAMO_CHARACTER", "Vanguard By T. Choonyung.fbx")
PACK = "Pistol_Handgun Locomotion Pack"
BLENDER = os.environ.get("BLENDER", "/Applications/Blender.app/Contents/MacOS/Blender")
# Where the hand is on the pistol, in the pistol model's own space.
GRIP = (-0.015, 0.005, 0.0)
# The name of a clip, its file, and how many poses are taken from it. Which of two strafes goes
# which way is read from the files.
CLIPS = [("idle", f"{PACK}/pistol idle.fbx", 12), ("walk", f"{PACK}/pistol walk.fbx", 24),
         ("back", f"{PACK}/pistol walk backward.fbx", 20), ("run", f"{PACK}/pistol run.fbx", 16),
         ("strafe_a", f"{PACK}/pistol strafe.fbx", 18),
         ("strafe_b", f"{PACK}/pistol strafe (2).fbx", 18),
         ("reload", "Reloading.fbx", 30), ("death", "Death.fbx", 30)]
OPTIONAL = {"reload", "death"}


def find(file):
    for path in [SOURCE / file, Path.home() / "Downloads" / file]:
        if path.exists():
            return path
    return None


def build(out):
    """What docs/shooter_game.py puts into level.json, or None with the reason printed."""
    missing = [file for name, file, _ in CLIPS if name not in OPTIONAL and not find(file)]
    if not find(CHARACTER):
        missing.insert(0, CHARACTER)
    blender = shutil.which(BLENDER)
    if missing or not blender:
        why = f"missing in {SOURCE}: {', '.join(missing)}" if missing else f"no Blender at {BLENDER}"
        print(f"The built-in character is used, because of this: {why}")
        return None
    folder = Path(out) / "hero"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    log = subprocess.run([blender, "-b", "--factory-startup", "--python-exit-code", "1", "-P",
                          __file__, "--", str(folder)], capture_output=True, text=True)
    if log.returncode or not (folder / "rig.json").exists():
        print(log.stdout[-4000:], log.stderr[-4000:])
        sys.exit("Blender could not build the character.")
    return json.loads((folder / "rig.json").read_text())


# --- From here on inside Blender.

LOWER = ("Hips", "UpLeg", "Leg", "Foot", "ToeBase", "Toe_End")


def bake(folder):
    import bpy
    from mathutils import Matrix, Vector

    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    bpy.ops.import_scene.fbx(filepath=str(find(CHARACTER)))
    rig = next(o for o in scene.objects if o.type == "ARMATURE")
    meshes = [o for o in scene.objects if o.type == "MESH"]
    bones = rig.pose.bones
    bone = {b.name.split(":")[-1]: b for b in bones}
    rig.animation_data_clear()

    def load(path):
        """Every pose of a clip: each bone's own turn and place."""
        before = set(bpy.data.objects)
        bpy.ops.import_scene.fbx(filepath=str(path))
        added = [o for o in bpy.data.objects if o not in before]
        other = next(o for o in added if o.type == "ARMATURE")
        action = other.animation_data.action
        first, last = action.frame_range
        poses = []
        for frame in range(int(first), int(last) + 1):
            scene.frame_set(frame)
            poses.append({b.name.split(":")[-1]: b.matrix_basis.copy() for b in other.pose.bones})
        hips = next(b for b in other.pose.bones if b.name.endswith("Hips"))
        places = []
        for frame in (first, last):
            scene.frame_set(int(frame))
            places.append(other.matrix_world @ hips.head)
        for o in added:
            bpy.data.objects.remove(o)
        return poses, places, (last - first) / scene.render.fps

    clips = {name: (load(find(file)), count) for name, file, count in CLIPS if find(file)}

    def apply(pose):
        for name, b in bone.items():
            b.matrix_basis = pose.get(name, Matrix())
        bpy.context.view_layer.update()

    def hand():
        wrist = rig.matrix_world @ bone["RightHand"].head
        finger = rig.matrix_world @ bone["RightHandMiddle1"].head
        turn = (rig.matrix_world @ bone["RightHand"].matrix).to_3x3().normalized()
        return wrist, finger, turn

    # Standing, the pistol is level and points where the character looks, which is -y here. From
    # that pose follows how it sits in the hand in all others.
    stand = clips["idle"][0][0][0]
    apply(stand)
    wrist, finger, turn = hand()
    level = Matrix(((0, 0, -1), (-1, 0, 0), (0, 1, 0)))
    sits = turn.inverted() @ level
    palm = turn.inverted() @ ((finger - wrist) * 0.8)
    centre = rig.matrix_world @ bone["Hips"].head
    up = Matrix(((1, 0, 0), (0, 0, 1), (0, -1, 0)))  # From Blender's z up to the engine's y up.

    frames, hands, table = [], [], {}
    for name, ((poses, places, seconds), count) in clips.items():
        start = len(frames)
        looped = name not in OPTIONAL
        travel = places[1] - places[0]
        for n in range(count):
            share = n / count if looped else n / (count - 1)
            pose = dict(poses[round(share * (len(poses) - 1))])
            if name == "reload":
                # Its legs walk; here the character stands while the arms reload.
                pose.update({k: v for k, v in stand.items() if k.endswith(LOWER)})
            apply(pose)
            # The character stays where it is: the game moves it. A fall keeps its own way.
            shift = Vector((0, 0, 0))
            if name not in ("death", "reload"):
                now = places[0] + travel * share
                shift = Vector((centre.x - now.x, centre.y - now.y, 0))
            elif name == "death":
                shift = Vector((centre.x - places[0].x, centre.y - places[0].y, 0))
            wrist, finger, turn = hand()
            gun = up @ turn @ sits
            at = up @ (wrist + turn @ palm + shift) - gun @ Vector(GRIP)
            matrix = Matrix.Translation(at) @ gun.to_4x4()
            hands.append([round(matrix[row][col], 5) for col in range(4) for row in range(4)])
            graph = bpy.context.evaluated_depsgraph_get()
            parts = []
            for source in meshes:
                shaped = source.evaluated_get(graph)
                mesh = bpy.data.meshes.new_from_object(shaped, depsgraph=graph)
                mesh.transform(Matrix.Translation(shift) @ source.matrix_world)
                part = bpy.data.objects.new("part", mesh)
                scene.collection.objects.link(part)
                parts.append(part)
            bpy.ops.object.select_all(action="DESELECT")
            for part in parts:
                part.select_set(True)
            bpy.context.view_layer.objects.active = parts[0]
            bpy.ops.object.join()
            parts[0].name = f"frame_{len(frames):03}"
            frames.append(parts[0])
        where = places[1] - places[0]
        table[name] = {"start": start, "count": count, "seconds": round(seconds, 3),
                       "stride": round(Vector((where.x, where.y)).length, 3), "side": where.x}
    # The character looks towards the engine's +z, so its left is +x.
    a, b = table.pop("strafe_a"), table.pop("strafe_b")
    table["left"], table["right"] = (a, b) if a["side"] > b["side"] else (b, a)
    for clip in table.values():
        del clip["side"]

    for source in meshes + [rig]:
        bpy.data.objects.remove(source)
    for material in bpy.data.materials:
        shader = material.node_tree.nodes.get("Principled BSDF")
        if not shader:
            continue
        for name, value in [("Metallic", 0.0), ("Roughness", 0.7), ("Alpha", 1.0),
                            ("Specular IOR Level", 0.3)]:
            socket = shader.inputs[name]
            for link in list(socket.links):
                material.node_tree.links.remove(link)
            socket.default_value = value
        if "visor" in material.name.lower():
            shader.inputs["Metallic"].default_value = 0.8
            shader.inputs["Roughness"].default_value = 0.2
    bpy.ops.export_scene.gltf(filepath=str(folder / "hero.gltf"), export_format="GLTF_SEPARATE",
                              export_animations=False, export_skins=False, export_yup=True)
    (folder / "rig.json").write_text(json.dumps({"clips": table, "hands": hands}))


if __name__ == "__main__" and "--" in sys.argv:
    bake(Path(sys.argv[sys.argv.index("--") + 1]))
