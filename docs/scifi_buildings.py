"""Models an abandoned, ruined sci-fi outpost for the shooter with Blender: a tower to steer by, a habitat block,
tanks, a launch gantry, a hangar, a landing pad, skybridges, pipes and things on the ground.

    python3 docs/scifi_buildings.py

writes target/shooter/scifi/scifi.gltf for the game, scifi.blend with them as they stand, and
preview.png. docs/shooter_game.py runs it and places the pieces; without Blender the forest is
built without them. The textures come from https://polyhaven.com (CC0).
"""

import json
import math
import os
import random
import shutil
import subprocess
import sys
from pathlib import Path

BLENDER = os.environ.get("BLENDER", "/Applications/Blender.app/Contents/MacOS/Blender")
# A material: Poly Haven's texture, a tint over it, and how many metres one round of it covers.
MATERIALS = {
    "concrete": ("concrete_wall_008", (0.75, 0.74, 0.70), 2.5),
    "panel": ("blue_metal_plate", (0.78, 0.68, 0.55), 2.0),
    "rust": ("rusty_metal_02", (0.85, 0.80, 0.75), 2.0),
    "plate": ("metal_plate", (0.45, 0.47, 0.50), 1.5),
    "green": ("green_metal_rust", (0.80, 0.85, 0.75), 2.0),
    "shutter": ("painted_metal_shutter", (0.60, 0.55, 0.45), 2.2),
    "roof": ("corrugated_iron_02", (0.60, 0.58, 0.55), 2.0),
}
# Half the width and half the depth of what can't be walked through, in the order of the pieces.
# The storeys on the ground are modelled smaller and then made this much bigger.
BASE = 1.5
# The scene, in the game's x and z: where each piece stands, how far it is turned, and half the
# width and depth of what can't be walked through there. The order is the order they are built in.
LAYOUT = [
    ("habitat", -19.0, -10.0, 40, (6.45, 4.95)),  # A stepped block of homes, to the left.
    ("landmark", 2.0, -88.0, 0, None),  # Far off and far taller than the rest, to steer by.
    ("hangar", 19.0, -9.0, -55, (6.6, 5.7)),
    ("silos", 13.0, -33.0, -15, (8.5, 4.5)),
    ("gantry", -19.0, -36.0, 20, (5.0, 5.0)),
    ("pad", 24.0, 14.0, 0, (5.0, 5.0)),
    ("links", 0.0, 0.0, 0, None),  # Skybridges and pipes, where they are.
    ("props", 0.0, 0.0, 0, None),  # Crates, barriers and rubble, where they are.
]
# Wrecks left on the road: x, z and how far each is turned.
WRECKS = [(-10.5, -17.0, 35), (9.0, -19.0, -70), (-14.0, 13.0, 110), (15.0, 4.0, 15)]
# Circles around the small things on the ground: x, z and how big.
PYLONS = [(-20.0, -23.0, 0.8), (-6.0, -36.0, 0.8), (1.0, -35.0, 0.8), (17.5, -21.0, 0.8)]
CRATES = [(-7.0, -4.0), (8.5, 1.0), (-12.0, 9.0), (6.0, -14.0), (-3.0, -22.0)]
BARRIERS = [(-4.0, -9.0, 15), (4.0, -6.0, -25), (11.0, 8.0, 80), (-10.0, 2.0, 100)]
CIRCLES = (PYLONS + [(x, z, 1.1) for x, z in CRATES]
           + [(x + math.cos(math.radians(t)) * d, z - math.sin(math.radians(t)) * d, 0.45)
              for x, z, t in BARRIERS for d in (-0.8, 0.0, 0.8)]
           + [(x + math.cos(math.radians(t)) * d, z - math.sin(math.radians(t)) * d, 1.2)
              for x, z, t in WRECKS for d in (-1.2, 1.2)])


def build(out):
    """(Where the pieces stand, the circles around small things), or None with the reason."""
    sys.path.insert(0, str(Path(__file__).parent))
    import forest  # Needs Pillow, which Blender hasn't.

    blender = shutil.which(BLENDER)
    if not blender:
        print(f"No sci-fi buildings, because there is no Blender at {BLENDER}")
        return None
    folder = Path(out) / "scifi"
    folder.mkdir(parents=True, exist_ok=True)
    for name, _, _ in MATERIALS.values():
        files = None
        for kind, short in [("Diffuse", "diff"), ("nor_gl", "nor")]:
            path = folder / f"{name}_{short}.jpg"
            if not path.exists():
                files = files or json.loads(forest.get(f"https://api.polyhaven.com/files/{name}"))
                forest.download(files[kind]["1k"]["jpg"], path)
    log = subprocess.run([blender, "-b", "--factory-startup", "--python-exit-code", "1", "-P",
                          __file__, "--", str(folder)], capture_output=True, text=True)
    if log.returncode or not (folder / "scifi.gltf").exists():
        print(log.stdout[-4000:], log.stderr[-4000:])
        sys.exit("Blender could not build the sci-fi buildings.")
    return LAYOUT, CIRCLES


# --- From here on inside Blender. z is up and a building's front looks towards -y.


