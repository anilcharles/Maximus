"""Makes target/last_light/last_light.json, a realistic look for the level of the game Last Light.

The stones are made here. Their surfaces, the gate, lantern, fire pits and rocks come from
https://polyhaven.com, which are CC0.

    python3 docs/last_light.py level.json
    cargo run --release -- --reference --open target/last_light/last_light.json
"""

import json
import math
import random
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from forest import download, get  # noqa: E402
import forest  # noqa: E402

OUT = Path(__file__).resolve().parent.parent / "target" / "last_light"
forest.OUT = OUT
MODELS = ["large_iron_gate", "Lantern_01", "stone_fire_pit", "rock_moss_set_01", "rock_moss_set_02",
          "root_cluster_01", "tree_stump_02", "wine_barrel_01", "wooden_crate_02"]
WALL, GROUND, SIZE = "mossy_rock", "cobblestone_floor_04", "2k"


def surface(name):
    files = json.loads(get(f"https://api.polyhaven.com/files/{name}"))
    for kind in ["Diffuse", "nor_gl", "Rough"]:
        download(files[kind][SIZE]["jpg"], OUT / name / f"{kind}.jpg")


def write(name, texture, faces, tint):
    """Writes faces, each four corners with their texture coordinates, as a glTF model."""
    points, normals, uvs, indices = [], [], [], []
    for corners, coordinates in faces:
        a, b, c = corners[0], corners[1], corners[2]
        u = [b[i] - a[i] for i in range(3)]
        v = [c[i] - a[i] for i in range(3)]
        n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        length = math.hypot(*n) or 1
        first = len(points) // 3
        for corner, uv in zip(corners, coordinates):
            points += corner
            normals += [part / length for part in n]
            uvs += uv
        indices += [first, first + 1, first + 2, first, first + 2, first + 3]
    data, views, accessors = b"", [], []
    for values, code, kind, number in [(points, "f", "VEC3", 5126), (normals, "f", "VEC3", 5126),
                                       (uvs, "f", "VEC2", 5126), (indices, "I", "SCALAR", 5125)]:
        packed = struct.pack(f"<{len(values)}{code}", *values)
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(packed)})
        count = len(values) // {"VEC3": 3, "VEC2": 2, "SCALAR": 1}[kind]
        accessors.append({"bufferView": len(accessors), "componentType": number, "count": count, "type": kind})
        data += packed
    accessors[0].update(min=[min(points[i::3]) for i in range(3)], max=[max(points[i::3]) for i in range(3)])
    (OUT / f"{name}.bin").write_bytes(data)
    gltf = {
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"name": name, "mesh": 0}],
        "meshes": [{"primitives": [{"material": 0, "indices": 3,
                                    "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}}]}],
        "materials": [{"normalTexture": {"index": 1}, "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2},
            "metallicFactor": 0, "baseColorFactor": [*tint, 1]}}],
        "textures": [{"source": i} for i in range(3)],
        "images": [{"uri": f"{texture}/{kind}.jpg"} for kind in ["Diffuse", "nor_gl", "Rough"]],
        "buffers": [{"uri": f"{name}.bin", "byteLength": len(data)}],
        "bufferViews": views, "accessors": accessors,
    }
    (OUT / f"{name}.gltf").write_text(json.dumps(gltf))


def stone(chance, center, size):
    """A block with chamfered edges and uneven corners."""
    bevel = min(0.045, min(size) * 0.2)
    jitter = {(x, y, z): [chance.uniform(-0.025, 0.025) for _ in range(3)]
              for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)}
    shift = [chance.random(), chance.random()]

    def corner(signs, full):
        """The corner of the face across axis `full`."""
        return [center[i] + signs[i] * (size[i] / 2 - (0 if i == full else bevel))
                + jitter[tuple(signs)][i] for i in range(3)]

    def face(corners):
        middle = [sum(p[i] for p in corners) / 4 for i in range(3)]
        a, b, c = corners[0], corners[1], corners[2]
        u, v = [b[i] - a[i] for i in range(3)], [c[i] - a[i] for i in range(3)]
        n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        if sum(n[i] * (middle[i] - center[i]) for i in range(3)) < 0:
            corners = corners[::-1]
        axis = max(range(3), key=lambda i: abs(n[i]))
        s, t = [i for i in (0, 2, 1) if i != axis]
        return corners, [[p[s] / 1.6 + shift[0], -p[t] / 1.6 + shift[1]] for p in corners]

    faces = []
    for axis in range(3):
        a, b = [i for i in range(3) if i != axis]
        for side in (-1, 1):
            quad = []
            for p, q in [(-1, -1), (1, -1), (1, 1), (-1, 1)]:
                signs = [0, 0, 0]
                signs[axis], signs[a], signs[b] = side, p, q
                quad.append(corner(signs, axis))
            faces.append(face(quad))
    # The chamfer along each of the twelve edges.
    for along in range(3):
        a, b = [i for i in range(3) if i != along]
        for p in (-1, 1):
            for q in (-1, 1):
                ends = []
                for r in (-1, 1):
                    signs = [0, 0, 0]
                    signs[along], signs[a], signs[b] = r, p, q
                    ends.append((corner(signs, a), corner(signs, b)))
                faces.append(face([ends[0][0], ends[1][0], ends[1][1], ends[0][1]]))
    return faces


def wall(chance, x, z, wide, deep):
    """Courses of stones filling the box of a wall of the old level."""
    faces, y = [], 0.0
    long_x = wide >= deep
    length, thick = (wide, deep) if long_x else (deep, wide)
    for course in range(5):
        high = chance.uniform(0.4, 0.58)
        for side in (-1, 1):
            at = -length / 2
            while at < length / 2 - 0.05:
                run = min(chance.uniform(0.45, 1.1), length / 2 - at)
                depth = thick / 2 + chance.uniform(-0.07, 0.04)
                a, c = at + run / 2, side * (thick / 2 - depth / 2)
                if course < 4 or chance.random() < 0.6:
                    center = [x + (a if long_x else c), y + high / 2, z + (c if long_x else a)]
                    size = [run - 0.025, high - 0.02, depth] if long_x else [depth, high - 0.02, run - 0.025]
                    faces += stone(chance, center, size)
                at += run
        y += high
    return faces


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name in MODELS:
        forest.model(name, None)
    surface(WALL)
    surface(GROUND)
    level = json.loads(Path(sys.argv[1]).read_text())["objects"]
    chance = random.Random(7)
    faces = []
    for part in level:
        if part["name"].startswith("Wall"):
            faces += wall(chance, part["position"][0], part["position"][2], part["scale"][0], part["scale"][2])
    write("walls", WALL, faces, [0.8, 0.8, 0.8])
    floor = []
    for i in range(-21, 21, 3):
        for k in range(-18, 18, 3):
            corners = [[i, 0, k], [i, 0, k + 3], [i + 3, 0, k + 3], [i + 3, 0, k]]
            floor.append((corners, [[p[0] / 2.5, p[2] / 2.5] for p in corners]))
    write("floor", GROUND, floor, [0.7, 0.7, 0.7])

    objects = [{"name": "Walls", "shape": "model", "model": "walls.gltf"},
               {"name": "Floor", "shape": "model", "model": "floor.gltf"}]

    def put(label, name, x, z, turn=0.0, scale=1.0, y=0.0, piece=0):
        objects.append({"name": label, "shape": "model", "model": f"{name}/{name}.gltf", "piece": piece,
                        "position": [x, y, z], "rotation": [0, turn, 0], "scale": [scale] * 3})

    def lamp(label, x, y, z, power, reach, color=(1.0, 0.55, 0.22)):
        objects.append({"name": label, "shape": "lamp", "position": [x, y, z], "scale": [0.012] * 3,
                        "color": list(color), "power": power, "reach": reach})

    for part in level:
        x, _, z = part["position"]
        if part["name"].startswith("Ember"):
            put(part["name"], "stone_fire_pit", x, z, chance.uniform(0, 360), 0.8)
            lamp(part["name"] + " fire", x, 0.45, z, 5.0, 8.0, (1.0, 0.4, 0.1))
        if part["name"] == "Gate":
            put("Gate", "large_iron_gate", x, z, 90.0, 0.8)
    # The lantern that the player carries, a little ahead of the camera.
    put("Lantern", "Lantern_01", 7.2, 8.45, 20.0, 1.4)
    lamp("Lantern light", 7.05, 0.75, 8.2, 5.0, 11.0)
    put("Fire near the gate", "stone_fire_pit", 10.6, 7.5, 40.0, 0.7)
    lamp("Fire near the gate light", 10.6, 0.4, 7.5, 4.0, 7.0, (1.0, 0.35, 0.08))
    for _ in range(150):
        part = chance.choice([p for p in level if p["name"].startswith("Wall")])
        (x, _, z), (wide, _, deep) = part["position"], part["scale"]
        side = chance.choice([-1, 1])
        if wide >= deep:
            x, z = x + chance.uniform(-wide, wide) / 2, z + side * (deep / 2 + 0.1)
        else:
            x, z = x + side * (wide / 2 + 0.1), z + chance.uniform(-deep, deep) / 2
        name = chance.choice(["rock_moss_set_01", "rock_moss_set_02"])
        put("Rubble", name, x, z, chance.uniform(0, 360), chance.uniform(0.12, 0.35), -0.04, chance.randrange(6))
    put("Barrel", "wine_barrel_01", -3.0, -8.75, 30.0)
    put("Crate", "wooden_crate_02", -3.9, -8.7, 12.0)
    put("Stump", "tree_stump_02", 2.5, -7.2, 0.0, 0.8)
    scene = {
        "version": 2,
        "view": {"from": [3.4, 1.65, 7.6], "to": [12.0, 0.7, 8.1]},
        "world": {"sun_height": 40, "sun_direction": 30, "sun_strength": 0.12, "sun_color": [0.5, 0.65, 1.0],
                  "zenith": [0.012, 0.018, 0.04], "horizon": [0.02, 0.028, 0.05], "haze": 0.0,
                  "fog": 0.025, "exposure": 1.4},
        "objects": objects,
    }
    (OUT / "last_light.json").write_text(json.dumps(scene, indent=1) + "\n")
    print(len(objects), "objects,", len(faces), "faces of stone")


if __name__ == "__main__":
    main()
