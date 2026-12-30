"""Builds the character of the shooter: target/shooter/hero/hero.gltf, with a piece for standing
and one for each step of walking, aiming a pistol.

The body starts from the base mesh, shapes, skeleton and eyes of MakeHuman
(https://github.com/makehumancommunity/makehuman), which are CC0. The clothes, the gear, the skin
and the poses are made here, and the cloth and leather come from https://polyhaven.com (CC0).
"""

import json
import math
import random
import struct

from PIL import Image, ImageDraw, ImageFilter

import forest

MAKEHUMAN = ("https://raw.githubusercontent.com/makehumancommunity/makehuman/"
             "a8bc2d54ff0ac92e78ff71431b1023eda42bf482/makehuman/data/")
# How far the body is from the average towards each shape.
SHAPES = {"caucasian-male-young": 1.0, "universal-male-young-averagemuscle-averageweight": 0.45,
          "universal-male-young-maxmuscle-averageweight": 0.55}
WALK_FRAMES = 16


def fetch(path, folder):
    file = folder / "makehuman" / path.split("/")[-1]
    if not file.exists():
        print("downloading", file.name)
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(forest.get(MAKEHUMAN + path))
    return file.read_bytes()


# --- vectors and turns
def add(a, b): return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
def sub(a, b): return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
def mul(a, s): return [a[0] * s, a[1] * s, a[2] * s]
def dot(a, b): return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
def cross(a, b): return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
def norm(a): return mul(a, 1 / (math.sqrt(dot(a, a)) or 1))


def around(axis, angle):
    """A turn around an axis, as a 3x3 matrix."""
    x, y, z = norm(axis)
    c, s = math.cos(angle), math.sin(angle)
    t = 1 - c
    return [[t * x * x + c, t * x * y - s * z, t * x * z + s * y],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c]]


def between(a, b):
    """The shortest turn that makes `a` point like `b`."""
    a, b = norm(a), norm(b)
    axis = cross(a, b)
    if dot(axis, axis) < 1e-12:
        return around([1, 0, 0], 0)
    return around(axis, math.acos(max(-1, min(1, dot(a, b)))))


