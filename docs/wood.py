"""Makes target/forest/Fir Wood.json, the scene that the website's page on procedural generation shows.

Two generators place everything but the ground, a trunk and a stump. The models are those of docs/forest.py.

    python3 docs/forest.py
    python3 docs/wood.py
    cargo run --release -- --open "target/forest/Fir Wood.json"
"""
import json

from forest import OUT


def things(name, model, pieces):
    return [{"object": {"name": name if pieces == 1 else f"{name} {piece + 1}", "shape": "model",
                        "model": f"{model}/{model}.gltf", "piece": piece}} for piece in range(pieces)]


def generator(name, seed, position, scale, layers):
    return {"name": name, "shape": "generator", "position": position, "scale": scale,
            "generation": {"seed": seed, "surface": "Ground", "layers": layers}}


def model(name, file, position, turn):
    return {"name": name, "shape": "model", "model": f"{file}/{file}.gltf", "piece": 0,
            "position": position, "rotation": [0, turn, 0]}


def main():
    # The ground of the forest, greener.
    ground = json.loads((OUT / "ground/ground.gltf").read_text())
    ground["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = [0.17, 0.25, 0.08, 1]
    (OUT / "ground/meadow.gltf").write_text(json.dumps(ground))
    grass = things("Tall grass", "grass_medium_01", 4) + things("Grass", "grass_medium_02", 3)
    wood = [
        {"name": "Firs", "things": things("Tall fir", "fir_tree_01", 1), "density": 9, "spacing": 2.3,
         "clearance": 0, "size": [0.55, 0.95], "slope": [0, 40], "sink": 0.05},
        {"name": "Young firs", "things": things("Young fir", "fir_sapling_medium", 3), "density": 15,
         "spacing": 1.3, "clearance": 0.7, "size": [0.6, 1.5], "slope": [0, 40]},
        {"name": "Mossy rocks", "things": things("Mossy rock", "rock_moss_set_01", 4)
         + things("Small rock", "rock_moss_set_02", 4), "density": 7, "spacing": 1.5, "clearance": 0.8,
         "size": [0.4, 1.1], "slope": [0, 60], "lean": 1, "sink": 0.1},
        {"name": "Ferns", "things": things("Fern", "fern_02", 4), "density": 260, "spacing": 0.5,
         "clearance": 0.3, "size": [1.1, 2.2], "coverage": 0.75, "patch": 5, "lean": 0.5, "solid": False},
        {"name": "Grass", "things": grass, "density": 1900, "spacing": 0.12, "clearance": 0.05,
         "size": [1.2, 2.4], "coverage": 0.8, "patch": 4, "lean": 0.5, "solid": False},
    ]
    meadow = [
        {"name": "Grass", "things": grass, "density": 1950, "spacing": 0.1, "clearance": 0,
         "size": [1.8, 3.4], "patch": 6, "lean": 0.5, "solid": False},
        {"name": "Flowers", "things": things("Celandine", "celandine_01", 5), "density": 60, "spacing": 0.3,
         "clearance": 0, "size": [1.2, 2], "coverage": 0.4, "patch": 5, "solid": False},
    ]
    scene = {
        "version": 10, "name": "Fir Wood",
        "view": {"from": [18.5, 7.2, 25.5], "to": [0.6, 2.9, 0]},
        "world": {"fog": 0.0025, "exposure": 1.6, "film_tone": True, "contrast": 1.08},
        "objects": [
            {"name": "Sun", "shape": "sun", "position": [-14, 16, 8], "rotation": [-34, -62, 0],
             "color": [1, 0.86, 0.68], "power": 5},
            {"name": "Sky", "shape": "sky", "sky": {"source": "physical"}},
            {"name": "Camera", "shape": "camera", "position": [25, 9, 35], "rotation": [-5, 35, 0]},
            model("Fallen Trunk", "dead_tree_trunk_02", [4.5, 0, 14.6], 60),
            model("Tree Stump", "tree_stump_01", [9.5, 0, 13.6], 20),
            {"name": "Ground", "shape": "model", "model": "ground/meadow.gltf"},
            generator("Meadow", 3, [3, 3, 2], [50, 14, 50], meadow),
            generator("Fir Wood", 7, [0, 3, 0], [26, 10, 26], wood),
        ],
    }
    (OUT / "Fir Wood.json").write_text(json.dumps(scene, indent=1) + "\n")


if __name__ == "__main__":
    main()
