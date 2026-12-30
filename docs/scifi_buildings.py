"""Models three sci-fi towers for the shooter with Blender, 70 to 140 m tall: over a relay station,
a reactor and a vaulted depot.

    python3 docs/scifi_buildings.py

writes target/shooter/scifi/scifi.gltf for the game, scifi.blend with the three side by side, and
preview.png. docs/shooter_game.py runs it and places the buildings; without Blender the forest is
built without them. The textures come from https://polyhaven.com (CC0).
"""

import json
import math
import os
import shutil
import subprocess
import sys
from pathlib import Path

BLENDER = os.environ.get("BLENDER", "/Applications/Blender.app/Contents/MacOS/Blender")
# A material: Poly Haven's texture, a tint over it, and how many metres one round of it covers.
MATERIALS = {
    "concrete": ("concrete_wall_008", (0.75, 0.74, 0.70), 2.5),
    "panel": ("blue_metal_plate", (0.95, 0.92, 0.85), 2.0),
    "rust": ("rusty_metal_02", (0.85, 0.80, 0.75), 2.0),
    "plate": ("metal_plate", (0.45, 0.47, 0.50), 1.5),
    "green": ("green_metal_rust", (0.80, 0.85, 0.75), 2.0),
    "shutter": ("painted_metal_shutter", (0.60, 0.55, 0.45), 2.2),
    "roof": ("corrugated_iron_02", (0.60, 0.58, 0.55), 2.0),
}
# Half the width and half the depth of what can't be walked through, in the order of the pieces.
# The storeys on the ground are modelled smaller and then made this much bigger.
BASE = 1.5
FOOTPRINTS = [(x * BASE, y * BASE) for x, y in [(4.3, 3.3), (3.1, 3.1), (4.4, 3.8)]]


def build(out):
    """The footprints of the buildings, or None with the reason printed."""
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
    return FOOTPRINTS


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
    from mathutils import Matrix

    for part in kit.parts:
        part.data.transform(Matrix.Scale(BASE, 4))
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

    for t, (r, top) in enumerate(tiers):
        kit.rod((cx, cy, bottom), (cx, cy, top), r - 0.08, "dark", sides)
        corners = ring(r - 0.03)
        for i in range(sides):
            a, b = corners[i], corners[(i + 1) % sides]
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
                lit = (floor * 5 + i * 3 + t) % 7
                glass = "warm" if lit == 0 else "cold" if lit == 3 else "glass"
                kit.box((mx + ox * 0.14, my + oy * 0.14, z), (wide, 0.08, 0.7), glass, 0.0, turn)
                kit.box((mx + ox * 0.2, my + oy * 0.2, z - 0.45), (wide + 0.3, 0.3, 0.12),
                        "concrete", 0.02, turn)
                for k in (-0.5, -0.17, 0.17, 0.5):
                    kit.box((mx + ox * 0.2 + (b[0] - a[0]) * k * 0.62,
                             my + oy * 0.2 + (b[1] - a[1]) * k * 0.62, z), (0.09, 0.16, 0.8),
                            "plate", 0.0, turn)
                floor, z = floor + 1, z + 3.2
        for x, y, _ in ring(r + 0.08):
            kit.box((x, y, (bottom + top) / 2), (0.5, 0.42, top - bottom), "plate", 0.08,
                    math.atan2(y - cy, x - cx))
        # A ledge with a railing, and braces under it.
        kit.rod((cx, cy, top), (cx, cy, top + 0.45), r + 0.75, "concrete", sides)
        edge = [p[:2] for p in ring(r + 0.65)]
        kit.railing(edge + edge[:1], top + 0.45)
        for (x, y, _), (u, v, _) in zip(ring(r + 0.7), ring(r)):
            kit.rod((u, v, top - 1.8), (x, y, top), 0.11, "rust", 8)
            kit.box((x, y, top + 0.2), (0.18, 0.18, 0.18), "warm" if t % 2 else "cold", 0.02)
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
    tower(kit, (-0.6, 0.3), 4, 5.7, [(6.4, 30), (7.3, 37), (5.4, 62), (4.0, 78)])
    kit.mast((-0.9, 0.45, 78.4), 11.0)
    kit.dish((3.0, -3.0, 40.0), 2.6)
    kit.dish((-2.2, -0.8, 80.8), 1.6)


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
    tower(kit, (0.0, 0.0), 8, 7.4, [(4.3, 40), (7.0, 50), (5.0, 92), (6.4, 100), (3.4, 122)])
    kit.mast((0, 0, 122.4), 14.0)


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
    tower(kit, (0.0, 0.4), 6, 2.4, [(5.6, 28), (6.6, 34), (4.5, 50), (3.1, 62)])
    kit.mast((0.0, 0.4, 62.4), 8.0)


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
            "red": make("red", (1.0, 0.05, 0.03), 0.5, glow=12)}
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
    for n, shape in enumerate((relay, reactor, depot)):
        kit = Kit(made)
        shape(kit)
        bpy.ops.object.select_all(action="DESELECT")
        for part in kit.parts:
            part.select_set(True)
        bpy.context.view_layer.objects.active = kit.parts[0]
        bpy.ops.object.join()
        building = kit.parts[0]
        building.name = f"building_{n}"
        buildings.append(building)
        building.data.calc_loop_triangles()
        print("TRIANGLES", building.name, len(building.data.loop_triangles))
    bpy.ops.export_scene.gltf(filepath=str(folder / "scifi.gltf"), export_format="GLTF_SEPARATE",
                              export_yup=True, export_keep_originals=True)

    # Side by side, with ground, sun and a camera, to look at.
    for building, x in zip(buildings, (-34.0, 0.0, 34.0)):
        building.location.x = x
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
    camera.location = (45.0, -205.0, 30.0)
    camera.rotation_euler = (Vector((0, 0, 66.0)) - camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.lens = 40
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x, scene.render.resolution_y = 1920, 1600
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
