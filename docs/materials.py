"""Makes target/materials/Materials.json, the picture of the materials page: a ball for each way that light acts
on a surface. The sky is from https://polyhaven.com, which is CC0.

    python3 docs/materials.py
    cargo run --release -- --reference --open target/materials/Materials.json --size 3840x1620 --samples 48

Then clean it with docs/denoise.py, and cut out the 2440x760 pixels from 700, 440.
"""

import json
from pathlib import Path

import forest

OUT = Path(__file__).resolve().parent.parent / "target" / "materials"
SKY = "studio_small_09"


def material(number, name, settings, nodes=(), wires=(), **graph):
    """One that is made of nodes. `nodes` are others than the first, which is the material itself."""
    found = [{"id": 1, "kind": "Material", "place": [0, 0], "settings": settings}]
    found += [{"id": i + 2, "kind": kind, "place": [-400, 200 * i], "settings": values}
              for i, (kind, values) in enumerate(nodes)]
    lines = [{"from": a, "output": out, "to": b, "input": into} for a, out, b, into in wires]
    return {"id": number, "name": name, "source": {"nodes": {"graph": {**graph, "nodes": found, "wires": lines}}}}


MATERIALS = [
    material(1, "Car Paint", {"base_color": [0.42, 0.01, 0.015], "roughness": 0.45, "clear_coat": 1.0,
                              "clear_coat_roughness": 0.02}, shading="ClearCoat"),
    material(2, "Glass", {"base_color": [1, 1, 1], "opacity": 0.0, "roughness": 0.03, "refraction": 1.5,
                          "transmittance": [0.86, 0.97, 0.95]}, blend="Translucent"),
    material(3, "Gold", {"base_color": [1.0, 0.68, 0.28], "metallic": 1.0, "roughness": 0.16}),
    material(4, "Velvet", {"base_color": [0.02, 0.05, 0.22], "roughness": 0.85, "fuzz_color": [0.35, 0.5, 1.0],
                           "cloth": 1.0}, shading="Cloth"),
    material(5, "Brushed Steel", {"base_color": [0.62, 0.63, 0.65], "metallic": 1.0, "roughness": 0.34,
                                  "anisotropy": 0.85}),
    material(6, "Wax", {"base_color": [0.88, 0.62, 0.36], "roughness": 0.38, "subsurface_color": [1.0, 0.55, 0.3],
                        "subsurface": 1.0}, shading="Subsurface", subsurface=12.0),
]


def main():
    files = json.loads(forest.get(f"https://api.polyhaven.com/files/{SKY}"))
    forest.download(files["hdri"]["4k"]["hdr"], OUT / "sky.hdr")
    step = 1.12
    balls = [{"name": known["name"], "shape": "sphere", "material": known["id"], "scale": [0.5, 0.5, 0.5],
              "position": [(i - (len(MATERIALS) - 1) / 2) * step, 0.5, 0]} for i, known in enumerate(MATERIALS)]
    scene = {
        "version": 10, "name": "Materials", "view": {"from": [0, 0.95, 4.1], "to": [0, 0.5, 0]},
        "world": {"fog": 0, "exposure": 1.0, "film_tone": True, "contrast": 1.08, "bloom": 0.1},
        "objects": [
            {"name": "Sky", "shape": "sky", "sky": {"source": "hdri", "file": "sky.hdr", "strength": 1.0, "turn": 90,
                                                     "background": False}},
            {"name": "Floor", "shape": "plane", "scale": [60, 1, 60], "color": [0.05, 0.055, 0.06], "roughness": 0.3},
            *balls,
        ],
        "materials": MATERIALS,
    }
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "Materials.json").write_text(json.dumps(scene, indent=1))


if __name__ == "__main__":
    main()