class Kit:
    """Gathers the parts of one building."""

    def __init__(self, materials):
        self.materials = materials
        self.parts = []

    def mesh(self, points, faces, material, bevel=0.0):
        import bmesh
        import bpy

        shape = bmesh.new()
        made = [shape.verts.new(p) for p in points]
        for face in faces:
            shape.faces.new([made[i] for i in face])
        bmesh.ops.recalc_face_normals(shape, faces=shape.faces)
        if bevel:
            bmesh.ops.bevel(shape, geom=list(shape.edges), offset=bevel, segments=2,
                            affect="EDGES", profile=0.6, clamp_overlap=True)
        # Each face takes the texture flat from the side it mostly faces, at a real size.
        uv = shape.loops.layers.uv.new("UVMap")
        repeat = MATERIALS[material][2] if material in MATERIALS else 1.0
        shape.normal_update()
        for face in shape.faces:
            n = face.normal
            axis = max(range(3), key=lambda i: abs(n[i]))
            a, b = [i for i in range(3) if i != axis]
            for loop in face.loops:
                loop[uv].uv = (loop.vert.co[a] / repeat, loop.vert.co[b] / repeat)
        data = bpy.data.meshes.new("part")
        shape.to_mesh(data)
        shape.free()
        data.materials.append(self.materials[material])
        part = bpy.data.objects.new("part", data)
        bpy.context.scene.collection.objects.link(part)
        self.parts.append(part)
        return part

    def grow(self):
        """Makes what has been modelled so far bigger."""
        from mathutils import Matrix

        for part in self.parts:
            part.data.transform(Matrix.Scale(BASE, 4))

    def box(self, at, size, material, bevel=0.03, turn=0.0):
        """A box with rounded edges, `turn`ed about the upright axis through its middle."""
        x, y, z = (s / 2 for s in size)
        c, s = math.cos(turn), math.sin(turn)
        points = [(at[0] + px * c - py * s, at[1] + px * s + py * c, at[2] + pz)
                  for pz in (-z, z) for px, py in ((-x, -y), (x, -y), (x, y), (-x, y))]
        faces = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
        return self.mesh(points, faces, material, min(bevel, min(size) * 0.3))

    def tube(self, path, radius, material, sides=12, collars=True):
        """A round pipe along the path, with a flange at every bend and end."""
        from mathutils import Vector

        path = [Vector(p) for p in path]
        for a, b in zip(path, path[1:]):
            self.rod(a, b, radius, material, sides)
        if collars:
            for i, p in enumerate(path):
                along = (path[min(i + 1, len(path) - 1)] - path[max(i - 1, 0)]).normalized()
                self.rod(p - along * radius * 0.5, p + along * radius * 0.5, radius * 1.45,
                         "plate", sides)

    def rod(self, a, b, radius, material, sides=12, top=None):
        from mathutils import Vector

        a, b = Vector(a), Vector(b)
        along = (b - a).normalized()
        u = along.orthogonal().normalized()
        v = along.cross(u)
        points = []
        for end, r in ((a, radius), (b, radius if top is None else top)):
            for i in range(sides):
                t = math.tau * i / sides
                points.append(end + (u * math.cos(t) + v * math.sin(t)) * r)
        faces = [(i, (i + 1) % sides, (i + 1) % sides + sides, i + sides) for i in range(sides)]
        faces += [tuple(range(sides))[::-1], tuple(range(sides, 2 * sides))]
        return self.mesh(points, faces, material)

    def wall(self, start, end, bottom, top, material="panel", openings=(), cell=(1.15, 0.95),
             bolts=True):
        """Plates with gaps between them over a dark core, left out where `openings` are. The
        outside is to the right when walking from `start` to `end`. An opening is (middle along
        the wall, bottom, width, height)."""
        dx, dy = end[0] - start[0], end[1] - start[1]
        long = math.hypot(dx, dy)
        turn = math.atan2(dy, dx)
        out = (dy / long, -dx / long)

        def place(along, lift):
            return (start[0] + dx * along / long + out[0] * lift,
                    start[1] + dy * along / long + out[1] * lift)

        columns = max(1, round(long / cell[0]))
        rows = max(1, round((top - bottom) / cell[1]))
        w, h = long / columns, (top - bottom) / rows
        for i in range(columns):
            for j in range(rows):
                u, z = (i + 0.5) * w, bottom + (j + 0.5) * h
                if any(abs(u - o[0]) < (w + o[2]) / 2 - 0.05 and z + h / 2 > o[1] + 0.05
                       and z - h / 2 < o[1] + o[3] - 0.05 for o in openings):
                    continue
                if (i * 13 + j * 29 + int(long * 7)) % 9 == 0:
                    continue
                proud = 0.05 + 0.025 * ((i * 7 + j * 3) % 3)
                self.box((*place(u, proud / 2), z), (w - 0.035, proud, h - 0.035), material,
                         0.02, turn)
                for bu in (-1, 1) if bolts else ():
                    for bz in (-1, 1):
                        p = place(u + bu * (w / 2 - 0.1), proud)
                        q = place(u + bu * (w / 2 - 0.1), proud + 0.018)
                        height = z + bz * (h / 2 - 0.1)
                        self.rod((*p, height), (*q, height), 0.022, "plate", 6)
        for along, low, wide, high in openings:
            middle = low + high / 2
            # The frame stands out, and what is in it sits back.
            for side in (-1, 1):
                self.box((*place(along + side * wide / 2, 0.08), middle), (0.11, 0.22, high + 0.11),
                         "plate", 0.02, turn)
                self.box((*place(along, 0.08), middle + side * high / 2), (wide + 0.11, 0.22, 0.11),
                         "plate", 0.02, turn)
            if high > 1.8:
                self.box((*place(along, -0.02), middle), (wide, 0.06, high), "shutter", 0.01, turn)
                self.box((*place(along, 0.3), low + high + 0.22), (wide + 0.6, 0.6, 0.09), "rust",
                         0.02, turn)
                self.box((*place(along, 0.2), low + high + 0.14), (wide * 0.7, 0.08, 0.05),
                         "warm", 0.01, turn)
                self.box((*place(along + wide / 2 + 0.3, 0.1), low + 1.3), (0.2, 0.1, 0.32),
                         "green", 0.02, turn)
                self.box((*place(along + wide / 2 + 0.3, 0.16), low + 1.38), (0.11, 0.03, 0.08),
                         "cold", 0.0, turn)
                for step in range(2):
                    self.box((*place(along, 0.3 + 0.25 * step), low - 0.08 - 0.14 * step),
                             (wide + 0.4, 0.35, 0.14), "concrete", 0.02, turn)
            else:
                self.box((*place(along, -0.03), middle), (wide, 0.04, high), "glass", 0.0, turn)
                self.box((*place(along, 0.0), middle), (0.05, 0.08, high), "plate", 0.01, turn)
                self.box((*place(along, 0.14), low - 0.09), (wide + 0.3, 0.28, 0.07), "concrete",
                         0.015, turn)
                for k in range(3):
                    self.box((*place(along, 0.14), low + high + 0.1 + 0.07 * k),
                             (wide + 0.2, 0.24 - 0.05 * k, 0.025), "rust", 0.005, turn)

    def buttress(self, at, toward, height):
        """A sloped concrete support, `toward` being the way out of the wall."""
        tx, ty = toward
        sx, sy = -ty * 0.22, tx * 0.22
        profile = [(0, 0), (0.95, 0), (0.95, 0.45), (0.25, height), (0, height)]
        points = [(at[0] + tx * d + sx * s, at[1] + ty * d + sy * s, z)
                  for s in (-1, 1) for d, z in profile]
        n = len(profile)
        faces = [tuple(range(n)), tuple(range(n, 2 * n))[::-1]]
        faces += [(i, i + n, (i + 1) % n + n, (i + 1) % n) for i in range(n)]
        self.mesh(points, faces, "concrete", 0.04)
        self.box((at[0] + tx * 0.9, at[1] + ty * 0.9, 0.5), (0.12, 0.12, 0.08), "warm", 0.01)

    def vent(self, at, wide, high, depth=0.55):
        """A cooling unit with louvres on its front."""
        x, y, z = at
        self.box(at, (wide, depth, high), "green", 0.05)
        for i in range(int(high / 0.11) - 1):
            self.box((x, y - depth / 2 - 0.02, z - high / 2 + 0.12 + i * 0.11),
                     (wide * 0.82, 0.07, 0.035), "plate", 0.008)

    def fan(self, at, radius):
        x, y, z = at
        self.box((x, y, z + 0.2), (radius * 2.5, radius * 2.5, 0.4), "rust", 0.05)
        self.rod((x, y, z + 0.4), (x, y, z + 0.55), radius * 1.1, "plate", 20)
        self.rod((x, y, z + 0.55), (x, y, z + 0.56), radius * 0.95, "dark", 20)
        for i in range(7):
            t = math.tau * i / 7
            self.box((x + math.cos(t) * radius * 0.45, y + math.sin(t) * radius * 0.45, z + 0.59),
                     (radius * 0.85, radius * 0.24, 0.025), "plate", 0.005, t + 0.35)
        self.rod((x, y, z + 0.55), (x, y, z + 0.66), radius * 0.18, "rust", 10)
        for k in (-0.5, 0, 0.5):
            self.box((x + k * radius, y, z + 0.68), (0.025, radius * 2.1, 0.025), "plate", 0.0)

    def mast(self, at, height):
        x, y, z = at
        legs = [(x + 0.35 * math.cos(math.tau * i / 3), y + 0.35 * math.sin(math.tau * i / 3))
                for i in range(3)]
        steps = int(height / 0.6)

        def leg(i, k):
            share = k / steps
            lx, ly = legs[i % 3]
            return (lx + (x - lx) * share * 0.8, ly + (y - ly) * share * 0.8, z + height * share)

        for i in range(3):
            self.rod(leg(i, 0), leg(i, steps), 0.035, "rust", 8)
            for k in range(steps):
                self.rod(leg(i, k), leg(i + 1, k + 1), 0.014, "plate", 6)
                self.rod(leg(i, k + 1), leg(i + 1, k + 1), 0.014, "plate", 6)
        top = z + height
        self.rod((x, y, top), (x, y, top + 1.4), 0.025, "plate", 8)
        for k, wide in enumerate((0.7, 0.5, 0.35)):
            self.box((x, y, top + 0.35 + 0.35 * k), (wide, 0.03, 0.03), "plate", 0.0)
        self.box((x, y, top + 1.45), (0.09, 0.09, 0.09), "red", 0.01)

    def dish(self, at, radius):
        from mathutils import Vector

        centre = Vector(at)
        face = Vector((0.25, -0.75, 0.6)).normalized()
        u = face.orthogonal().normalized()
        v = face.cross(u)
        rings, sides = 6, 24
        points = []
        for back in (0.0, -0.05):
            for j in range(rings + 1):
                r = radius * j / rings + 0.02
                for i in range(sides):
                    t = math.tau * i / sides
                    points.append(centre + (u * math.cos(t) + v * math.sin(t)) * r
                                  + face * (0.35 * radius * (r / radius) ** 2 + back))
        faces = []
        layer = (rings + 1) * sides
        for base in (0, layer):
            for j in range(rings):
                for i in range(sides):
                    a, b = base + j * sides + i, base + j * sides + (i + 1) % sides
                    faces.append((a, b, b + sides, a + sides))
        for i in range(sides):
            a, b = rings * sides + i, rings * sides + (i + 1) % sides
            faces.append((a, b, b + layer, a + layer))
        self.mesh(points, faces, "panel")
        feed = centre + face * radius * 0.85
        for i in range(3):
            t = math.tau * i / 3
            edge = centre + (u * math.cos(t) + v * math.sin(t)) * radius + face * radius * 0.35
            self.rod(edge, feed, 0.012, "plate", 6)
        self.rod(feed - face * 0.08, feed + face * 0.08, 0.08, "rust", 10)
        self.rod(centre - face * 0.05, centre - Vector((0, 0, radius * 1.3)), 0.07, "plate", 10)

    def railing(self, points, z):
        for a, b in zip(points, points[1:]):
            long = math.dist(a, b)
            posts = max(1, int(long / 0.9))
            for i in range(posts + 1):
                x, y = (a[k] + (b[k] - a[k]) * i / posts for k in (0, 1))
                self.rod((x, y, z), (x, y, z + 0.9), 0.025, "rust", 6)
            for rise in (0.5, 0.9):
                self.rod((*a, z + rise), (*b, z + rise), 0.022, "rust", 6)

    def ladder(self, x, y, bottom, top):
        for side in (-0.22, 0.22):
            self.rod((x + side, y, bottom), (x + side, y, top + 0.9), 0.025, "rust", 6)
        for i in range(int((top - bottom) / 0.28)):
            z = bottom + 0.28 * (i + 1)
            self.rod((x - 0.22, y, z), (x + 0.22, y, z), 0.016, "plate", 6)

    def block(self, x, y, bottom, top, openings=(), material="panel"):
        """Four walls around a core, given half widths `x` and `y`. Openings by wall: front,
        right, back, left."""
        self.box((0, 0, (bottom + top) / 2), (2 * x, 2 * y, top - bottom), "dark", 0.0)
        corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)]
        for n, (a, b) in enumerate(zip(corners, corners[1:])):
            holes = openings[n] if n < len(openings) else ()
            self.wall(a, b, bottom, top, material, holes)
        for cx, cy in corners[:4]:
            self.box((cx, cy, (bottom + top) / 2), (0.28, 0.28, top - bottom + 0.1), "plate", 0.07)
        for a, b in zip(corners, corners[1:]):
            middle = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
            turn = math.atan2(b[1] - a[1], b[0] - a[0])
            self.box((*middle, top + 0.06), (math.dist(a, b) + 0.45, 0.42, 0.18), "concrete",
                     0.04, turn)


