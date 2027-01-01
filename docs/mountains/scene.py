"""Makes target/mountains/mountains.json: 131 km of snowy mountains around Glacier Peak in Washington,
with a lake, woods, rocks and grass.

The heights are laser scans (see heights.py, which has to run first). Everything else is from
https://polyhaven.com, which is CC0. Needs Pillow.

    python3 docs/mountains/scene.py
    cargo run --release -- --open target/mountains/mountains.json --with cinematic

With --scans FOLDER, it also uses raw Megascans that you downloaded there from https://www.fab.com.
They have their own license, so they aren't a part of Maximus. --out FOLDER puts the scene elsewhere.
"""

import argparse
import io
import json
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import forest
import valley

ROOT = Path(__file__).resolve().parents[2]
MODELS = {
    **{name: forest.MODELS[name] for name in [
        "fir_tree_01", "fir_sapling_medium", "fir_sapling", "grass_medium_01", "grass_medium_02",
        "celandine_01", "fern_02", "rock_moss_set_01", "rock_moss_set_02", "dead_tree_trunk_02",
        "dry_branches_medium_01"]},
    "shrub_03": ("shrub_03", "Alpha", 0.4),
    "shrub_04": ("shrub_04", "Alpha", 0.4),
    "boulder_01": None,
    "namaqualand_boulder_02": None,
}
# The layers of the ground: an image, how many meters wide it is, and how much of its color is left. From
# `GROWS_FROM` times that far away, it gets larger.
GROWS_FROM = 3.5
GROUNDS = {
    "grass": ("leafy_grass", 2.6, [0.2, 0.26, 0.1]),
    "soil": ("rocks_ground_09", 3.4, [0.62, 0.6, 0.58]),
    "scree": ("gray_rocks", 3.0, [0.85, 0.87, 0.92]),
    "rock": ("marble_cliff_05", 20.0, [0.55, 0.55, 0.58]),
    "snow": ("snow_02", 4.0, [0.95, 0.95, 0.95]),
}
# Raw Megascans: what they are called here, and the start of their file's name.
SCANS = {
    "granite_rock": "granite_rock_pkeem",
    "tundra_boulder": "tundra_boulder_weiqaahfa",
    "tundra_rocks": "tundra_rock_formation_vi5nachmw",
    "tundra_wall": "massive_tundra_rock_formation_wd4icipcb",
    "granite_cliff": "granite_cliff_rivav",
}
# The most that Maximus reads.
LARGEST_IMAGE = 4096

# The middle of the lake and how high its water is.
LAKE = [3888.5, 1851.5, -5221.5]
# Its water, turned by 45 degrees. It covers the whole lake, and nothing of the valley it flows into.
LAKE_MIDDLE = [LAKE[0] + 3.2, LAKE[1], LAKE[2] - 6.3]
LAKE_SIZE = [171, 1, 179]
# Where the camera is and what it looks at: from the northeast shore to Glacier Peak.
VIEW = [[3951, 1856.2, -5306], [-3716, 2150, 5595]]
SUN = [19, 242]


def smaller(source, target):
    """Copies a glTF file with images that aren't too large. The mesh stays as it is."""
    if target.exists() and target.stat().st_mtime > source.stat().st_mtime:
        return
    print("reading", source.name)
    data = source.read_bytes()
    length = struct.unpack_from("<I", data, 12)[0]
    gltf, start = json.loads(data[20:20 + length]), 20 + length + 8
    of_view = {image["bufferView"]: image for image in gltf["images"]}
    parts, place = [], 0
    for number, view in enumerate(gltf["bufferViews"]):
        first = start + view.get("byteOffset", 0)
        part = data[first:first + view["byteLength"]]
        if number in of_view:
            picture = Image.open(io.BytesIO(part)).convert("RGB")
            picture.thumbnail((LARGEST_IMAGE, LARGEST_IMAGE), Image.LANCZOS)
            packed = io.BytesIO()
            picture.save(packed, "JPEG", quality=93, subsampling=0)
            part = packed.getvalue()
            of_view[number]["mimeType"] = "image/jpeg"
        view.update(byteOffset=place, byteLength=len(part))
        part += bytes(-len(part) % 4)
        parts.append(part)
        place += len(part)
    gltf["buffers"] = [{"byteLength": place}]
    text = json.dumps(gltf).encode()
    text += b" " * (-len(text) % 4)
    target.parent.mkdir(parents=True, exist_ok=True)
    with target.open("wb") as file:
        file.write(struct.pack("<4sIIII", b"glTF", 2, 28 + len(text) + place, len(text), 0x4E4F534A))
        file.write(text + struct.pack("<II", place, 0x004E4942))
        file.writelines(parts)


