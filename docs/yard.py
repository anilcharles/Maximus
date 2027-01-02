"""Makes target/yard/Old Yard.json, Yard by Night.json and Yard in the Rain.json, which the website shows for models,
physics, animation, sound, cameras, fire and rain.

A yard in front of an old brick wall, with crates that fall when it plays, a fire and a few sounds. The models,
the surfaces and the sky are from https://polyhaven.com, which are CC0. The sounds are made here. Needs Pillow.

    python3 docs/yard.py
    cargo run --release -- --open "target/yard/Old Yard.json"
"""

import json
import math
import random
import struct
import wave
from pathlib import Path

import forest

OUT = Path(__file__).resolve().parent.parent / "target" / "yard"
MODELS = ["wooden_crate_02", "wine_barrel_01", "stone_fire_pit", "wooden_lantern_01", "large_castle_door",
          "street_lamp_01", "wooden_picnic_table", "treasure_chest", "hand_truck", "wooden_bucket_01",
          "vintage_radio_transceiver", "dry_branches_medium_01", "potted_plant_02", "ladder_sectioned_01", "wooden_axe"]
SKY = "rural_evening_road"


def models(names):
    """Downloads models, and makes one piece of each."""
    forest.OUT = OUT
    for name in names:
        forest.model(name, None)
        path = OUT / name / f"{name}.gltf"
        gltf = json.loads(path.read_text())
        nodes = gltf["scenes"][gltf.get("scene", 0)]["nodes"]
        gltf["nodes"].append({"name": name, "children": list(nodes)})
        nodes[:] = [len(gltf["nodes"]) - 1]
        path.write_text(json.dumps(gltf))