def tower(kit, middle, sides, bottom, tiers):
    """Storeys that get narrower and wider, one on another. A tier is (radius, top). What was
    modelled before is the building on the ground, which is made bigger to carry them."""
    kit.grow()
    cx, cy = middle[0] * BASE, middle[1] * BASE
    bottom *= BASE
    # Legs from the ground out to the first ledge.
    wide, first = tiers[0]
    for i in range(sides):
        a = math.tau * (i + 0.5) / sides
        c, s = math.cos(a), math.sin(a)
        kit.rod((cx + (wide - 1.6) * c, cy + (wide - 1.6) * s, bottom - 0.5),
                (cx + (wide + 0.3) * c, cy + (wide + 0.3) * s, first * 0.6), 0.35, "concrete", 8)

    def ring(r, z=0.0, n=sides):
        return [(cx + r * math.cos(math.tau * (i + 0.5) / n),
                 cy + r * math.sin(math.tau * (i + 0.5) / n), z) for i in range(n)]

    chance = random.Random(int(tiers[-1][1]))
    for t, (r, top) in enumerate(tiers):
        broken = t == len(tiers) - 1
        # The sides that have been torn open here: floors and columns show.
        torn = {chance.randrange(sides)} | ({chance.randrange(sides)} if t % 2 else set())
        kit.rod((cx, cy, bottom), (cx, cy, bottom + (top - bottom) * (0.35 if broken else 1)),
                r * 0.55, "dark", sides)
        corners = ring(r - 0.03)
        for i in range(sides):
            a, b = corners[i], corners[(i + 1) % sides]
            high = top
            if broken:
                high = bottom + (top - bottom) * chance.uniform(0.3, 0.85)
                # What is left standing above the break.
                for x, y, _ in (a, b):
                    end = (x + chance.uniform(-1.2, 1.2), y + chance.uniform(-1.2, 1.2),
                           high + (top - high) * chance.uniform(0.2, 1.15))
                    kit.rod((x, y, high - 1.0), end, 0.2, "rust", 6)
                    kit.rod(end, (end[0] + chance.uniform(-2, 2), end[1] + chance.uniform(-2, 2),
                                  end[2] - chance.uniform(0.5, 3)), 0.09, "rust", 6)
            if i in torn or broken:
                z = bottom + 3.2
                while z < (top - 1 if i in torn and not broken else high + 3):
                    inner = [(cx + (x - cx) * 0.5, cy + (y - cy) * 0.5, z) for x, y, _ in (a, b)]
                    sag = chance.uniform(0.0, 1.1)
                    points = [(a[0], a[1], z - sag), (b[0], b[1], z), inner[1], inner[0]]
                    points += [(x, y, h - 0.3) for x, y, h in points]
                    kit.mesh(points, [(0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2),
                                      (2, 6, 7, 3), (3, 7, 4, 0)], "concrete")
                    z += 3.2
            if i in torn:
                continue
            top_here, high_tier = high, top
            top = top_here
            kit.wall(a[:2], b[:2], bottom, top, ("panel", "green", "panel")[(t + i) % 3], (),
                     (2.4, 3.2), False)
            # Floors of windows between the plates, some of them lit.
            mx, my = (a[0] + b[0]) / 2, (a[1] + b[1]) / 2
            out = math.hypot(mx - cx, my - cy)
            ox, oy = (mx - cx) / out, (my - cy) / out
            turn = math.atan2(b[1] - a[1], b[0] - a[0])
            wide = math.dist(a[:2], b[:2]) * 0.62
            floor, z = 0, bottom + 2.2
            while z < top - 1.0:
                # Hardly a light is left.
                lit = (floor * 5 + i * 3 + t) % 41
                glass = "warm" if lit == 0 else "cold" if lit == 3 else "glass"
                kit.box((mx + ox * 0.14, my + oy * 0.14, z), (wide, 0.08, 0.7), glass, 0.0, turn)
                kit.box((mx + ox * 0.2, my + oy * 0.2, z - 0.45), (wide + 0.3, 0.3, 0.12),
                        "concrete", 0.02, turn)
                for k in (-0.5, -0.17, 0.17, 0.5):
                    kit.box((mx + ox * 0.2 + (b[0] - a[0]) * k * 0.62,
                             my + oy * 0.2 + (b[1] - a[1]) * k * 0.62, z), (0.09, 0.16, 0.8),
                            "plate", 0.0, turn)
                floor, z = floor + 1, z + 3.2
            top = high_tier
        for x, y, _ in ring(r + 0.08):
            tall = (top - bottom) * (chance.uniform(0.3, 0.7) if broken else 1)
            kit.box((x, y, bottom + tall / 2), (0.5, 0.42, tall), "plate", 0.08,
                    math.atan2(y - cy, x - cx))
        if broken:
            break
        # A ledge with a railing, and braces under it.
        kit.rod((cx, cy, top), (cx, cy, top + 0.45), r + 0.75, "concrete", sides)
        edge = [p[:2] for p in ring(r + 0.65)]
        kit.railing(edge + edge[:1], top + 0.45)
        for (x, y, _), (u, v, _) in zip(ring(r + 0.7), ring(r)):
            kit.rod((u, v, top - 1.8), (x, y, top), 0.11, "rust", 8)
            if chance.random() < 0.2:
                kit.box((x, y, top + 0.2), (0.18, 0.18, 0.18), "warm", 0.02)
        a = math.tau * (t * 0.37 + 0.1)
        kit.tube([(cx + (r + 0.35) * math.cos(a), cy + (r + 0.35) * math.sin(a), z)
                  for z in (bottom, (bottom + top) / 2, top)], 0.22, "rust", 10)
        kit.fan((cx + r * 0.75 * math.cos(a + 2.5), cy + r * 0.75 * math.sin(a + 2.5),
                 top + 0.4), 0.45)
        bottom = top + 0.45


