"""Makes target/city/city.json, a modern city on a canal with towers, trees, people and a monorail.

    pip install bpy meshoptimizer numpy pillow scipy
    git clone --depth 1 --filter=blob:none --no-checkout \\
        https://github.com/microsoft/Microsoft-Rocketbox target/rocketbox
    cd docs/city
    python3 fetch.py && python3 build.py && python3 plants.py && python3 people.py && python3 compose.py
    cd ../.. && cargo run --release -- --open target/city/city.json

The buildings are modelled here. Plants and surfaces are from Poly Haven (CC0), the people from Microsoft Rocketbox
(MIT). city-1.json to city-5.json are the same city for one camera each, with fewer people, for graphics cards with
little memory: --reference --open target/city/city-1.json --camera Promenade
"""

import json, math, random
from pathlib import Path
import numpy as np
from fetch import OUT
from build import CANAL, rail_path

rnd = random.Random(5)
files = []
objs = []
lamps = []


def file(n, kind="model"):
    if not any(f["name"] == n for f in files):
        files.append(dict(id=len(files) + 1, kind=kind, name=n, file=n))
    return n


PIECES = {}


def pieces(n):
    if n not in PIECES:
        import struct

        b = (OUT / f"{n}.glb").read_bytes()
        l = struct.unpack("<I", b[12:16])[0]
        PIECES[n] = [x["name"] for x in json.loads(b[20 : 20 + l])["nodes"]]
    return PIECES[n]


def put(model, at, turn=0.0, size=1.0, name=None, folder=None, piece=0, **more):
    o = dict(
        name=name or model.replace("-", " ").title(),
        shape="model",
        model=file(model + ".glb"),
        position=[round(float(v), 3) for v in at],
        rotation=[0, round(float(turn), 1), 0],
        scale=[round(float(size), 3)] * 3,
        body="none",
        **more,
    )
    if piece:
        o["piece"] = piece
    if folder:
        o["folder"] = folder
    objs.append(o)
    return o


def spots(model):
    return json.loads((OUT / f"{model}.spots.json").read_text())


def lamp(at, power, reach, folder="Lights", color=(1, 0.72, 0.42), size=0.12):
    lamps.append(at)
    objs.append(
        dict(
            name="Lamp",
            shape="lamp",
            position=[round(float(v), 3) for v in at],
            scale=[0.05] * 3,
            color=list(color),
            power=power,
            reach=reach,
            light_size=size,
            folder=folder,
        )
    )


def rot(p, turn):
    a = math.radians(turn)
    return np.array([p[0] * math.cos(a) + p[2] * math.sin(a), p[1], -p[0] * math.sin(a) + p[2] * math.cos(a)])


def shrub(at, turn, s, folder, tall=True):
    k = rnd.random()
    if k < 0.42:
        put("shrub-broad", at, turn, s * rnd.uniform(0.8, 1.2), "Shrub", folder, rnd.randrange(4), sway=0.6)
    elif k < 0.62 and tall:
        put("shrub-tall", at, turn, s * rnd.uniform(0.6, 0.9), "Shrub", folder, rnd.randrange(7), sway=0.6)
    elif k < 0.85:
        put("shrub-fine", at, turn, s * rnd.uniform(0.8, 1.3), "Shrub", folder, rnd.randrange(3), sway=0.6)
    else:
        put("fern", at, turn, s * rnd.uniform(1.4, 2.0), "Fern", folder, rnd.randrange(4), sway=0.6)


TREE = [("tree-round", 1.0), ("tree-young", 1.0), ("tree-slim", 1.0)]


def building(model, at, turn=0.0, size=1.0, plants=True, lights=0, dense=1.0):
    n = pieces(model)
    f = model.replace("-", " ").title()
    put(model, at, turn, size, f, "Buildings")
    if len(n) > 1:
        put(model, at, turn, size, f + " Glass", "Buildings", 1, material=1)
    sp = spots(model)
    if plants:
        for q in sp.get("shrub", []):
            if rnd.random() < dense:
                p = rot(np.array(q["p"]) * size, turn) + at
                shrub(p, q["r"], q["s"] * size * 1.1, "Plants on Buildings")
        for q in sp.get("tree", []):
            p = rot(np.array(q["p"]) * size, turn) + at
            t, s = rnd.choice(TREE[:2])
            put(t, p, q["r"], s * q["s"] * rnd.uniform(0.5, 0.75), "Roof Tree", "Plants on Buildings", sway=0.6)
    for q in sp.get("lamp", [])[:]:
        if lights and q.get("f", 0) < lights:
            p = rot(np.array(q["p"]) * size, turn) + at
            lamp(p, 7 if q.get("f", 0) == 0 else 4, 9)


