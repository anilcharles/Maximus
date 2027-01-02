"""Makes target/forest/forest.json, the scene in docs/images/forest.jpg.

Downloads plants, rocks and a ground from https://polyhaven.com, which are CC0. Needs Pillow.

    python3 docs/forest.py
    cargo run --release -- --open target/forest/forest.json
    cargo run --release -- --reference --open target/forest/forest.json
"""

import hashlib
import json
import math
import random
import struct
import urllib.request
from pathlib import Path

from PIL import Image

OUT = Path(__file__).resolve().parent.parent / "target" / "forest"
MODELS = {
    # The name of a model, then the material and image that its alpha belongs to, and how much light
    # shines through that material.
    "fir_tree_01": ("fir_tree_01_twig", "twig_alpha", 0.3),
    "fir_sapling_medium": ("fir_sapling_medium_twigs", "twigs_alpha", 0.3),
    "fir_sapling": ("fir_sapling_twigs", "twigs_alpha", 0.3),
    "grass_medium_01": ("grass_medium_01", "Alpha", 0.5),
    "grass_medium_02": ("grass_medium_02", "Alpha", 0.5),
    "fern_02": ("fern_02", "Alpha", 0.5),
    "celandine_01": ("celandine_01", "Alpha", 0.4),
    "rock_moss_set_01": None,
    "rock_moss_set_02": None,
    "tree_stump_01": None,
    "dead_tree_trunk_02": None,
    "dry_branches_medium_01": None,
}
# Left out, because these trees have more triangles than all others together.
SKIPPED = ["fir_tree_01_a_LOD0", "fir_tree_01_b_LOD0"]
GROUND = "leafy_grass"
SIZE = "2k"


def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "maximus-engine"})
    with urllib.request.urlopen(request, timeout=300) as answer:
        return answer.read()


def download(entry, path):
    if path.exists() and hashlib.md5(path.read_bytes()).hexdigest() == entry["md5"]:
        return
    print("downloading", path.name)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(get(entry["url"]))


def model(name, leaves):
    """Downloads a model. Its glTF file comes without the shape of the leaves and the light that shines
    through them, so those are added."""
    folder = OUT / name
    files = json.loads(get(f"https://api.polyhaven.com/files/{name}"))
    entry = files["gltf"][SIZE]["gltf"]
    download(entry, folder / "original.gltf")
    for path, file in entry["include"].items():
        assert ".." not in path
        download(file, folder / path)
    gltf = json.loads((folder / "original.gltf").read_text())
    if leaves:
        material_name, image_name, translucent = leaves
        download(files[image_name][SIZE]["png"], folder / "alpha.png")
        material = next(m for m in gltf["materials"] if m["name"] == material_name)
        texture = material["pbrMetallicRoughness"]["baseColorTexture"]["index"]
        image = gltf["images"][gltf["textures"][texture]["source"]]
        color = Image.open(folder / image["uri"]).convert("RGB")
        holes = Image.open(folder / "alpha.png")
        if holes.mode.startswith("I"):  # 16 bits
            holes = holes.point(lambda value: value / 257)
        color.putalpha(holes.convert("L").resize(color.size))
        color.save(folder / "cutout.png")
        image.update(uri="cutout.png", mimeType="image/png")
        material.update(alphaMode="MASK", alphaCutoff=0.4)
        # The file doesn't say that light shines through leaves. How much is a guess.
        extensions = material.setdefault("extensions", {})
        extensions["KHR_materials_diffuse_transmission"] = {"diffuseTransmissionFactor": translucent}
        gltf["extensionsUsed"] = sorted({*gltf.get("extensionsUsed", []), *extensions})
    nodes = gltf["scenes"][gltf.get("scene", 0)]["nodes"]
    nodes[:] = [node for node in nodes if gltf["nodes"][node]["name"] not in SKIPPED]
    (folder / f"{name}.gltf").write_text(json.dumps(gltf))
    return [gltf["nodes"][node]["name"] for node in nodes]


def height(x, z):
    """How high the ground is."""
    rough = 0.10 * math.sin(x * 0.9 + 1) * math.cos(z * 0.7) + 0.05 * math.sin(x * 2.1 - z * 1.7)
    return rough + 0.012 * max(0.0, -z - 8) ** 1.3 + 0.01 * max(0.0, abs(x) - 4)