def relay(kit):
    """A two-storey station with a dish and a mast."""
    kit.box((0, 0, -0.35), (8.0, 6.0, 1.0), "concrete", 0.1)
    kit.block(3.4, 2.4, 0.15, 3.2, [
        [(1.3, 0.15, 1.3, 2.3), (3.7, 1.2, 1.1, 0.9), (5.4, 1.2, 1.1, 0.9)],
        [(1.4, 1.2, 1.2, 0.9)], [(2.0, 1.2, 1.2, 0.9), (4.8, 1.2, 1.2, 0.9)]])
    kit.box((0, 0, 3.3), (7.1, 5.1, 0.16), "plate", 0.03)
    for x in (-2.3, 0.2, 2.7):
        kit.buttress((x, 2.45), (0, 1), 2.8)
    for x in (-3.0, 0.35, 3.0):
        kit.buttress((x, -2.45), (0, -1), 2.6)
    # The upper storey, set back, with a long window.
    kit.box((-1.0, 0.3, 4.4), (4.0, 3.2, 2.2), "dark", 0.0)
    for a, b, holes in [((-3.0, -1.3), (1.0, -1.3), [(2.0, 4.1, 3.0, 0.8)]),
                        ((1.0, -1.3), (1.0, 1.9), []), ((1.0, 1.9), (-3.0, 1.9), []),
                        ((-3.0, 1.9), (-3.0, -1.3), [(1.6, 4.1, 1.4, 0.8)])]:
        kit.wall(a, b, 3.4, 5.5, "green", holes)
    kit.box((-1.0, 0.3, 5.62), (4.5, 3.7, 0.22), "roof", 0.04)
    kit.box((-1.0, -1.42, 5.35), (3.6, 0.05, 0.07), "cold", 0.0)
    kit.mast((-2.3, 1.0, 5.73), 3.6)
    kit.dish((0.0, 0.6, 6.6), 0.9)
    kit.fan((2.3, 1.1, 3.38), 0.5)
    kit.fan((2.3, -0.4, 3.38), 0.5)
    kit.railing([(1.0, -2.4), (3.4, -2.4), (3.4, 2.4), (1.0, 2.4)], 3.38)
    kit.ladder(2.9, -2.65, 0.15, 3.38)
    for y, z, r in [(-0.9, 2.75, 0.14), (-0.55, 2.75, 0.09), (-0.3, 2.75, 0.06)]:
        kit.tube([(-3.75 - r, 2.0, 0.0), (-3.75 - r, 2.0, z), (-3.75 - r, y, z),
                  (-3.75 - r, y, 4.6), (-3.1, y, 4.6)], r, "rust")
    for x in (-1.5, 0.4):
        kit.vent((x, 2.75, 1.0), 1.2, 1.2)
    kit.vent((3.75, 0.9, 0.85), 0.55, 1.1, 1.3)
    kit.box((-2.0, -2.53, 2.85), (1.9, 0.07, 0.07), "warm", 0.0)
    tower(kit, (-0.6, 0.3), 4, 5.7, [(8.0, 18), (6.6, 28), (4.6, 37)])
    kit.dish((-7.5, -7.0, 0.9), 2.2)  # Fallen off the roof.


