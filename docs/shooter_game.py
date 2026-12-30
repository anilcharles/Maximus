"""Makes target/shooter/game.json, the forest that the shooter is played in, and
target/shooter/level.json, what stands in the way there.

    python3 docs/shooter_game.py
    cargo run --release -- --shooter

The firs, grass, ferns, rocks, the pistol and what the drones are built from are downloaded from
https://polyhaven.com, which are CC0. The character comes from docs/mixamo_hero.py, or from docs/hero.py. Needs Pillow.
"""

import json
import math
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import forest  # noqa: E402
import hero  # noqa: E402
import mixamo_hero  # noqa: E402
import scifi_buildings  # noqa: E402

OUT = Path(__file__).resolve().parent.parent / "target" / "shooter"
forest.OUT = OUT

# How far from the middle the player can walk. Beyond it the forest gets dense.
ARENA = 24.0
DRONES, BOLTS = 4, 12
PLANTS = ["fir_tree_01", "fir_sapling_medium", "fir_sapling", "grass_medium_01", "grass_medium_02",
          "fern_02", "rock_moss_set_01", "rock_moss_set_02", "dead_tree_trunk_02", "tree_stump_01",
          "dry_branches_medium_01"]
PROPS = ["service_pistol", "vintage_spacecraft_instrument", "portable_searchlight"]
# The parts that make a loaded pistol. The others in the file are the same ones taken apart.
PISTOL = ["pistol_a", "slide_a", "hammer_a", "trigger_a"]


def nodes(name):
    """The pieces of a downloaded model: their names, places and the boxes around them."""
    gltf = json.loads((OUT / name / f"{name}.gltf").read_text())
    found = []
    for index in gltf["scenes"][gltf.get("scene", 0)]["nodes"]:
        node = gltf["nodes"][index]
        boxes = [gltf["accessors"][p["attributes"]["POSITION"]]
                 for p in gltf["meshes"][node["mesh"]]["primitives"]]
        low = [min(box["min"][i] for box in boxes) for i in range(3)]
        high = [max(box["max"][i] for box in boxes) for i in range(3)]
        found.append((node["name"], node.get("translation", [0, 0, 0]), low, high))
    return found


def ball(radius, stretch=1.0, rows=8, seg=12):
    """A ball, or with `stretch` a bolt along z."""
    points, faces = [], []
    for j in range(rows + 1):
        t = math.pi * (j / rows * 0.98 + 0.01)
        for i in range(seg):
            a = i / seg * math.tau
            points.append([radius * math.sin(t) * math.cos(a), radius * math.sin(t) * math.sin(a),
                           -radius * stretch * math.cos(t)])
    for j in range(rows):
        for i in range(seg):
            a, b = j * seg + i, j * seg + (i + 1) % seg
            faces.append([a, b, b + seg, a + seg])
    faces.append(list(range(seg))[::-1])
    faces.append([rows * seg + i for i in range(seg)])
    return dict(text(points, faces), smooth=60)


def ring(radius, thick, seg=20, side=8):
    """A flat ring around y, such as the guard of a rotor."""
    points, faces = [], []
    for i in range(seg):
        a = i / seg * math.tau
        for j in range(side):
            b = j / side * math.tau
            far = radius + thick * math.cos(b)
            points.append([far * math.cos(a), thick * math.sin(b), far * math.sin(a)])
    for i in range(seg):
        for j in range(side):
            a, b = i * side + j, i * side + (j + 1) % side
            c, d = (i + 1) % seg * side + (j + 1) % side, (i + 1) % seg * side + j
            faces.append([a, b, c, d])
    return text(points, faces)


