"""Makes target/valley/valley.json, the scene in docs/images/valley.jpg.

A valley with a river, a wood and mountains, from plants, rocks and grounds of https://polyhaven.com,
which are CC0. Needs Pillow.

    python3 docs/valley.py
    cargo run --release -- --open target/valley/valley.json --with cinematic
"""

import json
from pathlib import Path

from PIL import Image

import forest

OUT = Path(__file__).resolve().parent.parent / "target" / "valley"
SIZE = "2k"
MODELS = {
    **{name: forest.MODELS[name] for name in [
        "fir_tree_01", "fir_sapling_medium", "fir_sapling", "grass_medium_01", "grass_medium_02",
        "fern_02", "celandine_01", "rock_moss_set_01", "rock_moss_set_02", "dead_tree_trunk_02"]},
    "boulder_01": None,
}
# The layers of the ground: an image, how many meters wide it is, and how much of its color is left.
GROUNDS = {
    "grass": ("leafy_grass", 2.6, [0.24, 0.35, 0.13]),
    "soil": ("forest_ground_04", 3.2, [0.8, 0.75, 0.7]),
    "rock": ("rock_face_03", 7.0, [0.75, 0.75, 0.75]),
    "gravel": ("ganges_river_pebbles", 2.2, [0.75, 0.75, 0.72]),
}


def grounds():
    """Downloads the grounds. Returns the images of the scene."""
    images = []
    for layer, (name, _, _) in GROUNDS.items():
        folder = OUT / "ground"
        files = json.loads(forest.get(f"https://api.polyhaven.com/files/{name}"))
        for kind in ["Diffuse", "nor_gl", "Rough", "Displacement"]:
            forest.download(files[kind][SIZE]["jpg"], folder / f"{layer}_{kind}.jpg")
        # How rough it is and how high in one image, because a material can only have so many.
        rough, high = (Image.open(folder / f"{layer}_{kind}.jpg").convert("L") for kind in ["Rough", "Displacement"])
        Image.merge("RGB", [high.resize(rough.size), rough, rough]).save(folder / f"{layer}_surface.png")
        for kind, file in [("color", "Diffuse.jpg"), ("normal", "nor_gl.jpg"), ("surface", "surface.png")]:
            images.append({"id": len(images) + 1, "name": f"{layer} {kind}", "file": f"ground/{layer}_{file}"})
    return images


class Graph:
    """The nodes of a material."""

    def __init__(self):
        self.nodes, self.wires = [{"id": 1, "kind": "Material", "place": [0, 0]}], []

    def add(self, kind, place, settings=None, **inputs):
        node = len(self.nodes) + 1
        self.nodes.append({"id": node, "kind": kind, "place": place, "settings": settings or {}})
        self.connect(node, **inputs)
        return node

    def connect(self, node, **inputs):
        for name, start in inputs.items():
            start, output = start if isinstance(start, tuple) else (start, "out")
            self.wires.append({"from": start, "output": output, "to": node, "input": name})


