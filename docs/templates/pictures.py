"""Makes the pictures of the project templates for the New Project window, in assets/templates.

    cargo build --release
    python3 docs/templates/pictures.py [--samples 100] [empty] [architecture] [third-person] [first-person]

Maximus path traces them, and Blender's denoiser takes out what noise is left. In the two game pictures the people
and drones stand where they could be while somebody plays. The pistol is where it is held, and the dot that
shows where it hits is left out. Nothing else is different from the templates.
"""

import argparse
import json
import subprocess
from pathlib import Path

import bpy

ROOT = Path(__file__).resolve().parents[2]
HERE = ROOT / "assets" / "templates"
WORK = ROOT / "target" / "templates" / "pictures"
WIDE, HIGH = 960, 600


def pose(person, move, frame):
    """Saves a person in the middle of an animation as a model that doesn't move."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(HERE / "files" / f"{person}.glb"))
    rig = next(thing for thing in bpy.data.objects if thing.type == "ARMATURE")
    body = next(thing for thing in bpy.data.objects if thing.type == "MESH" and thing.parent == rig)
    for track in rig.animation_data.nla_tracks:
        track.mute = True
    action = next(action for action in bpy.data.actions if action.name.startswith(move))
    rig.animation_data.action, rig.animation_data.action_slot = action, action.slots[0]
    bpy.context.scene.frame_set(frame)
    still = bpy.data.meshes.new_from_object(body.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    still.transform(body.matrix_world)
    for thing in list(bpy.data.objects):
        bpy.data.objects.remove(thing)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new(person, still))
    file = WORK / f"{person}-{move}-{frame}.glb"
    bpy.ops.export_scene.gltf(filepath=str(file), export_format="GLB", export_animations=False)
    return file


def find(scene, name):
    return next(thing for thing in scene["objects"] if thing["name"] == name)


def still(scene, thing, file, **own):
    """Shows something else in place of a person, or adds it."""
    thing.clear()
    thing.update(shape="model", model=str(file), body="none", **own)
    if not any(one["file"] == str(file) for one in scene["files"]):
        scene["files"].append(dict(id=900 + len(scene["files"]), kind="model", name=Path(file).name, file=str(file)))


def drone(scene, at, turn, tilt=0.0, size=1.0):
    thing = {}
    still(scene, thing, HERE / "files" / "drone.glb", name="Drone", position=at, rotation=[tilt, turn, 0.0], scale=[size] * 3)
    scene["objects"].append(thing)


def third_person(scene):
    still(scene, find(scene, "Player"), pose("soldier", "Run", 20), name="Player", position=[0.15, 0.96, 3.7], rotation=[0.0, 172.0, 0.0])
    still(scene, find(scene, "Guard"), pose("guard", "Walk", 9), name="Guard", position=[1.6, 0.95, -6.0], rotation=[0.0, -35.0, 0.0])
    drone(scene, [3.0, 2.9, -4.2], 150.0, -8.0)
    scene["view"] = {"from": [0.95, 1.75, 6.4], "to": [0.5, 1.25, 0.0]}


def first_person(scene):
    scene["objects"] = [thing for thing in scene["objects"] if thing["name"] not in ("Player", "Aim Dot")]
    drone(scene, [-0.75, 2.0, 5.9], 168.0, -6.0)
    drone(scene, [1.5, 2.75, 2.6], 190.0, 5.0)
    drone(scene, [-3.2, 3.2, -3.0], 160.0, 0.0, 1.6)
    find(scene, "Weapon")["position"] = [0.15, 1.5, 8.62]


def empty():
    """The scene that `Document::default` in src/document.rs makes."""
    thing = lambda name, shape, **own: dict(name=name, shape=shape, **own)
    return dict(version=17, name="Scene", files=[], images=[], reusables=[], view={"from": [3.1, 2.1, 3.6], "to": [-0.1, 0.45, 0.0]}, objects=[
        thing("Ground", "plane", scale=[40, 1, 40], color=[0.24] * 3, roughness=0.9),
        thing("Cube", "cube", position=[0, 0.5, 0], scale=[1, 1, 1]),
        thing("Lamp", "lamp", position=[-1.6, 1.6, 1.0], scale=[0.1] * 3, color=[1.0, 0.8, 0.55], power=2.0),
        thing("Sun", "sun", position=[-3, 3, 0], rotation=[-45.0, 40.0, 0.0], color=[1.0] * 3, power=0.45),
        thing("Sky", "sky", sky=dict(source="color", zenith=[0.1, 0.103, 0.108], horizon=[0.13, 0.133, 0.138])),
    ])


CHANGES = {"empty": lambda scene: None, "architecture": lambda scene: None, "third-person": third_person, "first-person": first_person}


def clean(noisy, out):
    """Denoises in Blender's compositor."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    tree = bpy.data.node_groups.new("Clean", "CompositorNodeTree")
    scene.compositing_node_group = tree
    tree.interface.new_socket("Image", in_out="OUTPUT", socket_type="NodeSocketColor")
    source, denoise, end = (tree.nodes.new(kind) for kind in ("CompositorNodeImage", "CompositorNodeDenoise", "NodeGroupOutput"))
    source.image = bpy.data.images.load(str(noisy))
    source.image.colorspace_settings.name = "sRGB"
    denoise.inputs["HDR"].default_value = False
    tree.links.new(source.outputs["Image"], denoise.inputs["Image"])
    tree.links.new(denoise.outputs["Image"], end.inputs[0])
    scene.render.resolution_x, scene.render.resolution_y = source.image.size
    scene.view_settings.view_transform = "Standard"
    scene.render.image_settings.file_format = "JPEG"
    scene.render.image_settings.quality = 88
    scene.render.filepath = str(out)
    scene.camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(scene.camera)
    bpy.ops.render.render(write_still=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("names", nargs="*", default=list(CHANGES))
    parser.add_argument("--samples", type=int, default=200)
    parser.add_argument("--size", default=f"{WIDE}x{HIGH}")
    parser.add_argument("--out", type=Path, default=HERE)
    given = parser.parse_args()
    WORK.mkdir(parents=True, exist_ok=True)
    for name in given.names:
        scene = empty() if name == "empty" else json.loads((HERE / f"{name}.json").read_text())
        for key in ("files", "images"):
            for one in scene[key]:
                one["file"] = str(HERE / one["file"])
        for thing in scene["objects"] + [one["object"] for one in scene["reusables"]]:
            if "model" in thing:
                thing["model"] = str(HERE / thing["model"])
            if "file" in thing.get("sky", {}):
                thing["sky"]["file"] = str(HERE / thing["sky"]["file"])
        CHANGES[name](scene)
        file = WORK / f"{name}-picture.json"
        file.write_text(json.dumps(scene))
        subprocess.run([str(ROOT / "target" / "release" / "maximus"), "--reference", "--open", str(file), "--size",
                        given.size, "--samples", str(given.samples)], check=True, cwd=ROOT)
        clean(ROOT / "target" / "reference" / f"{name}-picture.png", given.out / f"{name}.jpg")


main()