def bar(end, thick):
    """A square rod from the middle to `end`, which is level."""
    across = math.hypot(end[0], end[2])
    u = [end[2] / across * thick, 0, -end[0] / across * thick]
    points = [[p[0] + u[0] * s, p[1] + thick * t, p[2] + u[2] * s]
              for p in ([0, 0, 0], end) for s, t in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    faces = [[0, 1, 2, 3], [7, 6, 5, 4]]
    faces += [[i, i + 4, (i + 1) % 4 + 4, (i + 1) % 4] for i in range(4)]
    return text(points, faces)


def text(points, faces):
    """A mesh the way the editor writes it into a scene."""
    return dict(points=", ".join(" ".join(f"{v:.4f}" for v in p) for p in points),
                faces=", ".join(" ".join(map(str, f)) for f in faces), smooth=40)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    pieces = {name: forest.model(name, forest.MODELS.get(name)) for name in PLANTS}
    for name in PROPS:
        forest.model(name, None)
    forest.ground()
    chance = random.Random(11)
    objects = [{"name": "Ground", "shape": "model", "model": "ground/ground.gltf"}]
    blocks = []

    def put(name, piece, x, z, scale, sink=0.0, turn=None):
        turn = chance.uniform(0, 360) if turn is None else turn
        objects.append({
            "name": pieces[name][piece], "shape": "model", "model": f"{name}/{name}.gltf",
            "piece": piece, "position": [round(x, 3), round(forest.height(x, z) - sink, 3), round(z, 3)],
            "rotation": [0, round(turn, 1), 0], "scale": [round(scale, 3)] * 3,
        })

    def block(x, z, radius):
        blocks.append([round(x, 3), round(z, 3), round(radius, 3)])

    # The buildings go first, so that nothing grows out of them.
    outpost = scifi_buildings.build(OUT)
    layout, circles = outpost or ([], [])
    built = []
    for n, (name, x, z, turn, footprint) in enumerate(layout):
        # What stretches between places was modelled there, heights and all.
        ground = 0.0 if name in ("links", "props") else forest.height(x, z)
        objects.append({"name": f"Outpost {name}", "shape": "model", "model": "scifi/scifi.gltf",
                        "piece": n, "position": [x, round(ground, 3), z], "rotation": [0, turn, 0]})
        if not footprint:
            continue
        half_x, half_z = footprint
        c, s = math.cos(math.radians(turn)), math.sin(math.radians(turn))
        built.append((x, z, c, s, half_x, half_z))
        # What can't be walked through is circles, so a ring of them along the walls.
        for side in (-1, 1):
            for along, across, turned in ((half_x, half_z, False), (half_z, half_x, True)):
                steps = math.ceil(2 * along / 0.7)
                for i in range(steps + 1):
                    a, b = along * (2 * i / steps - 1), side * across
                    px, pz = (b, a) if turned else (a, b)
                    block(x + px * c + pz * s, z - px * s + pz * c, 0.55)
    for x, z, radius in circles:
        block(x, z, radius)

    def inside(x, z):
        return any(abs((x - a) * c - (z - b) * s) < half_x + 0.4
                   and abs((x - a) * s + (z - b) * c) < half_z + 0.4
                   for a, b, c, s, half_x, half_z in built)

    def view(x, z):
        """Between the start and the tower, where no tree may hide it."""
        return bool(outpost) and z < 2 and abs(x - (8 - z) * 2 / 96) < 5 + (2 - z) * 0.09

    def free(x, z, room):
        # The start stays clear.
        return not inside(x, z) and not view(x, z) and math.hypot(x, z - 8) > 4 + room and all(
            math.hypot(x - a, z - b) > radius + room for a, b, radius in blocks)

    def spot(low, high, room):
        while True:
            angle, far = chance.uniform(0, math.tau), math.sqrt(chance.uniform(low**2, high**2))
            x, z = far * math.cos(angle), far * math.sin(angle)
            if free(x, z, room):
                return x, z

    # Cover: fallen trunks, rocks and stumps.
    for x, z, turn in [(-6, 0, 24), (7, -7, 100), (2, -15, 170)]:
        put("dead_tree_trunk_02", 0, x, z, 1.2, 0.08, turn)
        a = math.radians(turn)
        for step in (-1.2, -0.4, 0.4, 1.2):
            block(x + math.cos(a) * step, z - math.sin(a) * step, 0.45)
    rocks = {name: nodes(name) for name in ["rock_moss_set_01", "rock_moss_set_02"]}
    for _ in range(22):
        name = chance.choice(list(rocks))
        piece, scale = chance.randrange(len(rocks[name])), chance.uniform(0.7, 1.3)
        _, _, low, high = rocks[name][piece]
        radius = max(high[0] - low[0], high[2] - low[2]) / 2 * scale * 0.8
        x, z = spot(3, ARENA - 1, radius + 0.8)
        put(name, piece, x, z, scale, 0.15)
        block(x, z, radius)
    for _ in range(6):
        x, z = spot(3, ARENA - 1, 1.2)
        put("tree_stump_01", 0, x, z, 1.1, 0.05)
        block(x, z, 0.5)

    # Firs: some to hide behind, and a wall of them around.
    for _ in range(16 if outpost else 34):
        x, z = spot(5, ARENA, 2.6)
        scale = chance.uniform(0.85, 1.2)
        put("fir_tree_01", 0, x, z, scale, 0.05)
        block(x, z, 0.35 * scale)
    placed, tries = [], 0
    while len(placed) < (90 if outpost else 180) and tries < 40000:
        tries += 1
        angle, far = chance.uniform(0, math.tau), chance.uniform(ARENA + 1.5, ARENA + 34)
        x, z = far * math.cos(angle), far * math.sin(angle)
        if view(x, z) or inside(x, z) or any(math.dist((x, z), other) < 2.8 for other in placed):
            continue
        placed.append((x, z))
        if chance.random() < 0.75:
            put("fir_tree_01", 0, x, z, chance.uniform(0.9, 1.4), 0.05)
        else:
            put("fir_sapling_medium", chance.randrange(3), x, z, chance.uniform(0.8, 1.4), 0.05)
    for _ in range(45):
        x, z = spot(5, ARENA + 6, 0.8)
        put("fir_sapling_medium", chance.randrange(3), x, z, chance.uniform(0.6, 1.0), 0.05)
    for _ in range(60):
        x, z = spot(3, ARENA + 5, 0.3)
        put("fir_sapling", chance.randrange(3), x, z, chance.uniform(0.6, 1.4), 0.03)
    for _ in range(350):
        x, z = spot(1, ARENA + 6, 0.1)
        put("fern_02", chance.randrange(4), x, z, chance.uniform(0.7, 1.4), 0.02)
    for _ in range(50):
        x, z = spot(2, ARENA, 0.1)
        put("dry_branches_medium_01", chance.randrange(3), x, z, chance.uniform(0.7, 1.3))

    # Poly Haven's medium grass, in patches.
    grass = [("grass_medium_01", i) for i, name in enumerate(pieces["grass_medium_01"])
             if "tiny" not in name]
    grass += [("grass_medium_02", i) for i in range(len(pieces["grass_medium_02"]))]
    count = 0
    while count < 8000:
        angle, far = chance.uniform(0, math.tau), (ARENA + 8) * math.sqrt(chance.random())
        x, z = far * math.cos(angle), far * math.sin(angle)
        if math.sin(x * 0.7 + 2) * math.cos(z * 0.6 + x * 0.3) + chance.uniform(-0.2, 1.4) < 0:
            continue
        if inside(x, z):
            continue
        count += 1
        put(*chance.choice(grass), x, z, chance.uniform(1.2, 2.2), 0.02)

    # What moves is put around the middle of the world: the game places it from there.
    def prop(group, name, piece, position, scale=1.0, rotation=(0, 0, 0)):
        objects.append({"name": f"{group}|{piece}", "shape": "model", "model": f"{name}/{name}.gltf",
                        "piece": piece, "position": list(position), "rotation": list(rotation),
                        "scale": [scale] * 3})

    def glow(group, mesh, color, strength, position=(0, 0, 0)):
        objects.append({"name": f"{group}|glow {len(objects)}", "shape": "cube", "mesh": mesh,
                        "position": list(position), "color": color, "glow": strength, "roughness": 1})

    # Your own Mixamo character where its files are there, else the built-in one.
    rig = mixamo_hero.build(OUT)
    grip = [0.0, 0.0, 0.0] if rig else hero.build(OUT)
    for frame in range(len(rig["hands"]) if rig else 1 + hero.WALK_FRAMES):
        # The character looks towards +z.
        objects.append({"name": f"hero {frame}|{frame}", "shape": "model", "model": "hero/hero.gltf",
                        "piece": frame, "position": [0, 0, 0]})

    def metal(group, mesh, position=(0, 0, 0)):
        objects.append({"name": f"{group}|metal {len(objects)}", "shape": "cube", "mesh": mesh,
                        "position": list(position), "color": [0.09, 0.09, 0.1], "metallic": True,
                        "roughness": 0.45})

    for index, (name, at, _, _) in enumerate(nodes("service_pistol")):
        if name.removeprefix("service_pistol_") in PISTOL:
            prop("gun", "service_pistol", index, at)
    glow("flash", ball(0.025, 2.0), [1.0, 0.7, 0.3], 40)
    for n in range(DRONES):
        # A drone looks towards +z.
        prop(f"drone {n}", "vintage_spacecraft_instrument", 0, (0, 0, 0), 2.0)
        prop(f"drone {n}", "portable_searchlight", 0, (0, -0.3, 0.08), 1.8)
        glow(f"drone {n}", ball(0.06), [1.0, 0.08, 0.03], 25, (0, -0.3, 0.32))
        # Four arms with rotors, so that it reads as something that flies.
        for x in (-0.6, 0.6):
            for z in (-0.45, 0.45):
                metal(f"drone {n}", bar([x, 0, z], 0.022))
                metal(f"drone {n}", ring(0.23, 0.018), (x, 0.06, z))
                metal(f"drone {n}", ring(0.04, 0.035), (x, 0.03, z))
                metal(f"drone {n}", bar([0.2, 0, 0.03], 0.006), (x, 0.08, z))
                metal(f"drone {n}", bar([-0.2, 0, -0.03], 0.006), (x, 0.08, z))
    for n in range(BOLTS):
        glow(f"bolt {n}", ball(0.05, 4.0), [1.0, 0.15, 0.05], 30)
    glow("spark", ball(0.07), [1.0, 0.75, 0.35], 30)

    lamps = [("muzzle", [1.0, 0.65, 0.3], 8)]
    lamps += [(f"drone {n}", [1.0, 0.15, 0.08], 5) for n in range(DRONES)]
    for name, color, reach in lamps:
        objects.append({"name": f"{name}|lamp", "shape": "lamp", "position": [0, -50, 0],
                        "color": color, "power": 2.0, "reach": reach, "scale": [0.01] * 3})

    # Late on a dusty day over the ruins, or a clear morning over the forest alone.
    sky = ({"sun_height": 14, "sun_strength": 3.6, "sun_color": [1.0, 0.66, 0.40],
            "zenith": [0.22, 0.30, 0.46], "horizon": [0.66, 0.48, 0.34], "haze": 0.16,
            "fog": 0.0045, "exposure": 1.5} if outpost else
           {"sun_height": 26, "sun_strength": 3.8, "sun_color": [1.0, 0.80, 0.55],
            "zenith": [0.30, 0.48, 0.80], "horizon": [0.60, 0.66, 0.66], "haze": 0.11,
            "fog": 0.014, "exposure": 1.3})
    scene = {
        "version": 2,
        "world": {"sun_direction": 200, **sky},
        "objects": objects,
    }
    (OUT / "game.json").write_text(json.dumps(scene))
    (OUT / "level.json").write_text(json.dumps({"arena": ARENA, "blocks": blocks, "grip": grip, "rig": rig}))
    print(len(objects), "objects in", OUT / "game.json")


if __name__ == "__main__":
    main()
