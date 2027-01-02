"""Downloads the plants and surfaces of the city from Poly Haven (CC0) into target/city-cache."""

import json, urllib.request, concurrent.futures as cf
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
C = ROOT / "target" / "city-cache"
OUT = ROOT / "target" / "city"


def fetch(url, file):
    if not file.exists():
        file.parent.mkdir(parents=True, exist_ok=True)
        r = urllib.request.Request(url, headers={"User-Agent": "maximus-city"})
        b = urllib.request.urlopen(r, timeout=300).read()
        t = file.with_suffix(file.suffix + ".part")
        t.write_bytes(b)
        t.rename(file)
    return file


def info(n):
    return json.loads(fetch(f"https://api.polyhaven.com/files/{n}", C / "lists" / f"{n}.json").read_text())


MODELS = {
    "jacaranda_tree": "2k",
    "island_tree_01": "2k",
    "island_tree_02": "2k",
    "tree_small_02": "2k",
    "pachira_aquatica_01": "2k",
    "calathea_orbifolia_01": "1k",
    "anthurium_botany_01": "1k",
    "fern_02": "1k",
    "shrub_01": "1k",
    "shrub_02": "1k",
    "shrub_03": "1k",
    "shrub_04": "1k",
    "shrub_sorrel_01": "1k",
    "grass_medium_02": "1k",
    "grass_bermuda_01": "1k",
    "periwinkle_plant": "1k",
    "flower_gazania": "1k",
    "modular_street_seating": "1k",
    "outdoor_table_chair_set_01": "1k",
    "potted_plant_01": "1k",
    "searsia_lucida": "1k",
    "wild_rooibos_bush": "1k",
}
SURFACES = [
    "brushed_concrete",
    "clean_asphalt",
    "concrete_pavement",
    "concrete_pavement_02",
    "granite_tile",
    "granite_tile_03",
    "leafy_grass",
    "smooth_concrete_floor",
    "wood_floor_deck",
]


def model(n):
    f = info(n)["gltf"][MODELS[n]]["gltf"]
    jobs = [(f["url"], C / n / f"{n}.gltf")] + [(x["url"], C / n / p) for p, x in f["include"].items()]
    return jobs


def surf(n, res="2k"):
    i = info(n)
    out = []
    for m, s in (("Diffuse", "color"), ("nor_gl", "normal"), ("Rough", "roughness")):
        out.append((i[m][res]["jpg"]["url"], C / "surfaces" / f"{n}_{s}.jpg"))
    return out


if __name__ == "__main__":
    jobs = []
    for n in MODELS:
        jobs += model(n)
    for n in SURFACES:
        jobs += surf(n)
    with cf.ThreadPoolExecutor(8) as p:
        list(p.map(lambda j: fetch(*j), jobs))
    print("done")