def reactor(kit):
    """An eight-sided tower with ribs, pipes and a walkway around it."""
    def ring(r, z, n=8):
        return [(r * math.cos(math.tau * (i + 0.5) / n), r * math.sin(math.tau * (i + 0.5) / n), z)
                for i in range(n)]

    kit.rod((0, 0, -0.9), (0, 0, 0.35), 3.0, "concrete", 8)
    kit.rod((0, 0, 0.3), (0, 0, 6.2), 1.9, "dark", 8)
    for low, high, radius, material in [(0.35, 2.9, 2.05, "panel"), (3.25, 6.0, 1.85, "rust")]:
        corners = ring(radius, 0)
        for i in range(8):
            a, b = corners[i], corners[(i + 1) % 8]
            long = math.dist(a, b)
            holes = []
            if i % 2 == 0:
                holes = [(long / 2, low + 1.0, 0.8, 0.7)]
            kit.wall(a[:2], b[:2], low, high, material, holes)
    for i, (x, y, _) in enumerate(ring(2.12, 0)):
        kit.box((x, y, 3.2), (0.24, 0.3, 6.0), "plate", 0.06, math.atan2(y, x))
        kit.buttress((x, y), (x / 2.12, y / 2.12), 2.2 if i % 2 else 1.4)
    for z in (0.45, 3.05, 6.1):
        outer = ring(2.25, z, 16)
        for a, b in zip(outer, outer[1:] + outer[:1]):
            kit.rod(a, b, 0.11, "plate", 8)
    # The walkway.
    outer, inner = ring(2.85, 3.1, 16), ring(1.9, 3.1, 16)
    for i in range(16):
        j = (i + 1) % 16
        a, b, c, d = inner[i], outer[i], outer[j], inner[j]
        points = [(p[0], p[1], z) for z in (3.04, 3.12) for p in (a, b, c, d)]
        kit.mesh(points, [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6),
                          (3, 0, 4, 7)], "plate", 0.01)
        kit.rod((a[0], a[1], 2.5), (b[0], b[1], 3.05), 0.04, "rust", 6)
    kit.railing([p[:2] for p in outer] + [outer[0][:2]], 3.12)
    kit.ladder(0.0, -2.95, 0.35, 3.1)
    kit.rod((0, 0, 6.0), (0, 0, 6.5), 2.15, "concrete", 8)
    kit.rod((0, 0, 6.5), (0, 0, 7.4), 1.5, "panel", 16, top=0.9)
    kit.fan((0, 0, 7.3), 0.6)
    for x, y, _ in ring(1.75, 0, 4):
        kit.rod((x, y, 6.5), (x, y, 8.3), 0.2, "rust", 12)
        kit.rod((x, y, 8.3), (x, y, 8.45), 0.27, "plate", 12)
        kit.box((x, y, 8.5), (0.1, 0.1, 0.08), "red", 0.01)
    for i in range(8):
        t = math.tau * i / 8
        kit.box((1.94 * math.cos(t), 1.94 * math.sin(t), 4.55), (0.06, 0.09, 2.0), "cold", 0.0, t)
    for i, r in [(1, 0.17), (3, 0.11), (5, 0.17), (6, 0.08)]:
        t = math.tau * i / 8 + 0.18
        c, s = math.cos(t), math.sin(t)
        kit.tube([(2.75 * c, 2.75 * s, 0.1), (2.75 * c, 2.75 * s, 2.3), (2.2 * c, 2.2 * s, 2.8),
                  (2.2 * c, 2.2 * s, 5.6), (1.7 * c, 1.7 * s, 6.3)], r, "green")
    tower(kit, (0.0, 0.0), 8, 7.4, [(6.5, 46), (10.5, 60), (7.5, 118), (10.0, 132), (5.0, 170)])


def depot(kit):
    """A store with a vaulted roof, a wide door and tanks."""
    kit.box((0, 0, -0.35), (8.2, 7.0, 1.0), "concrete", 0.1)
    half, deep, eaves = 2.9, 2.9, 2.3
    kit.block(half, deep, 0.15, eaves, [
        [(half, 0.15, 3.0, 1.95)], [(1.6, 1.0, 1.0, 0.8), (4.0, 1.0, 1.0, 0.8)],
        [(half, 1.0, 1.4, 0.8)]])
    steps = 14

    def arch(i, r=half + 0.1):
        t = math.pi * i / steps
        return (-r * math.cos(t), eaves + 0.15 + r * 0.62 * math.sin(t))

    for i in range(steps):
        (x0, z0), (x1, z1) = arch(i), arch(i + 1)
        points = [(x, y, z + lift) for lift in (0, 0.09) for x, y, z in
                  ((x0, -deep - 0.35, z0), (x1, -deep - 0.35, z1), (x1, deep + 0.35, z1),
                   (x0, deep + 0.35, z0))]
        kit.mesh(points, [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6),
                          (3, 0, 4, 7)], "roof", 0.012)
        for y in (-deep - 0.3, -1.0, 1.0, deep + 0.3):
            (a, b), (c, d) = arch(i, half + 0.2), arch(i + 1, half + 0.2)
            kit.rod((a, y, b + 0.08), (c, y, d + 0.08), 0.09, "rust", 8)
    for y in (-deep, deep):
        outline = [(-half, y, eaves)] + [(arch(i)[0], y, arch(i)[1]) for i in range(steps + 1)]
        outline.append((half, y, eaves))
        kit.mesh(outline, [tuple(range(len(outline)))], "panel")
        out = -0.05 if y < 0 else 0.05
        for x in (-1.8, -0.9, 0.0, 0.9, 1.8):
            tall = 0.62 * math.sqrt(max(0.0, (half + 0.1) ** 2 - x * x))
            kit.box((x, y + out, eaves + tall / 2), (0.09, 0.09, tall), "plate", 0.02)
    kit.box((0, -deep - 0.12, eaves + 1.0), (1.4, 0.1, 0.45), "dark", 0.03)
    for k in (-0.4, 0.0, 0.4):
        kit.box((k, -deep - 0.19, eaves + 1.0), (0.22, 0.04, 0.26), "warm", 0.01)
    for x in (-half, half):
        for y in (-1.9, 0.0, 1.9):
            kit.buttress((x + math.copysign(0.05, x), y), (math.copysign(1, x), 0), 2.0)
    # Tanks behind, on saddles.
    for x in (-1.7, 1.7):
        kit.rod((x, deep + 0.75, 0.15), (x, deep + 0.75, 2.6), 0.6, "green", 20)
        kit.rod((x, deep + 0.75, 2.6), (x, deep + 0.75, 2.95), 0.6, "green", 20, top=0.18)
        for z in (0.45, 1.4, 2.35):
            kit.rod((x, deep + 0.75, z), (x, deep + 0.75, z + 0.09), 0.64, "plate", 20)
    kit.tube([(-1.7, deep + 0.75, 2.9), (-1.7, deep + 0.75, 3.5), (1.7, deep + 0.75, 3.5),
              (1.7, deep + 0.75, 2.9)], 0.09, "rust")
    kit.vent((-2.2, -deep - 0.35, 0.8), 0.9, 1.0)
    for x, y, z, size in [(2.3, -3.25, 0.5, 0.7), (3.05, -3.2, 0.42, 0.55), (2.4, -3.2, 1.1, 0.5)]:
        kit.box((x, y, z), (size, size, size), "green", 0.05, x)
        for rise in (-0.4, 0.4):
            kit.box((x, y, z + rise * size), (size + 0.03, size + 0.03, 0.05), "plate", 0.01, x)
    kit.grow()


def ground_height(x, z):
    """As `height` in docs/forest.py."""
    rough = 0.10 * math.sin(x * 0.9 + 1) * math.cos(z * 0.7) + 0.05 * math.sin(x * 2.1 - z * 1.7)
    return rough + 0.012 * max(0.0, -z - 8) ** 1.3 + 0.01 * max(0.0, abs(x) - 4)