def landscape(images):
    """Grass where it is level, soil where it is steeper, rock on cliffs and gravel at the river."""
    graph = Graph()
    number = {image["name"]: image["id"] for image in images}
    layers = {}
    for row, (layer, (_, size, tint)) in enumerate(GROUNDS.items()):
        def image(kind, read_as, shift):
            settings = {"image": number[f"{layer} {kind}"], "read_as": read_as, "size": size}
            return graph.add("WorldAlignedTexture", [-1900, row * 640 + shift], settings)
        color, normal, surface = image("color", "Color", 0), image("normal", "Normal", 200), image("surface", "Linear", 400)
        tint = graph.add("VectorParameter", [-1900, row * 640 - 100], {"name": f"{layer.capitalize()} Tint", "value": tint})
        layers[layer] = {
            "color": graph.add("Multiply", [-1600, row * 640], a=(color, "rgb"), b=tint),
            "normal": (normal, "rgb"), "rough": (surface, "g"), "high": (surface, "r"),
        }
    slope = graph.add("Slope", [-1900, 2700])
    noise = {"scale": 0.12, "output_min": -0.06, "output_max": 0.06}
    noise = graph.add("Noise", [-1900, 2800], noise)
    slope = graph.add("Add", [-1650, 2700], a=slope, b=noise)
    place = graph.add("WorldPosition", [-1900, 3050])
    bank = {"scale": 0.2, "output_min": -0.35, "output_max": 0.35}
    bank = graph.add("Noise", [-1900, 3200], bank)
    bank = graph.add("Add", [-1650, 3050], a=(place, "y"), b=bank)

    def step(low, high, value, y):
        return graph.add("SmoothStep", [-1450, y], {"min": low, "max": high}, value=value)

    ground = layers["gravel"]
    for x, layer, part in [
        (-1200, "grass", step(-0.1, 0.7, bank, 3050)),
        (-900, "soil", step(0.20, 0.34, slope, 2700)),
        (-600, "rock", step(0.34, 0.46, slope, 2850)),
    ]:
        new = layers[layer]
        blend = graph.add("HeightBlend", [x, 1400], {"sharpness": 0.75},
                          alpha=part, height_a=ground["high"], height_b=new["high"])
        ground = {key: graph.add("Lerp", [x + 150, index * 200], a=ground[key], b=new[key], alpha=blend)
                  for index, key in enumerate(ground)}
    # Large patches that are lighter and darker, so that the hills are not one color from afar.
    patches = graph.add("Noise", [-600, -300], {"scale": 0.018, "output_min": 0.7, "output_max": 1.25})
    color = graph.add("Multiply", [-250, 0], a=ground["color"], b=patches)
    graph.connect(1, base_color=color, normal=ground["normal"], roughness=ground["rough"])
    return {"id": 1, "name": "Valley Ground", "source": {"nodes": {"graph": {"nodes": graph.nodes, "wires": graph.wires}}}}