def snowy(name, leaves):
    """Makes a copy of a conifer with snow on it. The twigs that face up get an image of their own, in which
    snow lies on most of the needles. So those below stay green. Returns the file."""
    folder = forest.OUT / name
    gltf = json.loads((folder / f"{name}.gltf").read_text())
    data = bytearray((folder / gltf["buffers"][0]["uri"]).read_bytes())
    kinds = {5123: np.uint16, 5125: np.uint32, 5126: np.float32}

    def read(number):
        accessor = gltf["accessors"][number]
        view = gltf["bufferViews"][accessor["bufferView"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}[accessor["type"]]
        assert "byteStride" not in view or view["byteStride"] == width * kinds[accessor["componentType"]]().nbytes
        return np.frombuffer(bytes(data), kinds[accessor["componentType"]], accessor["count"] * width, start).reshape(-1, width)

    image = Image.open(folder / "cutout.png").convert("RGBA")
    pixels = np.asarray(image).astype(np.float32) / 255
    # Clumps of two sizes, so that some needles look out of the snow.
    dice = np.random.default_rng(4)
    clumps = sum(np.asarray(Image.fromarray(dice.random((side, side), np.float32)).resize(image.size, Image.BICUBIC))
                 * share for side, share in [(48, 0.6), (160, 0.4)])
    lies = np.clip((clumps - 0.30) / 0.22, 0, 1)[..., None] * 0.93
    bright = pixels[..., :3].mean(axis=2, keepdims=True)
    snow = np.array([0.86, 0.89, 0.94]) * (0.86 + 0.5 * np.clip(bright, 0, 0.28))
    color = pixels[..., :3] * (1 - lies) + snow * lies
    Image.fromarray((np.dstack([color, pixels[..., 3]]).clip(0, 1) * 255).astype(np.uint8)).save(folder / "snow.png")

    green = next(number for number, material in enumerate(gltf["materials"]) if material["name"] == leaves)
    white = json.loads(json.dumps(gltf["materials"][green]))
    white["name"] += "_snow"
    white["pbrMetallicRoughness"]["baseColorTexture"]["index"] = len(gltf["textures"])
    old = gltf["textures"][gltf["materials"][green]["pbrMetallicRoughness"]["baseColorTexture"]["index"]]
    gltf["textures"].append({**old, "source": len(gltf["images"])})
    gltf["images"].append({"uri": "snow.png", "mimeType": "image/png", "name": "snow"})
    gltf["materials"].append(white)

    def add(corners):
        data.extend(bytes(-len(data) % 4))
        gltf["bufferViews"].append({"buffer": 0, "byteOffset": len(data), "byteLength": corners.size * 4, "target": 34963})
        gltf["accessors"].append({"bufferView": len(gltf["bufferViews"]) - 1, "componentType": 5125,
                                  "count": corners.size, "type": "SCALAR"})
        data.extend(corners.astype(np.uint32).tobytes())
        return len(gltf["accessors"]) - 1

    for mesh in gltf["meshes"]:
        for part in [part for part in mesh["primitives"] if part["material"] == green]:
            places = read(part["attributes"]["POSITION"])
            corners = read(part["indices"]).reshape(-1, 3).copy()
            a, b, c = (places[corners[:, side]] for side in range(3))
            across = np.cross(b - a, c - a)
            up = np.abs(across[:, 1]) / np.maximum(np.linalg.norm(across, axis=1), 1e-12)
            lying = up > 0.42
            part["indices"] = add(corners[~lying])
            mesh["primitives"].append({**part, "indices": add(corners[lying]), "material": len(gltf["materials"]) - 1})
    (folder / "snow.bin").write_bytes(data)
    gltf["buffers"] = [{"uri": "snow.bin", "byteLength": len(data)}]
    (folder / "snow.gltf").write_text(json.dumps(gltf))
    return f"{name}/snow.gltf"


def ground(images):
    """Grass and soil low down, scree and rock where it is steep, and snow higher up."""
    graph = valley.Graph()
    number = {image["name"]: image["id"] for image in images}
    layers = {}
    for row, (layer, (_, size, tint)) in enumerate(GROUNDS.items()):
        def image(kind, read_as, shift):
            settings = {"image": number[f"{layer} {kind}"], "read_as": read_as, "size": size,
                        "grows_from": size * GROWS_FROM}
            return graph.add("WorldAlignedTexture", [-2300, row * 640 + shift], settings)
        color, normal, surface = image("color", "Color", 0), image("normal", "Normal", 200), image("surface", "Linear", 400)
        tint = graph.add("VectorParameter", [-2300, row * 640 - 100], {"name": f"{layer.capitalize()} Tint", "value": tint})
        layers[layer] = {
            "color": graph.add("Multiply", [-2000, row * 640], a=(color, "rgb"), b=tint),
            "normal": (normal, "rgb"), "rough": (surface, "g"), "high": (surface, "r"),
        }

    def noise(y, scale, most, least=None, levels=3):
        least = -most if least is None else least
        return graph.add("Noise", [-2300, y], {"scale": scale, "levels": levels, "output_min": least, "output_max": most})

    def add(y, a, b):
        return graph.add("Add", [-1850, y], a=a, b=b)

    def step(low, high, value, y):
        return graph.add("SmoothStep", [-1600, y], {"min": low, "max": high}, value=value)

    def times(y, a, b):
        return graph.add("Multiply", [-1350, y], a=a, b=b)

    slope = graph.add("Slope", [-2300, 3400])
    # With small spots too, so that the edges of snow and rock don't follow the triangles of the terrain.
    slope = add(3400, slope, noise(3500, 0.06, 0.13, levels=6))
    height = (graph.add("WorldPosition", [-2300, 3650]), "y")
    # The snow line isn't level: it goes up and down over hundreds of meters, and ends in patches.
    wander = add(3800, noise(3800, 0.0035, 110), noise(3950, 0.09, 45))
    height = add(3650, height, wander)
    lies = graph.add("OneMinus", [-1600, 4100], input=step(0.34, 0.64, slope, 4100))
    snow = times(3900, step(1770, 1885, height, 3900), lies)

    # Below the tree line the ground far away is as dark as the woods there.
    woods = graph.add("OneMinus", [-1600, 4300], input=step(1640, 1840, height, 4300))
    woods = graph.add("Lerp", [-1350, 4300], b=graph.add(
        "VectorParameter", [-1600, 4450], {"name": "Woods Tint", "value": [0.34, 0.42, 0.34]}), alpha=woods,
        a=graph.add("Constant3Vector", [-1600, 4600], {"value": [1.0, 1.0, 1.0]}))
    layers["grass"]["color"] = times(0, layers["grass"]["color"], woods)

    # Rock has darker bands that run down, where water does, and lighter and darker parts.
    down = graph.add("Multiply", [-2300, 4800], a=graph.add("WorldPosition", [-2550, 4800]),
                     b=graph.add("Constant3Vector", [-2550, 4950], {"value": [1.0, 0.12, 1.0]}))
    bands = graph.add("Noise", [-2050, 4800], {"scale": 0.12, "levels": 5, "output_min": 0.45, "output_max": 1.35}, position=down)
    parts = noise(5000, 0.02, 1.25, 0.65, levels=5)
    # Its photo is bright and has rusty cracks. This makes it the dark gray of granite.
    gray = graph.add("Desaturation", [-1850, 1920], {"fraction": 0.7}, color=layers["rock"]["color"])
    gray = graph.add("Power", [-1650, 1920], {"exp": 1.7}, base=gray)
    layers["rock"]["color"] = times(1920, gray, times(4900, bands, parts))
    for layer, strength in [("rock", 2.0), ("snow", 2.0)]:
        layers[layer]["normal"] = graph.add("Multiply", [-1850, 2200 if layer == "rock" else 2900], a=layers[layer]["normal"],
            b=graph.add("Constant3Vector", [-2050, 2200 if layer == "rock" else 2900], {"value": [strength, strength, 1.0]}))

    # The dark spots of the snow are only good close by. Far away they would be as large as rocks.
    layers["snow"]["color"] = graph.add("Lerp", [-1850, 2560], {"alpha": 0.7}, a=layers["snow"]["color"],
        b=graph.add("Constant3Vector", [-2000, 2760], {"value": [0.55, 0.565, 0.59]}))

    below = layers["grass"]
    for x, layer, part in [
        (-1000, "soil", step(0.62, 0.8, noise(3000, 0.11, 1.0, 0.0), 3000)),
        (-750, "scree", step(0.30, 0.40, slope, 3400)),
        (-500, "rock", step(0.38, 0.50, slope, 3550)),
        (-250, "snow", snow),
    ]:
        new = layers[layer]
        blend = graph.add("HeightBlend", [x, 1400], {"sharpness": 0.6 if layer == "snow" else 0.75},
                          alpha=part, height_a=below["high"], height_b=new["high"])
        below = {key: graph.add("Lerp", [x + 120, index * 200], a=below[key], b=new[key], alpha=blend)
                 for index, key in enumerate(below)}
    # Large patches that are lighter and darker, so that slopes are not one color from afar.
    patches = graph.add("Noise", [-250, -300], {"scale": 0.013, "output_min": 0.82, "output_max": 1.12})
    color = graph.add("Multiply", [-60, 0], a=below["color"], b=patches)
    graph.connect(1, base_color=color, normal=below["normal"], roughness=below["rough"])
    return {"id": 1, "name": "Mountain Ground", "source": {"nodes": {"graph": {"nodes": graph.nodes, "wires": graph.wires}}}}


def main():
    options = argparse.ArgumentParser()
    options.add_argument("--out", type=Path, default=ROOT / "target" / "mountains")
    options.add_argument("--scans", type=Path)
    options = options.parse_args()
    out = options.out
    if not all((out / "heights" / f"{name}.png").exists() for name in ["near", "peak", "summit"]):
        sys.exit("Run docs/mountains/heights.py first, and put its folder heights beside the scene.")
    forest.OUT = valley.OUT = out
    valley.GROUNDS = GROUNDS
    pieces = {name: forest.model(name, leaves) for name, leaves in MODELS.items()}
    files = {name: f"{name}/{name}.gltf" for name in MODELS}
    if options.scans:
        for name, start in SCANS.items():
            smaller(next(options.scans.glob(f"{start}*_raw.glb")), out / "scans" / f"{name}.glb")
            pieces[name], files[name] = [name], f"scans/{name}.glb"
    # Those with snow have the same pieces.
    for name in ["fir_tree_01", "fir_sapling_medium", "fir_sapling"]:
        pieces[name + "_snow"], files[name + "_snow"] = pieces[name], snowy(name, MODELS[name][0])
    images = valley.grounds()

    def things(name, choose=lambda piece: True, share=1.0, size=1.0, **more):
        names = [(number, piece) for number, piece in enumerate(pieces[name]) if choose(piece)]
        return [{"share": share / len(names), "object": {
            "name": piece, "shape": "model", "model": files[name], "piece": number,
            "scale": [size] * 3, **more,
        }} for number, piece in names]

    def layer(name, things, **rules):
        return {"name": name, "things": things, "solid": False, **rules}

    def generator(name, seed, middle, size, layers):
        return {"name": name, "shape": "generator", "position": middle, "scale": size,
                "generation": {"seed": seed, "surface": "Mountains", "layers": layers}}

    plant = {"sway": 1.0}
    stones = things("rock_moss_set_01") + things("rock_moss_set_02")
    if options.scans:
        boulders = things("tundra_boulder", share=2) + things("granite_rock", share=2, size=1.6)
        outcrops = things("tundra_rocks", share=2) + things("tundra_wall")
        cliffs, faces = things("granite_cliff"), things("tundra_wall")
    else:
        boulders = things("boulder_01", share=2) + stones
        outcrops = things("namaqualand_boulder_02", size=2) + things("boulder_01", size=3)
        cliffs = faces = things("boulder_01", size=6)
    grass = (things("grass_medium_01", lambda name: "tiny" not in name and "small" not in name, 2.0, **plant)
             + things("grass_medium_02", share=1.5, **plant))

    def trees(snow, kinds):
        """`snow` is how many of them have snow, from 0 to 1."""
        return [thing for name, share, size in kinds for end, part in [("", 1 - snow), ("_snow", snow)]
                for thing in things(name + end, share=share * part, size=size, **plant)]

    tall = [("fir_tree_01", 1.2, 1.0), ("fir_sapling_medium", 2, 1.8)]
    small = [("fir_sapling_medium", 1, 1.0), ("fir_sapling", 0.6, 1.4)]
    low, firs, young = trees(0.25, tall), trees(0.7, tall), trees(0.8, small)
    x, water, z = LAKE
    eye = VIEW[0]
    shore = water + 0.2

    objects = [
        {"name": "Sun", "shape": "sun", "position": [x, 2100, z], "rotation": [-SUN[0], SUN[1], 0],
         "color": [1.0, 0.82, 0.62], "power": 3.4},
        {"name": "Sky", "shape": "sky", "sky": {"source": "physical"}},
        {"name": "Mountains", "shape": "terrain", "material": 1, "terrain": {"heights": [
            {"file": "heights/far.png", "size": 131072},
            {"file": "heights/wide.png", "size": 65536},
            {"file": "heights/mid.png", "size": 24576},
            {"file": "heights/near.png", "size": 4096, "x": 4736, "z": -5376},
            {"file": "heights/peak.png", "size": 2048, "x": -6272, "z": 7168},
            {"file": "heights/summit.png", "size": 2048, "x": -3644, "z": 5832},
        ]}},
        {"name": "Lake", "shape": "water", "position": LAKE_MIDDLE, "scale": LAKE_SIZE,
         # So that no corner of it sticks out above the valley that the lake flows into.
         "rotation": [0, 45, 0],
         "color": [0.012, 0.05, 0.055], "roughness": 0.04, "sway": 0.25, "reach": 3.5},
    ]
    # The woods, in squares because a layer can only have so many trees.
    side = 2000
    for row in range(-1, 3):
        for column in range(-2, 2):
            middle = [x + column * side, 1700, z + row * side]
            objects.append(generator(f"Woods {row + 2}.{column + 3}", 10 + row * 7 + column, middle, [side, 1800, side], [
                # Not on the ground of the lake, which lies between these two.
                layer("Low firs", low, density=0.9, spacing=4, size=[0.7, 1.35], slope=[0, 43],
                      height=[600, water - 11], coverage=0.72, patch=130, sink=0.25),
                layer("Firs", firs, density=1.2, spacing=3.6, size=[0.7, 1.35], slope=[0, 43],
                      height=[water + 3.4, 1935], coverage=0.7, patch=110, sink=0.25),
                layer("High firs", young, density=0.22, spacing=6, clearance=3, size=[0.8, 1.9], slope=[0, 40],
                      height=[1880, 2060], coverage=0.5, patch=60, sink=0.15),
                layer("Outcrops", outcrops, density=0.012, spacing=30, clearance=4, size=[0.6, 1.5], slope=[12, 50],
                      sink=1, lean=0.95, downhill=True),
                # These scans have no back, so it has to be in the mountain. Cliffs stand upright by
                # themselves, and faces lie flat.
                layer("Cliffs", cliffs, density=0.015, spacing=26, clearance=6, size=[0.7, 1.7], slope=[48, 75],
                      sink=2.5, lean=0.5, downhill=True),
                layer("Faces", faces, density=0.02, spacing=26, clearance=16, size=[0.7, 1.5], slope=[40, 72],
                      sink=1.5, lean=1, downhill=True),
                layer("Boulders", boulders, density=0.12, spacing=8, clearance=2, size=[0.5, 1.8], slope=[0, 45],
                      height=[shore, 5000], sink=0.35, lean=0.8),
            ]))
    # Farther away, fewer and larger trees look the same.
    far = 4000
    for row in range(-2, 2):
        for column in range(-2, 2):
            if row in (-1, 0) and column in (-1, 0):
                continue  # Those above.
            middle = [x - side / 2 + (column + 0.5) * far, 1500, z + side / 2 + (row + 0.5) * far]
            objects.append(generator(f"Far Woods {row + 3}.{column + 3}", 60 + row * 7 + column, middle, [far, 2600, far], [
                layer("Low firs", low, density=0.16, spacing=9, size=[1.1, 1.8], slope=[0, 43],
                      height=[300, water - 11], coverage=0.72, patch=160, sink=0.3),
                layer("Firs", firs, density=0.16, spacing=9, size=[1.1, 1.8], slope=[0, 43],
                      height=[water - 11, 1935], coverage=0.7, patch=150, sink=0.3),
            ]))
    objects += [
        generator("Lake Shore", 3, [x, 1880, z], [420, 160, 420], [
            layer("Groves", firs, density=2.6, spacing=3.4, size=[0.6, 1.1], slope=[0, 40],
                  height=[water + 3.4, 1960], coverage=0.5, patch=32, sink=0.2),
            layer("Young firs", young, density=2.0, spacing=2, clearance=1.2, size=[0.4, 1.1], slope=[0, 40],
                  height=[water + 3.0, 1970], coverage=0.42, patch=26, sink=0.1),
            layer("Trunks", things("dead_tree_trunk_02"), density=0.05, spacing=14, size=[0.8, 1.3],
                  height=[shore, 1960], sink=0.1, lean=1, slope=[0, 25]),
            layer("Boulders", boulders, density=0.7, spacing=3, clearance=1, size=[0.25, 1.1], slope=[0, 50],
                  height=[water - 0.7, 2000], coverage=0.6, patch=30, sink=0.25, lean=0.8),
            layer("Shrubs", things("shrub_04", size=1.2, **plant) + things("shrub_03", share=0.6, **plant),
                  density=6, spacing=0.8, clearance=0.5, size=[0.5, 1.2], height=[shore, 1960], slope=[0, 40],
                  coverage=0.35, patch=12, lean=0.4, sink=0.03),
            layer("Stones", stones, density=14, spacing=0.5, clearance=0.2, size=[0.12, 0.55], slope=[0, 55],
                  height=[water - 0.6, 2000], coverage=0.7, patch=14, sink=0.05, lean=1),
        ]),
        generator("Meadow", 5, [x, 1880, z], [300, 100, 300], [
            layer("Grass", grass, density=55, spacing=0.3, clearance=0, size=[1.3, 2.4], slope=[0, 38],
                  height=[shore, 1930], coverage=0.8, patch=11, lean=0.5, sink=0.04),
        ]),
        generator("Near Meadow", 6, [eye[0] - 14, 1860, eye[2] + 18], [70, 50, 70], [
            layer("Pebbles", stones, density=300, spacing=0.12, clearance=0, size=[0.02, 0.1], slope=[0, 60],
                  height=[water - 0.4, 1900], coverage=0.75, patch=5, sink=0.01, lean=1),
            layer("Branches", things("dry_branches_medium_01"), density=3, spacing=0.8, clearance=0,
                  size=[0.6, 1.2], height=[water + 0.1, 1900], lean=1),
            layer("Grass", grass, density=900, spacing=0.12, clearance=0, size=[1.1, 2.0], slope=[0, 40],
                  height=[water + 0.04, 1900], coverage=0.8, patch=5, lean=0.5, sink=0.02),
            layer("Flowers", things("celandine_01", **plant), density=60, spacing=0.2, clearance=0,
                  size=[0.8, 1.4], height=[shore, 1900], coverage=0.3, patch=4, lean=0.6),
        ]),
        # Thick grass where the camera starts.
        generator("Grass Here", 9, [eye[0] - 9, 1860, eye[2] + 11], [34, 50, 34], [
            layer("Grass", grass, density=1500, spacing=0.1, clearance=0, size=[1.1, 2.1], slope=[0, 40],
                  height=[water + 0.04, 1900], coverage=0.75, patch=3.5, lean=0.5, sink=0.02),
            layer("Shrubs", things("shrub_04", **plant) + things("fern_02", share=2, **plant), density=40, spacing=0.5,
                  clearance=0.1, size=[0.4, 0.9], height=[shore, 1900], coverage=0.3, patch=4, lean=0.4, sink=0.02),
        ]),
    ]
    scene = {
        "version": 10, "name": "Snowy Mountains", "view": {"from": VIEW[0], "to": VIEW[1]},
        "images": images, "materials": [ground(images)],
        "world": {
            "fog": 0.000042, "fog_height": 1500, "exposure": 1.1, "wind": 2.5, "clouds": 0.0, "cloud_height": 4300,
            "film_tone": True, "bloom": 0.15, "contrast": 1.12, "saturation": 1.1, "temperature": 0.04,
        },
        "objects": objects,
    }
    (out / "mountains.json").write_text(json.dumps(scene, indent=1) + "\n")
    print("Saved", out / "mountains.json")


if __name__ == "__main__":
    main()