def silos(kit):
    """Three tanks of different heights, with a dish and pipes between them."""
    kit.box((0, 0, -0.5), (18.0, 10.0, 1.6), "concrete", 0.2)
    for x, y, r, h, material in [(-5.2, 0.5, 3.0, 22.0, "panel"), (1.0, -0.3, 2.7, 29.0, "rust"),
                                 (6.3, 0.6, 2.3, 16.0, "green")]:
        kit.rod((x, y, 0.3), (x, y, h), r, material, 24)
        kit.rod((x, y, h), (x, y, h + r * 0.55), r, "plate", 24, top=r * 0.25)
        z = 0.6
        while z < h:
            kit.rod((x, y, z), (x, y, z + 0.22), r + 0.12, "plate", 24)
            z += 3.4
        for i in range(8):
            a = math.tau * i / 8
            kit.box((x + (r + 0.1) * math.cos(a), y + (r + 0.1) * math.sin(a), h / 2),
                    (0.2, 0.3, h - 0.5), "rust", 0.04, a)
        ring = [(x + (r + 0.9) * math.cos(math.tau * i / 16), y + (r + 0.9) * math.sin(math.tau * i / 16))
                for i in range(17)]
        kit.rod((x, y, h - 2.0), (x, y, h - 1.85), r + 0.95, "plate", 16)
        kit.railing(ring, h - 1.85)
        kit.ladder(x, y - r - 0.15, 0.3, h - 1.9)
        kit.box((x, y - r - 0.08, h * 0.55), (1.5, 0.08, 2.2), "orange", 0.02)
        kit.box((x, y, h + r * 0.55 + 0.2), (0.25, 0.25, 0.2), "red", 0.03)
    for z, r in [(8.0, 0.45), (13.0, 0.3)]:
        kit.tube([(-5.2, -3.0, z), (-2.0, -3.6, z), (3.0, -3.6, z), (6.3, -2.3, z)], r, "green", 12)
    kit.dish((1.0, -0.3, 34.5), 3.6)


def gantry(kit):
    """A launch tower: four braced legs, decks, and two arms that once held a craft."""
    kit.box((0, 0, -0.5), (10.0, 10.0, 1.6), "concrete", 0.2)
    top, step = 52.0, 6.5

    def leg(i, z):
        half = 4.2 - 2.2 * z / top
        sx, sy = [(-1, -1), (1, -1), (1, 1), (-1, 1)][i % 4]
        return (sx * half, sy * half, z)

    for i in range(4):
        kit.rod(leg(i, 0.2), leg(i, top), 0.28, "orange", 10)
        for k in range(int(top / step)):
            low, high = k * step + 0.3, (k + 1) * step + 0.3
            kit.rod(leg(i, low), leg(i + 1, high), 0.09, "rust", 8)
            kit.rod(leg(i, high), leg(i + 1, low), 0.09, "rust", 8)
            kit.rod(leg(i, high), leg(i + 1, high), 0.14, "plate", 8)
    for k in range(2, 9, 2):
        z = k * step + 0.3
        half = 4.2 - 2.2 * z / top
        kit.box((0, 0, z), (2 * half + 1.6, 2 * half + 1.6, 0.25), "plate", 0.05)
        edge = half + 0.75
        kit.railing([(-edge, -edge), (edge, -edge), (edge, edge), (-edge, edge), (-edge, -edge)], z + 0.12)
        kit.box((0, -edge - 0.02, z), (1.6, 0.06, 0.3), "warm" if k % 4 else "cold", 0.0)
    kit.rod((0, 0, 0.2), (0, 0, top), 0.9, "panel", 12)
    for z in (27.0, 40.0):
        for x in (-0.9, 0.9):
            kit.box((x, -6.5, z), (0.45, 9.0, 0.5), "yellow", 0.08)
            kit.rod((x, -10.6, z - 0.2), (x, -2.0, z - 4.5), 0.14, "rust", 8)
        kit.box((0, -11.1, z), (2.6, 0.4, 0.9), "orange", 0.1)
    kit.box((0, 0, top + 1.6), (5.0, 5.0, 2.8), "panel", 0.2)
    kit.box((0, -2.55, top + 1.9), (4.0, 0.08, 0.9), "cold", 0.0)
    kit.box((2.5, 4.5, top + 3.3), (0.7, 14.0, 0.7), "yellow", 0.1)
    kit.rod((2.5, 11.0, top + 3.0), (2.5, 11.0, top - 6.0), 0.05, "dark", 6)
    kit.mast((-1.2, 1.0, top + 3.0), 6.0)


def pad(kit):
    """A landing pad on short legs, with its lights."""
    kit.rod((0, 0, -0.6), (0, 0, 0.45), 4.4, "concrete", 8)
    kit.rod((0, 0, 0.45), (0, 0, 0.8), 6.0, "plate", 8)
    kit.rod((0, 0, 0.8), (0, 0, 0.82), 4.2, "yellow", 32)
    kit.rod((0, 0, 0.82), (0, 0, 0.83), 3.7, "concrete", 32)
    for x, size in [(-1.1, (0.55, 3.0)), (1.1, (0.55, 3.0)), (0.0, (1.7, 0.55))]:
        kit.box((x, 0, 0.84), (*size, 0.02), "yellow", 0.0)
    for i in range(16):
        a = math.tau * i / 16
        kit.box((5.4 * math.cos(a), 5.4 * math.sin(a), 0.9), (0.18, 0.18, 0.18),
                "red" if i % 4 == 0 else "cold", 0.03)