def turn(m, v): return [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
def times(a, b): return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


class Body:
    def __init__(self, folder):
        self.points, self.uvs, self.faces, self.groups = [], [], [], {}
        group = None
        for line in fetch("3dobjs/base.obj", folder).decode().splitlines():
            part = line.split()
            if not part:
                continue
            if part[0] == "v":
                self.points.append([float(v) for v in part[1:4]])
            elif part[0] == "vt":
                self.uvs.append([float(part[1]), 1 - float(part[2])])
            elif part[0] == "g":
                group = part[1]
            elif part[0] == "f":
                corners = [tuple(int(i) - 1 for i in c.split("/")) for c in part[1:]]
                self.groups.setdefault(group, set()).update(c[0] for c in corners)
                if group == "body":
                    self.faces.append(corners)
        for shape, amount in SHAPES.items():
            for line in fetch(f"targets/macrodetails/{shape}.target", folder).decode().splitlines():
                part = line.split()
                if len(part) == 4 and not line.startswith("#"):
                    point = self.points[int(part[0])]
                    for i in range(3):
                        point[i] += float(part[i + 1]) * amount
        # From decimeters around the middle of the body to meters above the floor.
        floor = min(self.points[i][1] for i in self.groups["body"])
        self.points = [[p[0] / 10, (p[1] - floor) / 10, p[2] / 10] for p in self.points]

        rig = json.loads(fetch("rigs/default.mhskel", folder))
        middle = lambda name: mul([sum(c) for c in zip(*(self.points[i] for i in rig["joints"][name]))],
                                  1 / len(rig["joints"][name]))
        self.bones = {name: (middle(b["head"]), middle(b["tail"]), b["parent"])
                      for name, b in rig["bones"].items()}
        self.weights = {}
        for bone, list_ in json.loads(fetch("rigs/default_weights.mhw", folder))["weights"].items():
            for vertex, weight in list_:
                self.weights.setdefault(vertex, []).append((bone, weight))

    def bone_of(self, vertex):
        return max(self.weights.get(vertex, [("root", 1)]), key=lambda pair: pair[1])[0]

    def eyes(self, folder):
        """The eyes, fitted to the face: points, uvs and faces."""
        points = []
        lines = fetch("eyes/low-poly/low-poly.mhclo", folder).decode().splitlines()
        scales, fitting = [], False
        for line in lines:
            part = line.split()
            if not part or part[0] == "#":
                continue
            if part[0] in ("x_scale", "y_scale", "z_scale"):
                a, b, unit = int(part[1]), int(part[2]), float(part[3])
                axis = "xyz".index(part[0][0])
                scales.append((axis, abs(self.points[a][axis] - self.points[b][axis]) * 10 / unit))
            elif part[0] == "verts":
                fitting = True
            elif fitting and len(part) == 1:
                points.append(list(self.points[int(part[0])]))
            elif fitting and len(part) == 9:
                corners = [self.points[int(v)] for v in part[:3]]
                point = [sum(float(part[3 + k]) * corners[k][i] for k in range(3)) for i in range(3)]
                for axis, scale in scales:
                    point[axis] += float(part[6 + axis]) * scale / 10
                points.append(point)
        uvs, faces = [], []
        for line in fetch("eyes/low-poly/low-poly.obj", folder).decode().splitlines():
            part = line.split()
            if part[:1] == ["vt"]:
                uvs.append([float(part[1]), 1 - float(part[2])])
            elif part[:1] == ["f"]:
                faces.append([tuple(int(i) - 1 for i in c.split("/")) for c in part[1:]])
        return points, uvs, faces


def reach(start, goal, upper, lower, towards):
    """Where the elbow is when an arm of two lengths reaches from `start` to `goal`."""
    way = sub(goal, start)
    far = min(math.sqrt(dot(way, way)), upper + lower - 1e-4)
    way = norm(way)
    along = (upper**2 - lower**2 + far**2) / (2 * far)
    out = norm(sub(towards, mul(way, dot(towards, way))))
    return add(start, add(mul(way, along), mul(out, math.sqrt(max(0, upper**2 - along**2)))))


def pose(body, phase):
    """Where each bone takes the points around it: a turn and a shift. `phase` is how far a step
    has got, or None while standing."""
    bones = body.bones
    head = lambda name: bones[name][0]
    goals = {}
    walking = phase is not None
    for side, s, offset in (("L", 1, 0.0), ("R", -1, math.pi)):
        if walking:
            a = phase + offset
            hip = -0.48 * math.sin(a) - 0.06
            knee = 0.12 + 0.95 * max(0.0, math.cos(a)) ** 2
            foot = -0.15 * math.cos(a)
        else:
            hip, knee, foot = -0.04, 0.08, 0.0
        goals[f"upperleg01.{side}"] = around([1, 0, 0], hip)
        goals[f"lowerleg01.{side}"] = around([1, 0, 0], hip + knee)
        goals[f"foot.{side}"] = around([1, 0, 0], foot)

    # Both hands on the pistol in front of the chest.
    shoulder = head("upperarm01.R")[1]
    hands = {"R": [-0.04, shoulder - 0.09, 0.45], "L": [0.045, shoulder - 0.115, 0.43]}
    for side, s in (("L", 1), ("R", -1)):
        up, low, hand = f"upperarm01.{side}", f"lowerarm01.{side}", f"wrist.{side}"
        upper = math.dist(head(up), head(low))
        lower = math.dist(head(low), head(hand))
        elbow = reach(head(up), hands[side], upper, lower, [s * 0.8, -1, 0])
        goals[up] = between(sub(head(low), head(up)), sub(elbow, head(up)))
        goals[low] = between(sub(head(hand), head(low)), sub(hands[side], elbow))
        rest = sub(bones[f"finger3-1.{side}"][0], head(hand))
        goals[hand] = between(rest, [-s * 0.12, 0.0, 1])
    # Fingers curl around the grip.
    curls = {}
    for side, s in (("L", 1), ("R", -1)):
        for finger in range(2, 6):
            for joint in range(1, 4):
                curls[f"finger{finger}-{joint}.{side}"] = around([0, 1, 0], -s * 0.75)

    done = {}

    def place(name):
        if name in done:
            return done[name]
        start, _, parent = bones[name]
        if parent is None:
            turned, shift = around([1, 0, 0], 0), [0, 0, 0]
        else:
            turned, shift = place(parent)
        at = add(turn(turned, start), shift)
        if name in goals:
            turned = goals[name]
        elif name in curls:
            turned = times(curls[name], turned)
        done[name] = turned, sub(at, turn(turned, start))
        return done[name]

    for name in bones:
        place(name)
    if walking:
        bob = [0, 0.025 * abs(math.cos(phase)) - 0.02, 0]
        done = {name: (m, add(t, bob)) for name, (m, t) in done.items()}
    return done


def skin(body, placed, points, weights):
    out = []
    for point, pairs in zip(points, weights):
        total, sum_ = [0.0, 0.0, 0.0], 0.0
        for bone, weight in pairs:
            turned, shift = placed[bone]
            moved = turn(turned, point)
            for i in range(3):
                total[i] += (moved[i] + shift[i]) * weight
            sum_ += weight
        out.append(mul(total, 1 / sum_))
    return out


def normals(points, faces):
    out = [[0.0, 0.0, 0.0] for _ in points]
    for face in faces:
        a, b, c = points[face[0]], points[face[1]], points[face[2]]
        n = cross(sub(b, a), sub(c, a))
        if len(face) == 4:
            n = cross(sub(c, a), sub(points[face[3]], b))
        for i in face:
            out[i] = add(out[i], n)
    return [norm(n) for n in out]


def rounded_box(center, size, bevel, bone, n=10):
    """A soft box, such as a pack: points, faces and weights."""
    index, points, faces = {}, [], []
    half = mul(size, 0.5)

    def vertex(key):
        if key not in index:
            q = [(key[i] / n * 2 - 1) * half[i] for i in range(3)]
            inner = [max(bevel - half[i], min(half[i] - bevel, q[i])) for i in range(3)]
            d = norm(sub(q, inner))
            crease = 0.006 * math.sin(q[0] * 70 + q[1] * 23) * math.sin(q[1] * 55 + q[2] * 41)
            index[key] = len(points)
            points.append(add(center, add(inner, mul(d, bevel + crease))))
        return index[key]

    for axis in range(3):
        u, v = (axis + 1) % 3, (axis + 2) % 3
        for side in (0, n):
            for a in range(n):
                for b in range(n):
                    face = []
                    for da, db in ((0, 0), (1, 0), (1, 1), (0, 1)):
                        key = [0, 0, 0]
                        key[axis], key[u], key[v] = side, a + da, b + db
                        face.append(vertex(tuple(key)))
                    faces.append(face if side == n else face[::-1])
    return points, faces, [[(bone, 1.0)]] * len(points)


def boot(ankle):
    """The foot of a boot around an ankle: toes don't show through leather."""
    # How far along from the ankle, half the width, and the top.
    profile = [(-0.085, 0.012, 0.06), (-0.075, 0.04, 0.1), (-0.04, 0.054, 0.135), (0.02, 0.055, 0.125),
               (0.07, 0.057, 0.092), (0.12, 0.06, 0.072), (0.165, 0.052, 0.062), (0.19, 0.034, 0.048),
               (0.2, 0.008, 0.028)]
    seg, points, faces = 20, [], []
    for along, width, top in profile:
        for i in range(seg):
            a = i / seg * math.tau
            c, s = math.cos(a), math.sin(a)
            # Round above, and flat where the sole is.
            y = top / 2 * (1 + math.copysign(abs(s) ** (0.45 if s < 0 else 0.9), s))
            points.append([ankle[0] + width * math.copysign(abs(c) ** 0.8, c), y, ankle[2] + along])
    for j in range(len(profile) - 1):
        for i in range(seg):
            a, b = j * seg + i, j * seg + (i + 1) % seg
            faces.append([a, b, b + seg, a + seg])
    faces.append(list(range(seg))[::-1])
    faces.append([(len(profile) - 1) * seg + i for i in range(seg)])
    return points, faces


def skin_texture(body, path):
    """Paints a face onto the unfolded body: each face gets the color of where it is."""
    size = 2048
    chance = random.Random(3)
    image = Image.new("RGB", (size, size), (172, 124, 100))
    draw = ImageDraw.Draw(image)
    eye = body.bones["eye.L"][0]
    mouth = body.bones["oris05"][1]
    def cells(face, parts=8):
        """A face of the head in small cells, each with where it is, so that features are sharp."""
        points = [body.points[v] for v, _ in face]
        uvs = [body.uvs[t] for _, t in face]

        def at(values, a, b):
            low = [p + (q - p) * a for p, q in zip(values[0], values[1])]
            high = [p + (q - p) * a for p, q in zip(values[-1], values[2])]
            return [p + (q - p) * b for p, q in zip(low, high)]

        if len(face) != 4 or sum(p[1] for p in points) / len(points) < eye[1] - 0.2:
            yield [sum(c) / len(points) for c in zip(*points)], uvs
            return
        for i in range(parts):
            for j in range(parts):
                a, b, c, d = i / parts, j / parts, (i + 1) / parts, (j + 1) / parts
                yield (at(points, (a + c) / 2, (b + d) / 2),
                       [at(uvs, a, b), at(uvs, c, b), at(uvs, c, d), at(uvs, a, d)])

    for (x, y, z), uvs in (cell for face in body.faces for cell in cells(face)):
        color = [172, 124, 100]
        front = z > eye[2] - 0.035
        blend = lambda other, amount: [c + (o - c) * amount for c, o in zip(color, other)]
        if front and abs(y - mouth[1]) < 0.011 and abs(x) < 0.027:
            color = blend([142, 78, 72], 0.8)
        elif front and abs(y - eye[1] - 0.024 + 2.5 * (abs(x) - 0.034) ** 2) < 0.004 and 0.012 < abs(x) < 0.058:
            color = blend([52, 36, 26], 0.85)
        elif z > 0.02 and y < mouth[1] + 0.022:  # Stubble, fading out towards its edges.
            near = max(0.0, 1 - math.hypot(x / 0.075, (y - mouth[1] + 0.025) / 0.06))
            color = blend([96, 78, 70], min(0.4, near))
        polygon = [(u * size, v * size) for u, v in uvs]
        draw.polygon(polygon, fill=tuple(int(c) for c in color))
    image = image.filter(ImageFilter.GaussianBlur(2.2))
    pores = Image.effect_noise((size, size), 14).convert("L")
    image = Image.composite(image, Image.eval(image, lambda v: int(v * 0.82)),
                            pores.point(lambda v: 255 if v > 112 else 150))
    image.save(path, quality=92)


def region(body, face):
    """What covers a face of the body."""
    bones = [body.bone_of(v) for v, _ in face]
    bone = max(set(bones), key=bones.count)
    x, y, z = [sum(c) / len(face) for c in zip(*(body.points[v] for v, _ in face))]
    eye = body.bones["eye.L"][0]
    if y < 0.27:
        return "boots"
    if bone.startswith(("finger", "wrist", "metacarpal")):
        return "gloves"
    if bone.startswith(("upperleg", "lowerleg", "pelvis")) or y < body.bones["spine05"][0][1] + 0.03:
        return "trousers"
    if y > body.bones["neck01"][0][1] + 0.015 and abs(x) < 0.14:
        # Short hair: above the brow in front, and lower towards the back.
        line = eye[1] + 0.055 if z > eye[2] - 0.05 else eye[1] - 0.045 if z < 0.0 else eye[1] + 0.02
        ear = abs(x) > 0.066 and eye[1] - 0.06 < y < eye[1] + 0.025
        return "hair" if y > line and not ear else "skin"
    return "jacket"


def build(folder):
    """Writes hero.gltf to `folder`/hero, and returns where its pistol goes."""
    out = folder / "hero"
    out.mkdir(parents=True, exist_ok=True)
    body = Body(folder)
    skin_texture(body, out / "skin.jpg")
    (out / "eye.png").write_bytes(fetch("eyes/materials/brown_eye.png", folder))

    images, textures = [], []

    def image(uri):
        images.append({"uri": uri})
        textures.append({"source": len(images) - 1})
        return {"index": len(textures) - 1}

    def scanned(name):
        files = json.loads(forest.get(f"https://api.polyhaven.com/files/{name}"))
        maps = []
        for kind in ["Diffuse", "nor_gl"]:
            forest.download(files[kind]["1k"]["jpg"], out / f"{name}_{kind}.jpg")
            maps.append(image(f"{name}_{kind}.jpg"))
        return maps

    materials, made = [], {}

    def material(name, tint, rough, maps=None):
        entry = {"name": name, "pbrMetallicRoughness": {
            "baseColorFactor": [*tint, 1], "metallicFactor": 0, "roughnessFactor": rough}}
        if maps:
            entry["pbrMetallicRoughness"]["baseColorTexture"] = maps[0]
            if len(maps) > 1:
                entry["normalTexture"] = maps[1]
        made[name] = len(materials)
        materials.append(entry)

    denim, leather = scanned("denim_fabric"), scanned("brown_leather")
    wool = scanned("poly_wool_herringbone")
    material("skin", [1, 1, 1], 0.55, [image("skin.jpg")])
    material("eyes", [0.55, 0.75, 0.8], 0.15, [image("eye.png")])
    material("jacket", [0.30, 0.34, 0.20], 0.85, wool)
    material("trousers", [0.14, 0.14, 0.15], 0.9, denim)
    material("boots", [0.25, 0.19, 0.14], 0.55, leather)
    material("gloves", [0.10, 0.085, 0.07], 0.6, leather)
    material("hair", [0.06, 0.04, 0.025], 0.8, wool)
    material("vest", [0.3, 0.24, 0.16], 0.65, leather)
    material("belt", [0.09, 0.06, 0.04], 0.5, leather)
    material("pack", [0.36, 0.30, 0.19], 0.9, wool)

    # The parts: for each material, rest points, their weights, uvs and faces.
    parts = []
    body_normals = normals(body.points, [[v for v, _ in f] for f in body.faces])
    covers = [region(body, face) for face in body.faces]

    def part(name, faces, thickness, tiling, smooth=0, wrinkles=0.0):
        used = sorted({v for f in faces for v, _ in f})
        near = {v: set() for v in used}
        edges = {}
        for f in faces:
            for i, (v, _) in enumerate(f):
                near[v].update((f[i - 1][0], f[(i + 1) % len(f)][0]))
                edge = tuple(sorted((v, f[i - 1][0])))
                edges[edge] = edges.get(edge, 0) + 1
        rim = {}
        for (a, b), count in edges.items():
            if count == 1:
                rim.setdefault(a, set()).add(b)
                rim.setdefault(b, set()).add(a)
        average = lambda points, v, others: mul(
            [sum(c) for c in zip(points[v], points[v], *(points[n] for n in others))], 1 / (len(others) + 2))
        # Jagged edges along the faces are evened out. Parts that meet do this alike, so they
        # still meet: their edges also lie on the body.
        base = {v: body.points[v] for v in used}
        for _ in range(6):
            base.update({v: average(base, v, others) for v, others in rim.items()})
        points = {}
        for v in used:
            thick = min(thickness, 0.002) if v in rim else thickness
            thick *= 0.65 if v not in rim and near[v] & rim.keys() else 1
            p = base[v]
            fold = math.sin(p[1] * 130 + p[0] * 40) * math.sin(p[1] * 47 - p[2] * 90 + p[0] * 61)
            points[v] = add(p, mul(body_normals[v], thick + (0 if v in rim else wrinkles * fold)))
        inside = [v for v in used if v not in rim]
        for _ in range(smooth):
            points.update({v: average(points, v, near[v]) for v in inside})
        corners, new_faces = {}, []
        for f in faces:
            new_faces.append([corners.setdefault(c, len(corners)) for c in f])
        order = list(corners)
        parts.append((name, [points[v] for v, _ in order],
                      [body.weights.get(v, [("root", 1)]) for v, _ in order],
                      [mul([*body.uvs[t], 0], tiling)[:2] for _, t in order], new_faces))

    cover = lambda name: [f for f, c in zip(body.faces, covers) if c == name]
    part("skin", cover("skin"), 0.0, 1)
    part("jacket", cover("jacket"), 0.016, 9, 2, 0.004)
    part("trousers", cover("trousers"), 0.011, 9, 1, 0.003)
    part("boots", [f for f in cover("boots")
                   if sum(body.points[v][1] for v, _ in f) / len(f) > 0.085], 0.014, 5, 2)
    for side in "LR":
        points, faces = boot(body.bones[f"foot.{side}"][0])
        uvs = [[(p[0] + p[2]) * 5, p[1] * 5] for p in points]
        parts.append(("boots", points, [[(f"foot.{side}", 1.0)]] * len(points), uvs, faces))
    part("gloves", cover("gloves"), 0.003, 6)
    part("hair", cover("hair"), 0.008, 30, 1, 0.003)

    waist = body.bones["spine05"][0][1]
    chest = body.bones["neck01"][0][1]
    middle = lambda f: [sum(c) / len(f) for c in zip(*(body.points[v] for v, _ in f))]
    torso = [f for f, c in zip(body.faces, covers) if c in ("jacket", "trousers")
             and not body.bone_of(f[0][0]).startswith(("upperarm", "lowerarm", "upperleg", "lowerleg"))]
    part("vest", [f for f in torso if waist + 0.09 < middle(f)[1] < chest - 0.07
                  and abs(middle(f)[0]) < 0.15], 0.036, 4, 3)
    part("belt", [f for f in body.faces if waist - 0.015 < middle(f)[1] < waist + 0.035
                  and abs(middle(f)[0]) < 0.24
                  and not body.bone_of(f[0][0]).startswith(("lowerarm", "wrist", "finger"))], 0.028, 5, 1)

    def box(name, center, size, bevel, bone):
        points, faces, weights = rounded_box(center, size, bevel, bone)
        uvs = [[(p[0] + p[2]) * 5, p[1] * 5] for p in points]
        parts.append((name, points, weights, uvs, faces))

    back = min(p[2] for p, i in zip(body.points, range(len(body.points)))
               if i in body.groups["body"] and waist + 0.2 < p[1] < chest - 0.1)
    box("pack", [0, chest - 0.22, back - 0.095], [0.29, 0.38, 0.17], 0.06, "spine02")
    box("belt", [0, chest - 0.34, back - 0.19], [0.2, 0.13, 0.06], 0.025, "spine02")
    box("pack", [0, chest - 0.01, back - 0.075], [0.33, 0.1, 0.12], 0.048, "spine02")
    hip = body.bones["upperleg01.R"][0]
    box("belt", [hip[0] - 0.1, hip[1] - 0.09, 0.0], [0.05, 0.17, 0.09], 0.02, "upperleg01.R")
    box("vest", [0.13, waist + 0.02, -0.11], [0.09, 0.1, 0.06], 0.02, "spine05")

    eye_points, eye_uvs, eye_faces = body.eyes(folder)
    corners, faces = {}, []
    for f in eye_faces:
        faces.append([corners.setdefault(c, len(corners)) for c in f])
    order = list(corners)
    parts.append(("eyes", [eye_points[v] for v, _ in order], [[("head", 1.0)]] * len(order),
                  [eye_uvs[t] for _, t in order], faces))

    data, views, accessors = bytearray(), [], []

    def accessor(values, code, kind, component, count, bounds=None):
        packed = struct.pack(f"<{len(values)}{code}", *values)
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(packed)})
        data.extend(packed)
        entry = {"bufferView": len(views) - 1, "componentType": component, "count": count, "type": kind}
        if bounds:
            entry.update(min=bounds[0], max=bounds[1])
        accessors.append(entry)
        return len(accessors) - 1

    shared = []
    for _, points, _, uvs, faces in parts:
        indices = [f[i] for f in faces for k in range(1, len(f) - 1) for i in (0, k, k + 1)]
        shared.append((accessor([v for uv in uvs for v in uv], "f", "VEC2", 5126, len(uvs)),
                       accessor(indices, "I", "SCALAR", 5125, len(indices))))

    frames = [None] + [math.tau * i / WALK_FRAMES for i in range(WALK_FRAMES)]
    meshes, grip = [], None
    for phase in frames:
        placed = pose(body, phase)
        primitives = []
        for (name, points, weights, _, faces), (uv, index) in zip(parts, shared):
            moved = skin(body, placed, points, weights)
            # Where the uvs split a point, both halves get the same normal.
            same, key = {}, []
            for p in points:
                key.append(same.setdefault(tuple(p), len(same)))
            welded = [None] * len(same)
            for p, k in zip(moved, key):
                welded[k] = p
            smooth = normals(welded, [[key[i] for i in f] for f in faces])
            bounds = [[min(p[i] for p in moved) for i in range(3)], [max(p[i] for p in moved) for i in range(3)]]
            primitives.append({"material": made[name], "indices": index, "attributes": {
                "POSITION": accessor([v for p in moved for v in p], "f", "VEC3", 5126, len(moved), bounds),
                "NORMAL": accessor([v for k in key for v in smooth[k]], "f", "VEC3", 5126, len(moved)),
                "TEXCOORD_0": uv}})
        meshes.append({"primitives": primitives})
        if grip is None:
            turned, shift = placed["wrist.R"]
            wrist = add(turn(turned, body.bones["wrist.R"][0]), shift)
            grip = add(wrist, [0.015, 0.012, 0.085])

    (out / "hero.bin").write_bytes(data)
    (out / "hero.gltf").write_text(json.dumps({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": list(range(len(frames)))}],
        "nodes": [{"name": f"Hero {i}", "mesh": i} for i in range(len(frames))],
        "meshes": meshes, "materials": materials, "textures": textures, "images": images,
        "buffers": [{"uri": "hero.bin", "byteLength": len(data)}],
        "bufferViews": views, "accessors": accessors,
    }))
    return [round(v, 4) for v in grip]