def main():
    forest.OUT = OUT
    pieces = {name: forest.model(name, leaves) for name, leaves in MODELS.items()}
    images = grounds()

    def things(name, choose=lambda piece: True, share=1.0, **more):
        names = [(number, piece) for number, piece in enumerate(pieces[name]) if choose(piece)]
        return [{"share": share / len(names), "object": {
            "name": piece, "shape": "model", "model": f"{name}/{name}.gltf", "piece": number, **more,
        }} for number, piece in names]

    def layer(name, things, **rules):
        return {"name": name, "things": things, **rules}

    plant = {"sway": 1.0}
    rocks = things("rock_moss_set_01") + things("rock_moss_set_02")
    grass = (things("grass_medium_01", lambda name: "tiny" not in name and "small" not in name, 2.0, **plant)
             + things("grass_medium_02", share=1.5, **plant))
    view = {"from": VIEW[0], "to": VIEW[1]}
    x, _, z = VIEW[0]

    def generator(name, seed, position, size, layers):
        return {"name": name, "shape": "generator", "position": position, "scale": size,
                "generation": {"seed": seed, "surface": "Terrain", "layers": layers}}

    objects = [
        {"name": "Sun", "shape": "sun", "position": [0, 60, 0], "rotation": [-21, SUN, 0],
         "color": [1.0, 0.8, 0.58], "power": 3.2},
        {"name": "Sky", "shape": "sky", "sky": {"source": "physical"}},
        {"name": "Terrain", "shape": "terrain", "material": 1, "terrain": {
            "seed": 1, "size": 1000, "height": 260, "valley": 110, "river": 16, "detail": 1}},
        {"name": "River", "shape": "water", "position": [0, -0.45, 0], "scale": [1000, 1, 1000],
         "color": [0.02, 0.07, 0.06], "roughness": 0.05, "sway": 0.6, "reach": 2.5},
        generator("Woods", 3, [0, 100, 0], [1000, 240, 1000], [
            layer("Boulders", things("boulder_01") + rocks, density=0.12, spacing=6, size=[1, 3.5],
                  slope=[0, 60], sink=0.4, lean=0.6),
            layer("Firs", things("fir_tree_01", **plant), density=2.6, spacing=3.2, clearance=1.5,
                  size=[0.7, 1.3], slope=[0, 40], height=[1.4, 170], coverage=0.5, patch=60, sink=0.2, solid=False),
            layer("Young firs", things("fir_sapling_medium", **plant), density=2.4, spacing=2.6, clearance=1.5,
                  size=[0.5, 1.2], slope=[0, 42], height=[1.2, 185], coverage=0.6, patch=60, sink=0.1, solid=False),
        ]),
        # The edge of the wood beside the camera.
        generator("Grove", 2, [x - 34, 20, z - 52], [44, 60, 70], [
            layer("Firs", things("fir_tree_01", **plant), density=2.2, spacing=4, size=[0.75, 1.2],
                  height=[0.7, 100], coverage=0.8, patch=18, sink=0.2, solid=False),
            layer("Young firs", things("fir_sapling_medium", **plant), density=4, spacing=2.2, clearance=1.2,
                  size=[0.5, 1], height=[0.6, 100], coverage=0.7, patch=14, sink=0.1, solid=False),
        ]),
        generator("Undergrowth", 5, [x, 20, z - 60], [170, 60, 170], [
            layer("Trunks", things("dead_tree_trunk_02"), density=0.05, spacing=15, size=[0.9, 1.3],
                  height=[0.4, 100], sink=0.1, lean=1, slope=[0, 20]),
            layer("Rocks", rocks, density=1.2, spacing=1, size=[0.12, 0.6], slope=[0, 60], sink=0.08, lean=1),
            layer("Small firs", things("fir_sapling", **plant), density=1.5, spacing=1.5, clearance=0.7,
                  size=[0.5, 1.5], height=[0.8, 100], coverage=0.4, patch=15, sink=0.03, solid=False),
            layer("Ferns", things("fern_02", **plant), density=12, spacing=0.5, clearance=0.4,
                  size=[0.8, 1.7], height=[0.6, 100], coverage=0.3, patch=9, lean=0.6, solid=False),
        ]),
        generator("Near Meadow", 7, [x + 2, 10, z - 13], [34, 30, 32], [
            layer("Grass", grass, density=2000, spacing=0.1, clearance=0, size=[0.8, 1.7],
                  height=[0.1, 100], coverage=0.98, patch=4, lean=0.4, sink=0.02, solid=False),
            layer("Flowers", things("celandine_01", **plant), density=120, spacing=0.2, clearance=0,
                  size=[1, 1.7], height=[0.3, 100], coverage=0.3, patch=3, lean=0.6, solid=False),
        ]),
        generator("Meadow", 8, [x + 6, 10, z - 84], [130, 30, 110], [
            layer("Grass", grass, density=340, spacing=0.2, clearance=0, size=[1.5, 2.8],
                  height=[0.1, 100], coverage=0.97, patch=9, lean=0.4, sink=0.04, solid=False),
        ]),
        {"name": "River Mist", "shape": "volume", "position": [x + 10, 6, z - 60], "scale": [60, 14, 90],
         "volume": {"blend": 30, "fog": 0.0012, "look": None}},
    ]
    scene = {
        "version": 7, "view": view, "images": images, "materials": [landscape(images)],
        "world": {
            "fog": 0.0005, "fog_height": 80, "exposure": 1.0, "wind": 3, "clouds": 0.35, "cloud_height": 900,
            "film_tone": True, "bloom": 0.2, "contrast": 1.2, "saturation": 1.2, "temperature": 0.05,
        },
        "objects": objects,
    }
    (OUT / "valley.json").write_text(json.dumps(scene, indent=1) + "\n")
    print("Saved", OUT / "valley.json")


# Where the camera is and what it looks at. The sun stands to the side of that.
VIEW = [[-74, 2.7, 338], [-44, 13, 130]]
SUN = 235

if __name__ == "__main__":
    main()