def way(z):
    """Where the path through the trees is."""
    return 0.25 * z + 1.2 + 1.2 * math.sin(z * 0.12)


def ground():
    folder = OUT / "ground"
    files = json.loads(get(f"https://api.polyhaven.com/files/{GROUND}"))
    for kind in ["Diffuse", "nor_gl"]:
        download(files[kind][SIZE]["jpg"], folder / f"{kind}.jpg")
    half, steps, repeat = 90.0, 360, 2.5
    points, normals, uvs = [], [], []
    for row in range(steps + 1):
        for column in range(steps + 1):
            x, z = (half * (2 * i / steps - 1) for i in (column, row))
            points += [x, height(x, z), z]
            normal = [height(x - 0.1, z) - height(x + 0.1, z), 0.2, height(x, z - 0.1) - height(x, z + 0.1)]
            normals += [part / math.hypot(*normal) for part in normal]
            uvs += [x / repeat, z / repeat]
    corners = [row * (steps + 1) + column for row in range(steps) for column in range(steps)]
    indices = [i for a in corners for i in (a, a + steps + 1, a + steps + 2, a, a + steps + 2, a + 1)]
    data, views, accessors = b"", [], []
    count = (steps + 1) ** 2
    heights = points[1::3]
    for values, code, kind, number, size in [
        (points, "f", "VEC3", 5126, count),
        (normals, "f", "VEC3", 5126, count),
        (uvs, "f", "VEC2", 5126, count),
        (indices, "I", "SCALAR", 5125, len(indices)),
    ]:
        packed = struct.pack(f"<{len(values)}{code}", *values)
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(packed)})
        accessors.append({"bufferView": len(accessors), "componentType": number, "count": size, "type": kind})
        data += packed
    accessors[0].update(min=[-half, min(heights), -half], max=[half, max(heights), half])
    (folder / "ground.bin").write_bytes(data)
    gltf = {
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"name": "Ground", "mesh": 0}],
        "meshes": [{"primitives": [{"material": 0, "indices": 3,
                                    "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}}]}],
        "materials": [{"normalTexture": {"index": 1}, "pbrMetallicRoughness": {
            "baseColorTexture": {"index": 0}, "metallicFactor": 0, "baseColorFactor": [0.3, 0.34, 0.2, 1]}}],
        "textures": [{"source": i} for i in range(2)],
        "images": [{"uri": f"{kind}.jpg"} for kind in ["Diffuse", "nor_gl"]],
        "buffers": [{"uri": "ground.bin", "byteLength": len(data)}],
        "bufferViews": views, "accessors": accessors,
    }
    (folder / "ground.gltf").write_text(json.dumps(gltf))


def main():
    pieces = {name: model(name, leaves) for name, leaves in MODELS.items()}
    ground()
    chance = random.Random(4)
    objects = [{"name": "Ground", "shape": "model", "model": "ground/ground.gltf"}]

    def put(name, piece, x, z, scale, sink=0.0, turn=None):
        turn = chance.uniform(0, 360) if turn is None else turn
        objects.append({
            "name": pieces[name][piece], "shape": "model", "model": f"{name}/{name}.gltf", "piece": piece,
            "position": [round(x, 3), round(height(x, z) - sink, 3), round(z, 3)],
            "rotation": [0, round(turn, 1), 0], "scale": [round(scale, 3)] * 3,
        })

    # The clearing: a fallen trunk and mossy rocks, with ferns around them.
    put("dead_tree_trunk_02", 0, 1.5, -5.6, 1.15, 0.06, turn=24)
    put("rock_moss_set_01", 3, -2.5, -6.2, 0.75, 0.2)
    put("rock_moss_set_02", 5, -3.6, -5.5, 0.6, 0.1)
    put("rock_moss_set_02", 2, 3.6, -4.3, 0.5, 0.05)
    put("tree_stump_01", 0, -1.0, -8.6, 1.1, 0.05)
    for _ in range(26):
        z = -chance.uniform(9, 40)
        put(chance.choice(["rock_moss_set_01", "rock_moss_set_02"]), chance.randrange(6),
            chance.uniform(-1, 1) * (2 - z * 0.7), z, chance.uniform(0.25, 0.9), 0.12)
    for _ in range(60):
        z = -chance.uniform(2.5, 18)
        put("dry_branches_medium_01", chance.randrange(3), chance.uniform(-1, 1) * (2 - z), z,
            chance.uniform(0.7, 1.4), 0.0)

    # Tall firs, with a way through them towards the sun.
    firs = []
    for x, z in [(-4.6, -7.4), (5.4, -7.6), (3.1, -11.5), (-7.4, -11.0), (-9.0, -6.0)]:
        firs.append((x, z))
        put("fir_tree_01", 0, x, z, chance.uniform(1.0, 1.15), 0.05)
    tries = 0
    while len(firs) < 330 and tries < 100000:
        tries += 1
        z = -chance.uniform(9, 88)
        x = chance.uniform(-1, 1) * (8 - z * 1.0)
        if abs(x - way(z)) < 1.9 or any(math.dist((x, z), fir) < 2.6 for fir in firs):
            continue
        firs.append((x, z))
        if chance.random() < 0.72:
            put("fir_tree_01", 0, x, z, chance.uniform(0.85, 1.35), 0.05)
        else:
            put("fir_sapling_medium", chance.randrange(3), x, z, chance.uniform(0.6, 1.2), 0.05)
    for _ in range(110):
        z = -chance.uniform(4.5, 32)
        x = chance.choice([-1, 1]) * chance.uniform(2.2, 4 - z * 0.9)
        put("fir_sapling", chance.randrange(3), x, z, chance.uniform(0.6, 1.5), 0.03)

    # Ferns, mostly in the shade beside the way, and flowers.
    for _ in range(900):
        z = -chance.uniform(2.6, 34)
        x = chance.uniform(-1, 1) * (2.5 - z * 0.9)
        if abs(x - way(z)) > chance.uniform(0.8, 3.0):
            put("fern_02", chance.randrange(4), x, z, chance.uniform(0.8, 1.7), 0.02)
    for _ in range(500):
        z = 0.2 - 10 * chance.random()
        x = chance.uniform(-1, 1) * (2 - z * 0.9)
        if math.sin(x * 1.1) * math.cos(z * 1.4 + 1) > 0.1:
            put("celandine_01", chance.randrange(5), x, z, chance.uniform(0.9, 1.5), 0.0)

    # Grass, thick near the camera and thinner where it can't be told apart.
    grass = [("grass_medium_01", i) for i, name in enumerate(pieces["grass_medium_01"])
             if "tiny" not in name for _ in range(3 if "large" in name else 1)]
    grass += [("grass_medium_02", i) for i in range(len(pieces["grass_medium_02"]))] * 2
    for _ in range(22000):
        z = 0.4 - 34 * chance.random() ** 1.8
        x = chance.uniform(-1, 1) * (2.3 - z * 1.0)
        # In patches.
        if math.sin(x * 1.3 + 2) * math.cos(z * 0.9 + x * 0.4) + chance.uniform(-0.2, 1.6) < 0:
            continue
        put(*chance.choice(grass), x, z, chance.uniform(0.6, 1.2), 0.01)

    scene = {
        "version": 2,
        "view": {"from": [0.1, 1.2 + height(0, 1.5), 1.5], "to": [0.0, 2.2, -9.0]},
        "world": {
            # A misty morning. "physical_sky" is for clear days, and makes the mist too blue.
            "sun_height": 18, "sun_direction": 192, "sun_strength": 6.5, "sun_color": [1.0, 0.74, 0.45],
            "zenith": [0.30, 0.48, 0.80], "horizon": [0.60, 0.66, 0.66], "haze": 0.11, "fog": 0.014,
            "exposure": 1.05, "film_tone": True, "contrast": 1.1,
        },
        "objects": objects,
    }
    (OUT / "forest.json").write_text(json.dumps(scene, indent=1) + "\n")
    print(len(objects), "objects in", OUT / "forest.json")


if __name__ == "__main__":
    main()