def boxes(name, texture, width, tint, sides):
    """A model of boxes, each from one corner to another, with an image that is `width` meters wide."""
    folder = OUT / name
    files = json.loads(forest.get(f"https://api.polyhaven.com/files/{texture}"))
    kinds = ["Diffuse", "nor_gl", "arm"]
    for kind in kinds:
        forest.download(files[kind]["4k"]["jpg"], folder / f"{kind}.jpg")
    points, normals, uvs, indices = [], [], [], []
    for low, high in sides:
        for axis in range(3):
            across, up = (axis + 1) % 3, (axis + 2) % 3
            for side in (0, 1):
                first = len(points) // 3
                for a, b in [(0, 0), (1, 0), (1, 1), (0, 1)]:
                    point = [0, 0, 0]
                    point[axis] = (low, high)[side][axis]
                    point[across], point[up] = (low, high)[a][across], (low, high)[b][up]
                    points += point
                    normals += [(2 * side - 1) * (i == axis) for i in range(3)]
                    flat = {0: (point[2], -point[1]), 1: (point[0], point[2]), 2: (point[0], -point[1])}[axis]
                    uvs += [value / width for value in flat]
                turn = [0, 1, 2, 0, 2, 3] if side else [0, 2, 1, 0, 3, 2]
                indices += [first + i for i in turn]
    data, views, accessors = b"", [], []
    count = len(points) // 3
    for values, code, kind, number, size in [
        (points, "f", "VEC3", 5126, count), (normals, "f", "VEC3", 5126, count), (uvs, "f", "VEC2", 5126, count),
        (indices, "I", "SCALAR", 5125, len(indices)),
    ]:
        packed = struct.pack(f"<{len(values)}{code}", *values)
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(packed)})
        accessors.append({"bufferView": len(accessors), "componentType": number, "count": size, "type": kind})
        data += packed
    accessors[0].update(min=[min(points[i::3]) for i in range(3)], max=[max(points[i::3]) for i in range(3)])
    (folder / f"{name}.bin").write_bytes(data)
    (folder / f"{name}.gltf").write_text(json.dumps({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"name": name, "mesh": 0}],
        "meshes": [{"primitives": [{"material": 0, "indices": 3,
                                    "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}}]}],
        "materials": [{"normalTexture": {"index": 1}, "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2},
            "baseColorFactor": [*tint, 1]}}],
        "textures": [{"source": i} for i in range(3)], "images": [{"uri": f"{kind}.jpg"} for kind in kinds],
        "buffers": [{"uri": f"{name}.bin", "byteLength": len(data)}], "bufferViews": views, "accessors": accessors,
    }))


def sound(name, seconds, make):
    """Saves what `make` gives for each time as a sound."""
    (OUT / "sounds").mkdir(exist_ok=True)
    with wave.open(str(OUT / "sounds" / f"{name}.wav"), "wb") as file:
        file.setparams((1, 2, 22050, 0, "NONE", ""))
        samples = (max(-1, min(1, make(i / 22050))) for i in range(int(seconds * 22050)))
        file.writeframes(b"".join(struct.pack("<h", int(sample * 32000)) for sample in samples))


def sounds():
    chance = random.Random(5)
    state = {"low": 0.0, "pop": 0.0}

    def rush(speed):
        state["low"] += speed * (chance.uniform(-1, 1) - state["low"])
        return state["low"]

    def fire(_):
        state["pop"] = 0.9 if chance.random() < 0.0006 else state["pop"] * 0.985
        return 0.8 * rush(0.06) + state["pop"] * chance.uniform(-1, 1)

    sound("Fire", 6, fire)
    sound("Wind", 8, lambda t: 2.4 * rush(0.02) * (0.6 + 0.4 * math.sin(t * math.tau / 8)))
    notes = [220, 261.6, 329.6, 392, 329.6, 261.6, 246.9, 196]
    sound("Evening Theme", 8, lambda t: 0.3 * math.exp(-(t % 1) * 2) * (
        math.sin(math.tau * notes[int(t)] * t) + 0.4 * math.sin(math.tau * notes[int(t)] * 2 * t)))
    sound("Lamp Hum", 3, lambda t: 0.2 * sum(math.sin(math.tau * 50 * k * t) / k for k in (1, 2, 4)))
    for i in range(3):
        pitch = 130 + 25 * i
        sound(f"Wood {i + 1}", 0.5, lambda t, pitch=pitch: math.exp(-t * 18) * (
            0.7 * math.sin(math.tau * pitch * t) + 0.5 * chance.uniform(-1, 1) * math.exp(-t * 40)))
    return [{"id": i + 1, "name": name, "file": f"sounds/{name}.wav", "repeats": i < 4, "group": group}
            for i, (name, group) in enumerate([
                ("Fire", 3), ("Wind", 3), ("Evening Theme", 1), ("Lamp Hum", 3), ("Wood 1", 4), ("Wood 2", 4), ("Wood 3", 4)])]


def cue():
    """One of three knocks by chance, each a bit different, and a creak behind it now and then."""
    def node(number, kind, at, inputs=(), **more):
        return {"id": number, "kind": kind, "at": at, "inputs": [{"from": a, "value": b} for a, b in inputs], **more}

    return {"nodes": [
        node(1, "output", [1080, 120], [(8, 1)], volume=1, pitch=1),
        node(2, "sound", [40, 40], sound=5), node(3, "sound", [40, 160], sound=6), node(4, "sound", [40, 280], sound=7),
        node(5, "random", [280, 80], [(2, 1), (3, 1), (4, 0.5)], no_repeat=True),
        node(6, "vary", [520, 80], [(5, 1)], volume=3, pitch=0.12),
        node(7, "delay", [520, 280], [(4, 1)], **{"from": 0.05, "to": 0.2}),
        node(8, "mix", [800, 120], [(6, 1), (7, 0.35)]),
        node(9, "comment", [20, 0], size=[440, 410], label="Knocks on wood"),
    ]}


def turned(x, y, z, turn):
    """The point after a turn around x, y and z, in degrees, as the scene does it."""
    a, b, c = (math.radians(value) for value in turn)
    x, y = x * math.cos(c) - y * math.sin(c), x * math.sin(c) + y * math.cos(c)
    y, z = y * math.cos(a) - z * math.sin(a), y * math.sin(a) + z * math.cos(a)
    return x * math.cos(b) + z * math.sin(b), y, -x * math.sin(b) + z * math.cos(b)


def main():
    models(MODELS)
    boxes("ground", "cobblestone_floor_08", 2.2, [0.5, 0.47, 0.44], [([-25, -0.3, -12], [25, 0, 25])])
    boxes("wall", "castle_brick_07", 2.6, [0.9, 0.86, 0.82], [
        ([-9, 0, -4.6], [-1.0, 4.6, -4.0]), ([0.94, 0, -4.6], [16, 4.6, -4.0]), ([-1.0, 2.9, -4.6], [0.94, 4.6, -4.0]),
        ([-9, 0, -4.0], [-8.4, 4.6, 12]), ([-1.0, 0, -4.6], [0.94, 2.9, -4.45])])
    boxes("top", "castle_wall_slates", 1.5, [0.75, 0.72, 0.7], [
        ([-9.15, 4.6, -4.75], [16.1, 4.76, -3.85]), ([-9.15, 4.6, -3.85], [-8.25, 4.76, 12.1])])
    files = json.loads(forest.get(f"https://api.polyhaven.com/files/{SKY}"))
    forest.download(files["hdri"]["4k"]["hdr"], OUT / "sky.hdr")

    objects = [
        {"name": "Sun", "shape": "sun", "rotation": [-21, 52, 0], "color": [1, 0.66, 0.36], "power": 6},
        {"name": "Sky", "shape": "sky", "sky": {"source": "hdri", "file": "sky.hdr", "turn": 120, "strength": 0.75}},
    ]

    def put(name, file, place, turn=0, scale=1, **more):
        turn = turn if isinstance(turn, list) else [0, turn, 0]
        objects.append({"name": name, "shape": "model", "model": f"{file}/{file}.gltf", "position": place,
                        "rotation": turn, "scale": [scale] * 3, "body": "fixed", **more})

    put("Ground", "ground", [0, 0, 0], folder="Yard")
    put("Wall", "wall", [0, 0, 0], folder="Yard")
    put("Top of the Wall", "top", [0, 0, 0], folder="Yard")
    put("Gate", "large_castle_door", [0, 0, -4.15], folder="Yard")
    put("Street Lamp", "street_lamp_01", [-3.1, 0, -3.3], 8, folder="Yard")
    put("Table", "wooden_picnic_table", [-5.4, 0, -1.6], 80, folder="Yard")
    put("Radio", "vintage_radio_transceiver", [-5.0, 0.755, -1.5], 25, folder="Yard")
    put("Treasure Chest", "treasure_chest", [2.0, 0, -3.3], -12, folder="Yard")
    put("Hand Truck", "hand_truck", [6.2, 0, -3.2], -20, folder="Yard")
    put("Ladder", "ladder_sectioned_01", [-1.75, 0.02, -3.62], [-10, 0, 0], folder="Yard")
    put("Plant", "potted_plant_02", [1.45, 0, -3.55], 30, 1.1, folder="Yard")
    put("Bucket", "wooden_bucket_01", [-0.6, 0, 1.4], 40, folder="Yard")
    put("Axe", "wooden_axe", [-2.85, 0.22, 0.55], [90, 20, 0], folder="Yard")
    put("Fire Pit", "stone_fire_pit", [-2.0, 0.1, 0.4], 15, folder="Fire")
    for i in range(3):
        put(f"Branches {i + 1}", "dry_branches_medium_01", [-2.0, 0.18 + 0.06 * i, 0.4], 62 * i, 0.5, folder="Fire")
    put("Lantern", "wooden_lantern_01", [-5.5, 0.755, -1.9], 60, folder="Yard")

    # A stack of crates that is about to fall, and barrels.
    def loose(name, file, middle, half, turn, mass):
        x, y, z = turned(0, half, 0, turn)
        put(name, file, [round(a - b, 3) for a, b in zip(middle, (x, y, z))], turn,
            body="moving", mass=mass, bounce=0.15, folder="Crates")

    for i, (x, y, z, turn) in enumerate([
        (3.6, 0.225, -2.9, [0, 84, 0]), (4.9, 0.225, -2.95, [0, 95, 0]), (4.2, 0.68, -2.9, [0, 88, 0]),
        (3.9, 1.5, -2.5, [18, 70, 8]), (4.6, 2.3, -2.2, [-24, 120, 20]), (3.4, 2.9, -2.0, [35, 40, -25]),
        (4.9, 3.5, -2.5, [-10, 160, 40]),
    ]):
        loose(f"Crate {i + 1}", "wooden_crate_02", (x, y, z), 0.22, turn, 14)
    for i, (x, y, z, turn) in enumerate([
        (5.9, 0.435, -2.6, [0, 20, 0]), (6.6, 0.435, -2.1, [0, 75, 0]), (2.6, 1.9, -1.6, [64, 30, 0]),
        (5.6, 2.1, -1.9, [-40, 80, 30]),
    ]):
        loose(f"Barrel {i + 1}", "wine_barrel_01", (x, y, z), 0.435, turn, 30)

    attached = {"starts": True}
    objects += [
        {"name": "Smoke", "shape": "smoke", "position": [-2.0, 0.55, 0.4], "scale": [0.5, 0.3, 0.5],
         "color": [0.55, 0.53, 0.5], "power": 0.3, "reach": 2.6, "sway": 0.4, "folder": "Fire"},
        {"name": "Sparks", "shape": "sparks", "position": [-2.0, 0.3, 0.4], "scale": [0.5, 0.2, 0.5],
         "color": [1, 0.45, 0.12], "power": 0.6, "reach": 1.3, "folder": "Fire",
         "particles": {"weight": 0.35, "drag": 0.8, "swirl": 0.3, "on_hit": "bounce", "lifetime": 1.5},
         "sound": {"sound": 1, **attached}},
        {"name": "Flames", "shape": "fire", "position": [-2.0, 0.32, 0.4], "scale": [0.45, 0.1, 0.45],
         "color": [1, 0.28, 0.04], "power": 1, "reach": 0.9, "sway": 0.3, "folder": "Fire",
         # Firelight does that.
         "particles": {"spread": 0.1, "drag": 1.5, "swirl": 0.15, "light": 0}},
        {"name": "Firelight", "shape": "lamp", "position": [-2.0, 0.45, 0.4], "scale": [0.03] * 3,
         "color": [1, 0.45, 0.14], "power": 12, "reach": 9, "folder": "Fire"},
        {"name": "Wind", "shape": "sound", "position": [0, 3, 0], "folder": "Sounds",
         "sound": {"sound": 2, "everywhere": True, **attached}},
        {"name": "Theme", "shape": "sound", "position": [-5, 1, -1.5], "folder": "Sounds",
         "sound": {"sound": 3, **attached}},
        {"name": "Lamp Hum", "shape": "sound", "position": [-3.1, 3.5, -3.3], "folder": "Sounds",
         "sound": {"sound": 4, **attached}},
        {"name": "Camera", "shape": "camera", "position": [5.5, 1.9, 4.2], "rotation": [-6, 32, 0]},
    ]
    # An animation in which two of them come down.
    def keys(name, moves):
        thing = next(thing for thing in objects if thing["name"] == name)
        thing["tracks"] = [{"clip": 1, "property": kind, "keys": [
            {"time": time, "value": value, "easing": "smooth"} for time, value in values]} for kind, values in moves]

    keys("Crate 4", [
        ("location", [(0, [3.9, 4.2, -2.4]), (0.7, [3.9, 1.6, -2.4]), (1.0, [4.0, 1.2, -2.3]), (1.5, [3.0, 0.3, -0.9]), (2.2, [2.8, 0, -0.5])]),
        ("rotation", [(0, [60, 40, 30]), (0.7, [30, 60, 15]), (1.5, [-8, 75, 6]), (2.2, [0, 78, 0])])])
    keys("Barrel 3", [
        ("location", [(0, [2.4, 3.6, -1.6]), (0.9, [2.2, 1.3, -1.2]), (1.3, [2.1, 0.37, -0.9]), (2.6, [0.4, 0.37, 0.3])]),
        ("rotation", [(0, [20, 30, 0]), (0.9, [70, 40, 0]), (1.3, [90, 50, 0]), (2.6, [90, 50, 200])])])
    keys("Firelight", [
        ("power", [(0, [12, 0, 0]), (0.4, [8, 0, 0]), (0.8, [14, 0, 0]), (1.3, [9, 0, 0]), (1.9, [15, 0, 0]), (2.6, [12, 0, 0])])])
    groups = [("Master", 0, 0), ("Music", 0, -8), ("Voices", 0, 0), ("Ambience", 0, -4), ("Effects", 0, -2),
              ("Footsteps", 4, -6)]
    scene = {
        "version": 10, "name": "Old Yard", "view": {"from": [1.3, 1.45, 4.6], "to": [1.15, 1.5, -3]},
        "world": {"fog": 0.002, "exposure": 1.0, "film_tone": True, "contrast": 1.08, "bloom": 0.15},
        "objects": objects,
        "sounds": sounds() + [{"id": 8, "name": "Crate Hit", "cue": cue(), "group": 4}],
        "object_folders": ["Yard", "Crates", "Fire", "Sounds"],
        "clips": [{"id": 1, "name": "Crates Fall", "length": 3, "repeats": False, "in_game": False}],
        "mixer": {"groups": [{"id": i, "name": name, "inside": inside, "volume": volume}
                             for i, (name, inside, volume) in enumerate(groups)], "last": len(groups) - 1},
    }
    (OUT / "Old Yard.json").write_text(json.dumps(scene, indent=1) + "\n")

    print(len(objects), "objects in", OUT / "Old Yard.json")

    # The same yard by night, without the smoke, seen from beside the fire.
    for thing in objects:
        if thing["name"] == "Sun":
            thing.update(power=0.12, color=[0.55, 0.7, 1], rotation=[-35, 48, 0])
        elif thing["name"] == "Sky":
            thing["sky"]["strength"] = 0.035
        elif thing["name"] == "Flames":
            # Here the fire itself lights the yard, with no lamp in it.
            thing.update(power=0.8, color=[1, 0.2, 0.02])
            thing["particles"]["light"] = 12
    objects[:] = [thing for thing in objects if thing["name"] not in ("Smoke", "Camera", "Bucket", "Firelight")]
    objects.append({"name": "Street Light", "shape": "lamp", "position": [-3.1, 3.0, -2.85], "scale": [0.02] * 3,
                    "color": [1, 0.7, 0.38], "power": 8, "reach": 12})
    scene["name"] = "Yard by Night"
    scene["world"].update(exposure=1.3, bloom=0.35)
    scene["view"] = {"from": [0.3, 1.15, 3.4], "to": [-2.9, 1.2, -1.6]}
    (OUT / "Yard by Night.json").write_text(json.dumps(scene, indent=1) + "\n")
    print(len(objects), "objects in", OUT / "Yard by Night.json")

    # And in the rain, which has put out the fire.
    objects[:] = [thing for thing in objects if thing["name"] not in ("Flames", "Sparks", "Firelight")]
    objects.append({"name": "Rain", "shape": "rain", "position": [0, 5, 0], "scale": [24, 12, 24],
                    "color": [0.75, 0.8, 0.85], "power": 1.5, "sway": 1,
                    "particles": {"weight": 1, "drag": 1.2, "on_hit": "vanish", "around_camera": True}})
    for thing in objects:
        if thing["name"] == "Street Light":
            thing.update(power=30)
    scene["name"] = "Yard in the Rain"
    scene["world"].update(exposure=1.8, wind=2.5, wind_direction=80)
    (OUT / "Yard in the Rain.json").write_text(json.dumps(scene, indent=1) + "\n")
    print(len(objects), "objects in", OUT / "Yard in the Rain.json")


if __name__ == "__main__":
    main()