def links(kit):
    """Skybridges and pipe runs between the buildings, in the places they have in the scene."""
    def bridge(a, b, width=2.6):
        ax, ay, az = a[0], -a[1], a[2]
        bx, by, bz = b[0], -b[1], b[2]
        long = math.hypot(bx - ax, by - ay)
        ux, uy = (bx - ax) / long, (by - ay) / long
        sx, sy = -uy * width / 2, ux * width / 2
        turn = math.atan2(uy, ux)
        parts = max(2, round(long / 2.4))

        def at(i, side, lift):
            t = i / parts
            return (ax + (bx - ax) * t + sx * side, ay + (by - ay) * t + sy * side,
                    az + (bz - az) * t + lift)

        for i in range(parts):
            middle = at(i + 0.5, 0, 0)
            piece = math.hypot(long / parts, (bz - az) / parts)
            kit.box((middle[0], middle[1], middle[2]), (piece + 0.05, width, 0.25), "plate", 0.04, turn)
            kit.box((middle[0], middle[1], middle[2] + 2.5), (piece + 0.05, width + 0.2, 0.2), "roof", 0.04, turn)
            for side in (-1, 1):
                kit.rod(at(i, side, 0), at(i, side, 2.5), 0.1, "rust", 8)
                kit.rod(at(i, side, 0), at(i + 1, side, 2.5), 0.06, "rust", 6)
                if (i * 3 + side) % 5:
                    x, y, z = at(i + 0.5, side, 0.65)
                    kit.box((x, y, z), (piece - 0.25, 0.08, 0.95), "green", 0.02, turn)
        for side in (-1, 1):
            for lift in (0.0, 2.5):
                kit.rod(at(0, side, lift), at(parts, side, lift), 0.13, "plate", 8)

    # One bridge has fallen in the middle.
    bridge((-19.0, -13.0, 16.0), (-19.0, -19.0, 14.6))
    bridge((-19.0, -26.5, 16.8), (-19.0, -32.0, 19.8))
    bridge((-17.5, -20.0, 5.0), (-12.0, -27.0, 0.6))
    # A length of another tower, lying where it came down.
    a, b = (-22.0, 52.0, ground_height(-22.0, -52.0) + 2.6), (-4.0, 47.0, ground_height(-4.0, -47.0) + 1.0)
    kit.rod(a, b, 3.4, "panel", 10)
    for k in range(7):
        t, u = k / 6, k / 6 + 0.02
        kit.rod([a[i] + (b[i] - a[i]) * t for i in range(3)],
                [a[i] + (b[i] - a[i]) * u for i in range(3)], 3.7, "rust", 10)
    for k in range(9):
        t = math.tau * k / 9
        kit.rod((b[0], b[1] + 3.1 * math.cos(t), b[2] + 3.1 * math.sin(t)),
                (b[0] + 2 + k % 3, b[1] + 3.6 * math.cos(t), b[2] + 3.6 * math.sin(t) - 0.8),
                0.14, "rust", 6)
    bridge((17.0, -12.0, 8.5), (14.0, -30.0, 14.0))
    for z, r, material in [(7.0, 0.5, "rust"), (8.3, 0.32, "green")]:
        kit.tube([(-17.0, 36.0, z), (-6.0, 36.0, z), (1.0, 35.0, z), (7.0, 33.0, z)], r, material, 14)
    for x, z, _ in PYLONS:
        high = 17.6 if x < -15 else 7.0 if z < -30 else 11.0
        base = ground_height(x, z)
        for dx in (-0.45, 0.45):
            kit.rod((x + dx, -z, base - 0.5), (x + dx * 0.5, -z, high), 0.17, "rust", 10)
        for k in range(1, int(high / 2.5)):
            kit.rod((x - 0.42, -z, k * 2.5), (x + 0.42, -z, k * 2.5 + 1.2), 0.05, "plate", 6)
        kit.box((x, -z, base + 0.15), (1.5, 1.5, 0.5), "concrete", 0.1)


def props(kit):
    """Things on the ground that show how big the rest is."""
    for n, (x, z) in enumerate(CRATES):
        for k, (dx, dz, size, lift) in enumerate([(-0.4, 0.1, 0.9, 0), (0.55, -0.15, 0.75, 0),
                                                 (-0.3, 0.05, 0.65, 0.9)]):
            base = ground_height(x, z) + lift - 0.05
            turn = n * 0.7 + k * 0.4
            colour = ("orange", "green", "yellow")[(n + k) % 3]
            kit.box((x + dx, -(z + dz), base + size / 2), (size, size, size), colour, 0.06, turn)
            for rise in (0.08, size - 0.08):
                kit.box((x + dx, -(z + dz), base + rise), (size + 0.05, size + 0.05, 0.07), "plate", 0.01, turn)
    for x, z, turn in BARRIERS:
        base = ground_height(x, z)
        t = math.radians(turn)
        kit.box((x, -z, base + 0.15), (2.4, 0.65, 0.4), "concrete", 0.08, t)
        kit.box((x, -z, base + 0.6), (2.3, 0.3, 0.65), "concrete", 0.1, t)
        for d in (-0.7, 0.0, 0.7):
            kit.box((x + d * math.cos(t), -z - d * math.sin(t), base + 0.72), (0.3, 0.33, 0.28),
                    "yellow", 0.02, t)
    road(kit)
    for n, (x, z, turn) in enumerate(WRECKS):
        wreck(kit, x, z, turn, n)
    # Rubble that has come off the buildings.
    for i in range(260):
        _, x, z, _, _ = LAYOUT[(0, 2, 3, 4)[i % 4]]
        a, far = i * 2.4, 7.0 + (i * 37 % 40) / 10
        px, pz = x + far * math.cos(a), z + far * math.sin(a)
        size = 0.12 + (i * 13 % 10) / 30
        kit.box((px, -pz, ground_height(px, pz) + size * 0.15),
                (size * 1.8, size, size * 0.5), ("concrete", "rust")[i % 2], 0.02, a)


def ivy(kit, seed, patches, limit):
    """Leaves that have climbed over what stands, in patches up to `limit` metres."""
    from mathutils import Vector

    chance = random.Random(seed)
    walls = []
    for part in kit.parts:
        for face in part.data.polygons:
            if abs(face.normal.z) < 0.3 and face.area > 0.6 and face.center.z < limit:
                walls.append((face.center.copy(), face.normal.copy(), face.area))
    if not walls:
        return
    points, faces = [], []
    for centre, normal, _ in chance.choices(walls, [a * (1.2 - c.z / limit) for c, _, a in walls], k=patches):
        u = normal.orthogonal().normalized()
        v = normal.cross(u)
        for _ in range(70):
            at = (centre + u * chance.gauss(0, 0.6) + v * chance.gauss(0, 0.6)
                  + normal * chance.uniform(0.12, 0.3))
            a = Vector((chance.uniform(-1, 1), chance.uniform(-1, 1), chance.uniform(-1, 1))).normalized()
            b = a.orthogonal().normalized()
            size, start = chance.uniform(0.09, 0.2), len(points)
            points += [at + a * size, at + b * size * 0.6, at - a * size, at - b * size * 0.6]
            faces.append((start, start + 1, start + 2, start + 3))
    kit.mesh(points, faces, "leaf")


def wreck(kit, x, z, turn, seed):
    """A vehicle left to rust, sunk into the ground."""
    chance = random.Random(seed)
    t = math.radians(turn)
    c, s = math.cos(t), math.sin(t)
    base = ground_height(x, z) - 0.25

    def at(along, across, up):
        return (x + along * c - across * s, -z + along * s + across * c, base + up)

    body = ("rust", "orange", "green", "yellow")[seed % 4]
    kit.box(at(0, 0, 0.85), (4.6, 2.1, 0.75), body, 0.18, t)
    kit.box(at(-1.0, 0, 1.6), (2.0, 1.95, 0.8), body, 0.3, t)
    kit.box(at(-0.02, 0, 1.65), (0.06, 1.7, 0.5), "glass", 0.0, t)
    kit.box(at(1.3, 0, 1.35), (1.7, 2.0, 0.35), "rust", 0.05, t)
    for k, (along, across) in enumerate([(-1.5, -1.1), (1.5, -1.1), (-1.5, 1.1), (1.5, 1.1)]):
        if k == seed % 4:  # One wheel is off, lying beside it.
            kit.rod(at(along, across * 2.0, 0.3), at(along, across * 2.0, 0.65), 0.55, "dark", 14)
            continue
        kit.rod(at(along, across - 0.2, 0.55), at(along, across + 0.2, 0.55), 0.55, "dark", 14)
        kit.rod(at(along, across - 0.23, 0.55), at(along, across + 0.23, 0.55), 0.22, "rust", 10)
    for _ in range(14):
        size = chance.uniform(0.1, 0.45)
        px, py, _ = at(chance.uniform(-3.5, 3.5), chance.uniform(-2.5, 2.5), 0)
        kit.box((px, py, ground_height(px, -py) + 0.05), (size * 1.6, size, size * 0.2), "rust",
                0.01, chance.uniform(0, 6))