NORTH = 212


def nearest(objects, eye, cam, most):
    """A scene for one picture on a card with little memory: only the people closest to the camera, in front of it."""
    way = np.array(cam[2], float) - eye
    way /= np.linalg.norm(way)
    ahead = lambda o: float(np.dot(np.array(o["position"]) - eye, way))
    far = lambda o: float(np.linalg.norm(np.array(o["position"]) - eye))
    people = [o for o in objects if o.get("folder") == "People" and (cam[5] or ahead(o) > -2)]
    kept = sorted(people, key=far)[:most]
    return [o for o in objects if o.get("folder") != "People" or any(o is k for k in kept)]


def main(hour=17.2):
    F = "City"
    put("ground", [0, 0, 0], name="Ground", folder=F)
    for a, z in ((-12, -62), (8, -175)):
        x = CANAL(z)
        sl = math.degrees(math.atan2(7 / 62 * math.cos((z + 20) / 62), 1))
        put("bridge", [x, 0, z], 0, 1.0, "Bridge", F)
        [lamp([x + q, 0.6, z], 2, 5) for q in (-6, 6)]
    # Buildings along the canal
    building("terraces", [-41, 0, 4], 0, 1, lights=3)
    building("terraces", [150, 0, -62], 176, 1, dense=0.5)
    building("pavilion", [45, 0, -34], 82, 1, lights=1)
    for q in spots("pavilion")["table"]:
        p = rot(np.array(q["p"]), 82) + [45, 0, -34]
        put("table-set", p, q["r"], 1, "Table", "Furniture", 1)
        for k in range(3):
            a = q["r"] + k * 120 + rnd.uniform(-15, 15)
            d = rot(np.array([0, 0, 0.72]), a)
            put("table-set", p + d, a + 180, 1, "Chair", "Furniture", rnd.choice([0, 2]))
    building("diagrid-tower", [62, 0, -112], 10)
    building("garden-tower", [-54, 0, -188], 20, dense=0.8)
    building("fin-tower", [44, 0, -228], -25)
    building("twin-towers", [-6, 0, -372], 12)
    for m, x, z, t, s in (
        ("tower-setback", -112, -120, 10, 1.0),
        ("tower-twist", -118, -235, 0, 1.1),
        ("tower-wedge", 112, -70, -60, 1.0),
        ("tower-setback", 128, -170, 30, 1.15),
        ("tower-wedge", -82, -300, 40, 1.25),
        ("tower-twist", 104, -290, 10, 1.2),
        ("tower-wedge", -150, -60, 80, 1.1),
        ("tower-twist", 160, -90, 50, 0.9),
        ("tower-setback", -170, -330, 5, 1.4),
        ("tower-wedge", 60, -400, 120, 1.5),
        ("tower-twist", -90, -440, 30, 1.5),
        ("tower-setback", 170, -420, 60, 1.5),
        ("tower-wedge", -230, -190, 200, 1.3),
        ("tower-setback", 240, -280, 15, 1.3),
        ("tower-twist", -20, -520, 70, 1.7),
        ("tower-setback", 110, -560, 0, 1.8),
        ("tower-wedge", -220, -520, 20, 1.7),
        ("tower-twist", 260, -520, 0, 1.6),
        ("tower-setback", -320, -380, 35, 1.5),
        ("tower-twist", 330, -380, 12, 1.4),
    ):
        put(m, [x, 0, z], t, s, m.replace("-", " ").title(), "Skyline")
    put("monorail-track", [0, 0, -128], 0, 1, "Monorail Track", F)
    k = rail_path(401)
    i = int(np.argmin(abs(k[:, 0] - 19)))
    d = k[i + 1] - k[i - 1]
    put("monorail-train", k[i] + [0, 0, -128], math.degrees(math.atan2(-d[2], d[0])) + 180, 1, "Monorail Train", F)
    for p, t, s in (([-9, 29, -58], 62, 1.15), ([24, 58, -150], 115, 1.15), ([-30, 92, -230], 40, 1.2)):
        put("air-taxi", p, t, s, "Air Taxi", F)
    # Trees and beds along both promenades
    beds = []
    for g in (-1, 1):
        for n, z in enumerate(np.arange(22, -300, -19.5)):
            if g > 0 and -52 < z < -16:
                pass
            x = CANAL(z) + g * (8.5 + 11.2)
            sl = math.degrees(math.atan(7 / 62 * math.cos((z + 20) / 62)))
            near = z > -130
            if abs(z + 62) < 5 or abs(z + 175) < 5:
                continue
            put("planter", [x, 0, z], sl, 1, "Planter", F)
            beds.append((x, z, sl))
            t, s = (
                ("tree-canopy", rnd.uniform(0.44, 0.54))
                if n % 2 == 0
                else (rnd.choice(["tree-round", "tree-slim", "tree-young"]), rnd.uniform(1.0, 1.25))
            )
            put(t, [x, 0.38, z], rnd.uniform(0, 360), s, "Tree", "Trees", sway=0.6)
            for q in range((420 if z > -25 and g < 0 else 130) if near and z > -90 else 0):
                v = rnd.uniform(-5.4, 5.4)
                w = 1.62 * min(1, math.sqrt(max(0, 1 - max(0, abs(v) - 3.75) ** 2 / 1.65**2)))
                p = rot(np.array([rnd.uniform(-w, w), 0.40, v]), sl) + [x, 0, z]
                put(
                    "grass",
                    p,
                    rnd.uniform(0, 360),
                    rnd.uniform(0.28, 0.6),
                    "Grass",
                    "Grass",
                    rnd.randrange(5),
                    sway=0.6,
                )
            for q in range(44 if near else 12):
                u, v = rnd.uniform(-1, 1), rnd.uniform(-1, 1)
                p = rot(np.array([u * 1.25, 0.40, v * 5.1]), sl) + [x, 0, z]
                r = rnd.uniform(0, 360)
                c = rnd.random()
                if c < 0.34:
                    put("shrub-broad", p, r, rnd.uniform(0.5, 1.0), "Shrub", "Plants", rnd.randrange(4), sway=0.6)
                elif c < 0.55:
                    put("shrub-fine", p, r, rnd.uniform(0.6, 1.2), "Shrub", "Plants", rnd.randrange(3), sway=0.6)
                elif c < 0.75:
                    put("fern", p, r, rnd.uniform(1.0, 1.7), "Fern", "Plants", rnd.randrange(4), sway=0.6)
                elif c < 0.9:
                    put("flowers", p, r, rnd.uniform(0.8, 1.2), "Flowers", "Plants", rnd.randrange(7), sway=0.6)
                else:
                    put("periwinkle", p, r, rnd.uniform(1.0, 1.5), "Periwinkle", "Plants", rnd.randrange(6), sway=0.6)
            z2 = z - 9.75
            for off in (8.5 + 5.0,):
                lx = CANAL(z2) + g * off
                put("light-pole", [lx, 0, z2], (0 if g < 0 else 180) + sl, 1, "Light Pole", F)
                if z2 > -120:
                    lamp(
                        rot(np.array(spots("light-pole")["lamp"][0]["p"]), (0 if g < 0 else 180) + sl) + [lx, 0.24, z2],
                        14,
                        16,
                        size=0.3,
                    )
            for e in (-6, -2, 2, 6):
                zz = z2 + e
                put("bollard", [CANAL(zz) + g * 11.35, 0, zz], 0, 1, "Bollard", F)
    for _ in range(60):
        g = rnd.choice([-1, 1])
        z = rnd.uniform(-310, -70)
        x = CANAL(z) + g * rnd.uniform(31, 46)
        if (
            (g < 0 and z > -135 and x < -28)
            or (g > 0 and -140 < z < -85 and x > 36)
            or (abs(x + 54) < 30 and abs(z + 188) < 30)
            or (abs(x - 44) < 30 and abs(z + 228) < 30)
        ):
            continue
        t, s = rnd.choice([("tree-canopy", 0.5), ("tree-round", 1.3), ("tree-slim", 1.4)])
        put(t, [x, 0, z], rnd.uniform(0, 360), s * rnd.uniform(0.85, 1.15), "Tree", "Trees", sway=0.6)
    for q in spots("ground")["street"]:
        for d in (-9, 0, 9):
            if rnd.random() < 0.85:
                t, s = rnd.choice([("tree-canopy", 0.45), ("tree-round", 1.3), ("tree-slim", 1.4)])
                put(
                    t,
                    np.array(q["p"]) + [rnd.uniform(-0.5, 0.5), 0, d + rnd.uniform(-2, 2)],
                    rnd.uniform(0, 360),
                    s * rnd.uniform(0.85, 1.15),
                    "Street Tree",
                    "Trees",
                    sway=0.6,
                )

    # People
    def person(n, x, z, t, clip, start=None, y=0.0):
        put(
            n,
            [x, y + 0.92, z],
            t,
            1,
            n.replace("-", " ").title(),
            "People",
            animator=dict(clip=clip, start=rnd.uniform(0, 1.2) if start is None else start, in_place=True),
        )

    WALK = ["woman-walking", "woman-casual", "woman-phone", "man-suit", "man-casual", "man-young", "man-older"]
    c = CANAL
    person("woman-casual", c(2) - 14.3, 1.6, 6, "Walk", 0.35)
    person("man-suit", c(-4) - 12.6, -5.5, 186, "Walk", 0.5)
    person("woman-walking", c(-5) - 13.3, -6.2, 182, "Walk", 0.9)
    person("woman-phone", c(-7) - 11.7, -7.5, -80, "Phone", 2.0)
    person("woman-dress", c(-11) - 15.2, -11.5, 70, "Talk", 1.0)
    person("man-casual", c(-11) - 14.0, -11.0, -105, "Talk", 0.6)
    person("man-young", c(-20) - 13.2, -21, 184, "Walk", 0.2)
    person("woman-casual", c(-20) - 12.5, -21.4, 182, "Walk", 0.75)
    person("woman-runner", c(-30) - 12.9, -31, 2, "Run", 0.3)
    person("woman-phone", c(-16) - 11.9, -16.5, 95, "Phone", 2.0)
    person("man-older", c(-37) - 14, -38, 160, "Idle", 1.0)
    person("woman-dress", c(-62) - 2.0, -62.4, 10, "Idle", 1.0, 1.5)
    person("man-casual", c(-62) - 0.9, -62.7, -20, "Talk", 2.0, 1.55)
    person("man-suit", c(-62) + 6, -61.5, 90, "Walk", 0.1, 0.72)
    for _ in range(46):
        g = rnd.choice([-1, 1])
        z = rnd.uniform(-44, -250) if g < 0 else rnd.uniform(8, -240)
        off = rnd.choice([rnd.uniform(12, 15.8), rnd.uniform(23.4, 29)])
        n = rnd.choice(WALK)
        t = rnd.choice([0, 180]) + rnd.uniform(-14, 14)
        person(n, c(z) + g * off, z, t, "Walk" if n != "woman-dress" else "Idle")
    for _ in range(22):
        x, z = rnd.uniform(24, 74), rnd.uniform(-76, 14)
        if abs(x - 45) < 15 and abs(z + 34) < 23 or math.hypot(x - 27.5, z - 5.5) < 9:
            continue
        person(rnd.choice(WALK), x, z, rnd.uniform(0, 360), "Walk")
    for n, x, z, t, k in (
        ("woman-casual", 29.5, -3.5, -160, "Walk"),
        ("man-young", 30.6, -4.0, -158, "Walk"),
        ("woman-dress", 35.5, -9, 40, "Talk"),
        ("man-casual", 36.4, -8.2, -140, "Talk"),
        ("man-older", 27.5, -12, 120, "Walk"),
        ("woman-phone", 38.5, -4, -60, "Phone"),
    ):
        person(n, x, z, t, k)
    for _ in range(9):
        a = rnd.uniform(0, 360)
        p = rot(np.array([rnd.uniform(-14, 14), 0, rnd.uniform(-2, 8)]), 82) + [45, 0, -34]
        person(rnd.choice(["woman-dress", "man-casual", "man-suit"]), p[0], p[2], a, "Talk", y=0.14)
    cam = lambda n, at, to, mm, f=8.0, **k: cams.append((n, at, to, mm, f, k))
    cams = []
    cam("Promenade", [c(9) - 15.6, 1.7, 9.5], [c(-60) - 9, 10.5, -62], 22)
    cam("Terraces and Canal", [c(-50) + 13, 3.2, -44], [-36, 15, -86], 22)
    cam("From Above", [36, 58, 52], [-3, 24, -118], 24)
    cam("Pavilion", [27.5, 1.65, 5.5], [43, 5.2, -32], 22)
    cam("Bridge, 360°", [c(-62), 3.15, -60.9], [c(-90), 3.15, -100], 22, panorama=True)
    out = []
    for n, a, b, mm, f, k in cams:
        d = np.array(b, float) - a
        yaw = math.degrees(math.atan2(-d[0], -d[2]))
        pitch = math.degrees(math.atan2(d[1], math.hypot(d[0], d[2])))
        out.append(
            dict(
                name=n,
                shape="camera",
                position=[round(float(v), 3) for v in a],
                rotation=[round(pitch, 2), round(yaw, 2), 0],
                focal_length=mm,
                f_stop=f,
                straight=n not in ("From Above",) and not k,
                folder="Cameras",
                **k,
            )
        )
    head = [
        dict(
            name="Sun",
            shape="sun",
            power=3.2,
            daylight=dict(
                city="Singapore",
                latitude=1.35,
                longitude=103.82,
                utc_offset=8.0,
                year=2027,
                month=3,
                day=21,
                hour=hour,
                north=NORTH,
            ),
        ),
        dict(name="Sky", shape="sky", sky=dict(source="physical")),
    ]
    # Nobody walks through somebody else, or right in front of the first camera.
    eye = np.array(cams[0][1], float)
    kept = []
    for o in [o for o in objs if o.get("folder") == "People"]:
        p = np.array(o["position"])
        near = [k for k in kept if np.linalg.norm(p - np.array(k["position"])) < 1.05]
        if np.linalg.norm(p - eye) < 8 or (near and o["animator"]["clip"] == "Walk"):
            objs.remove(o)
        else:
            kept.append(o)
    objs.sort(key=lambda o: o.get("folder") != "People")
    allo = head + out + objs
    folders = []
    for o in allo:
        if o.get("folder") and o["folder"] not in folders:
            folders.append(o["folder"])
    glass = dict(
        id=1,
        name="Clear Glass",
        source=dict(
            nodes=dict(
                graph=dict(
                    blend="Translucent",
                    roomy=True,
                    two_sided=True,
                    nodes=[
                        dict(
                            id=1,
                            kind="Material",
                            place=[0, 0],
                            settings=dict(base_color=[0.85, 0.93, 0.93], roughness=0.02, opacity=0.08),
                        )
                    ],
                    wires=[],
                )
            )
        ),
    )
    world = dict(
        fog=0.00055,
        fog_height=120,
        exposure=0.95,
        film_tone=True,
        contrast=1.12,
        saturation=1.08,
        bloom=0.18,
        clouds=0.35,
        cloud_height=1400,
    )
    base = dict(
        version=10,
        name="Sci-Fi City",
        world=world,
        objects=allo,
        materials=[glass],
        files=files,
        object_folders=folders,
    )
    for o in out:
        a = np.array(o["position"])
        i = [x[0] for x in cams].index(o["name"])
        f = dict(base)
        f["objects"] = nearest(allo, a, cams[i], 46)
        f["view"] = dict([("from", list(map(float, cams[i][1]))), ("to", list(map(float, cams[i][2])))])
        (OUT / f"city-{i+1}.json").write_text(json.dumps(f))
    (OUT / "city.json").write_text(
        json.dumps(
            {**base, "view": {"from": list(map(float, cams[0][1])), "to": list(map(float, cams[0][2]))}}, indent=0
        )
    )
    print(len(allo), "objects", len(files), "files", len(lamps), "lamps")


if __name__ == "__main__":
    main()
