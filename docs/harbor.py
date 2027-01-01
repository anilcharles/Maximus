"""Makes target/yard/Harbor.json, the scene that the website shows for water, mist and light.

A sailing ship at a pier in the evening. The models and the sky are from https://polyhaven.com, which are CC0. Needs Pillow.

    python3 docs/harbor.py
    cargo run --release -- --open target/yard/Harbor.json --with high+volumetrics
"""

import json

import forest
from yard import OUT, models

SKY = "belfast_sunset_puresky"


def main():
    models(["ship_pinnace", "modular_wooden_pier", "coast_land_rocks_02", "coast_rocks_05", "wine_barrel_01",
            "wooden_crate_02", "wooden_lantern_01", "ocean_buoy"])
    files = json.loads(forest.get(f"https://api.polyhaven.com/files/{SKY}"))
    forest.download(files["hdri"]["4k"]["hdr"], OUT / "harbor.hdr")
    objects = [
        {"name": "Sun", "shape": "sun", "rotation": [-9, 205, 0], "color": [1, 0.58, 0.3], "power": 4},
        {"name": "Sky", "shape": "sky", "sky": {"source": "hdri", "file": "harbor.hdr", "turn": 0, "strength": 0.9}},
        {"name": "Water", "shape": "water", "position": [0, 0, -150], "scale": [500, 1, 400],
         "color": [0.02, 0.06, 0.07], "roughness": 0.05, "sway": 0.35, "reach": 1.1},
        {"name": "Mist", "shape": "dust", "position": [2, 3.5, -6], "scale": [10, 3, 12], "color": [1, 0.8, 0.6],
         "power": 0.15, "reach": 2, "sway": 0.3},
    ]

    def put(name, file, place, turn=0, scale=1, **more):
        objects.append({"name": name, "shape": "model", "model": f"{file}/{file}.gltf", "position": place,
                        "rotation": [0, turn, 0], "scale": [scale] * 3, "body": "fixed", **more})

    put("Ship", "ship_pinnace", [9, 0, -21], 28)
    put("Pier", "modular_wooden_pier", [0, 0, 0])
    put("Far Pier", "modular_wooden_pier", [0, 0, -12])
    put("Barrel 1", "wine_barrel_01", [-0.7, 2.68, -2.2], 20)
    put("Barrel 2", "wine_barrel_01", [-0.75, 2.68, -3.1], 80)
    put("Crate", "wooden_crate_02", [0.8, 2.68, -4.2], 12)
    put("Lantern", "wooden_lantern_01", [0.8, 3.14, -4.2], 40)
    put("Rocks 1", "coast_land_rocks_02", [-7, -0.75, -9], 30, 1.3)
    put("Rocks 2", "coast_rocks_05", [-5, -0.3, -4], 100, 1.2)
    put("Buoy", "ocean_buoy", [-9, 0, -26], 0, 1.3)
    objects += [
        {"name": "Lantern Light", "shape": "lamp", "position": [0.8, 3.34, -4.2], "scale": [0.03] * 3,
         "color": [1, 0.55, 0.2], "power": 6, "reach": 8},
    ]
    scene = {
        "version": 10, "name": "Harbor", "view": {"from": [-0.55, 4.25, 3.7], "to": [2.6, 5.6, -14]},
        "world": {"fog": 0.0022, "fog_height": 12, "exposure": 0.8, "film_tone": True, "bloom": 0.2, "contrast": 1.16},
        "objects": objects,
    }
    (OUT / "Harbor.json").write_text(json.dumps(scene, indent=1) + "\n")


if __name__ == "__main__":
    main()