def road(kit):
    """A road that has broken up, from the start towards the tower."""
    chance = random.Random(5)
    for row in range(-10, 40):
        z = 16.0 - (row + 10) * 2.1
        for lane in (-1, 0, 1):
            if chance.random() < 0.28:
                continue
            x = lane * 1.75 + 2.0 * max(0.0, -z) / 88 + chance.uniform(-0.15, 0.15)
            turn = chance.gauss(0, 0.07)
            tilt = [chance.uniform(-0.035, 0.035) for _ in range(4)]
            corners = []
            for k, (dx, dz) in enumerate([(-0.8, -0.98), (0.8, -0.98), (0.8, 0.98), (-0.8, 0.98)]):
                dx, dz = dx * chance.uniform(0.82, 1.0), dz * chance.uniform(0.82, 1.0)
                px = x + dx * math.cos(turn) - dz * math.sin(turn)
                pz = z + dx * math.sin(turn) + dz * math.cos(turn)
                corners.append((px, -pz, ground_height(px, pz) + 0.035 + tilt[k]))
            points = corners + [(a, b, c - 0.2) for a, b, c in corners]
            kit.mesh(points, [(0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3),
                              (3, 7, 4, 0)], "concrete")


def materials(folder):
    import bpy

    def make(name, color, rough, metal=0.0, glow=None):
        material = bpy.data.materials.new(name)
        material.use_nodes = True
        shader = material.node_tree.nodes["Principled BSDF"]
        shader.inputs["Base Color"].default_value = (*color, 1)
        shader.inputs["Roughness"].default_value = rough
        shader.inputs["Metallic"].default_value = metal
        if glow:
            shader.inputs["Emission Color"].default_value = (*color, 1)
            shader.inputs["Emission Strength"].default_value = glow
        return material

    made = {"dark": make("dark", (0.025, 0.028, 0.032), 0.8),
            "glass": make("glass", (0.02, 0.05, 0.07), 0.08, 0.7),
            "warm": make("warm", (1.0, 0.55, 0.18), 0.5, glow=8),
            "cold": make("cold", (0.15, 0.75, 1.0), 0.5, glow=7),
            "red": make("red", (1.0, 0.05, 0.03), 0.5, glow=12),
            # Paint that has faded.
            "orange": make("orange", (0.52, 0.17, 0.05), 0.65),
            "yellow": make("yellow", (0.55, 0.38, 0.07), 0.65),
            "leaf": make("leaf", (0.045, 0.085, 0.02), 0.85)}
    for key, (name, tint, _) in MATERIALS.items():
        metal = 0.0 if key in ("concrete", "shutter") else 0.45
        material = make(key, (1, 1, 1), 0.7 if key == "concrete" else 0.55, metal)
        tree = material.node_tree
        shader = tree.nodes["Principled BSDF"]
        color = tree.nodes.new("ShaderNodeTexImage")
        color.image = bpy.data.images.load(str(folder / f"{name}_diff.jpg"))
        # The exporter writes this as the factor over the texture.
        mix = tree.nodes.new("ShaderNodeMix")
        mix.data_type, mix.blend_type = "RGBA", "MULTIPLY"
        mix.inputs["Factor"].default_value = 1.0
        mix.inputs["B"].default_value = (*tint, 1)
        tree.links.new(color.outputs["Color"], mix.inputs["A"])
        tree.links.new(mix.outputs["Result"], shader.inputs["Base Color"])
        normal = tree.nodes.new("ShaderNodeTexImage")
        normal.image = bpy.data.images.load(str(folder / f"{name}_nor.jpg"))
        normal.image.colorspace_settings.name = "Non-Color"
        bump = tree.nodes.new("ShaderNodeNormalMap")
        tree.links.new(normal.outputs["Color"], bump.inputs["Color"])
        tree.links.new(bump.outputs["Normal"], shader.inputs["Normal"])
        made[key] = material
    return made


def model(folder):
    import bpy
    from mathutils import Vector

    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    made = materials(folder)
    buildings = []
    shapes = {"habitat": relay, "landmark": reactor, "hangar": depot, "silos": silos,
              "gantry": gantry, "pad": pad, "links": links, "props": props}
    for n, (name, *_) in enumerate(LAYOUT):
        kit = Kit(made)
        shapes[name](kit)
        if name in ("habitat", "hangar", "silos", "landmark"):
            ivy(kit, n + 3, 150 if name == "landmark" else 90, 45.0 if name == "landmark" else 16.0)
        if name == "gantry":
            from mathutils import Matrix

            ivy(kit, n + 3, 60, 20.0)
            for part in kit.parts:
                part.data.transform(Matrix.Rotation(math.radians(7), 4, "Y"))
        bpy.ops.object.select_all(action="DESELECT")
        for part in kit.parts:
            part.select_set(True)
        bpy.context.view_layer.objects.active = kit.parts[0]
        bpy.ops.object.join()
        building = kit.parts[0]
        building.name = f"building_{n}_{name}"
        buildings.append(building)
        building.data.calc_loop_triangles()
        print("TRIANGLES", building.name, len(building.data.loop_triangles))
    bpy.ops.export_scene.gltf(filepath=str(folder / "scifi.gltf"), export_format="GLTF_SEPARATE",
                              export_yup=True, export_keep_originals=True)

    # As they stand in the game, with ground, sun and a camera, to look at.
    for building, (_, x, z, turn, _) in zip(buildings, LAYOUT):
        building.location = (x, -z, 0.0)
        building.rotation_euler = (0, 0, math.radians(turn))
    ground = bpy.data.meshes.new("ground")
    ground.from_pydata([(-200, -200, 0), (200, -200, 0), (200, 200, 0), (-200, 200, 0)], [], [(0, 1, 2, 3)])
    ground.materials.append(made["dark"])
    scene.collection.objects.link(bpy.data.objects.new("ground", ground))
    sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
    sun.data.energy, sun.data.color = 4.0, (1.0, 0.85, 0.65)
    sun.rotation_euler = (math.radians(55), 0, math.radians(-35))
    scene.collection.objects.link(sun)
    world = bpy.data.worlds.new("sky")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.35, 0.45, 0.6, 1)
    scene.world = world
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    camera.location = (22.0, -92.0, 24.0)
    camera.rotation_euler = (Vector((0, 30.0, 40.0)) - camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.lens = 22
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x, scene.render.resolution_y = 1920, 1440
    scene.render.filepath = str(folder / "preview.png")
    # So that Blender opens looking through the camera, with the textures shown.
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                area.spaces.active.shading.type = "MATERIAL"
                area.spaces.active.region_3d.view_perspective = "CAMERA"
    bpy.ops.wm.save_as_mainfile(filepath=str(folder / "scifi.blend"))
    bpy.ops.render.render(write_still=True)


if __name__ == "__main__":
    if "--" in sys.argv:
        model(Path(sys.argv[sys.argv.index("--") + 1]))
    else:
        build(Path(__file__).resolve().parent.parent / "target" / "shooter")
