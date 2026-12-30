"""Models the shooter's enemies with Blender: four kinds of drone and the bullet they fire.

    python3 docs/drones.py

writes target/shooter/scifi/drones.gltf for the game, drones.blend with them side by side, and
drones.png. docs/shooter_game.py runs it; without Blender the drones are the simpler ones. The
textures are those of docs/scifi_buildings.py, from https://polyhaven.com (CC0).
"""

import math
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from scifi_buildings import BLENDER, Kit, materials  # noqa: E402

# In the order of src/shooter/drones.rs. A drone looks towards +z, and y is up. `muzzles` is where
# its bullets come out, `rotors` where its rotors turn.
KINDS = [
    {"name": "scout", "muzzles": [[0.0, -0.13, 0.5]],
     "rotors": [[x, 0.1, z] for x in (-0.42, 0.42) for z in (-0.36, 0.36)]},
    {"name": "gunship", "muzzles": [[-0.5, -0.2, 0.86], [0.5, -0.2, 0.86]],
     "rotors": [[-0.95, 0.2, -0.05], [0.95, 0.2, -0.05]]},
    {"name": "sniper", "muzzles": [[0.0, -0.17, 1.3]],
     "rotors": [[0.62 * math.sin(a), 0.16, 0.62 * math.cos(a) - 0.1]
                for a in (math.radians(d) for d in (55, 125, 180, 235, 305))]},
    {"name": "mine", "muzzles": [], "rotors": [[0.0, 0.46, 0.0]]},
]
# The length of a rotor's blade, by kind.
BLADES = [0.24, 0.48, 0.2, 0.3]


def build(out):
    """What the game needs to know of each kind, or None with the reason printed. The textures
    must be there already."""
    blender = shutil.which(BLENDER)
    folder = Path(out) / "scifi"
    if not blender or not folder.is_dir():
        print("Simple drones, because there is no Blender or there are no textures.")
        return None
    log = subprocess.run([blender, "-b", "--factory-startup", "--python-exit-code", "1", "-P",
                          __file__, "--", str(folder)], capture_output=True, text=True)
    if log.returncode or not (folder / "drones.gltf").exists():
        print(log.stdout[-4000:], log.stderr[-4000:])
        sys.exit("Blender could not build the drones.")
    return KINDS


# --- From here on inside Blender. z is up and a drone looks towards -y.


def at(x, y, z):
    """A place as the game has it (y up, looking along +z), in Blender."""
    return (x, -z, y)


def barrel(kit, back, front, radius):
    """A gun barrel along the way the drone looks, with cooling rings and a brake at its mouth."""
    (x, y, z0), z1 = back, front
    kit.rod(at(x, y, z0), at(x, y, z1), radius, "plate", 14)
    for i in range(6):
        z = z0 + (z1 - z0) * (0.15 + 0.09 * i)
        kit.rod(at(x, y, z), at(x, y, z + 0.02), radius * 1.55, "dark", 14)
    kit.rod(at(x, y, z1 - 0.09), at(x, y, z1), radius * 1.7, "rust", 8)
    kit.rod(at(x, y, z1), at(x, y, z1 + 0.004), radius * 0.6, "dark", 12)


def eye(kit, x, y, z, radius, glow="red"):
    kit.rod(at(x, y, z - 0.07), at(x, y, z), radius * 1.5, "plate", 20)
    kit.rod(at(x, y, z), at(x, y, z + 0.025), radius * 1.15, "dark", 20)
    kit.rod(at(x, y, z + 0.025), at(x, y, z + 0.045), radius * 0.8, glow, 20, top=radius * 0.35)


def guard(kit, hub, blade):
    """The motor under a rotor and the ring around it."""
    x, y, z = hub
    kit.rod(at(x, y - 0.1, z), at(x, y - 0.015, z), 0.065, "dark", 14)
    kit.rod(at(x, y - 0.08, z), at(x, y - 0.065, z), 0.08, "rust", 14)
    ring = [at(x + (blade + 0.04) * math.cos(math.tau * i / 24), y,
               z + (blade + 0.04) * math.sin(math.tau * i / 24)) for i in range(25)]
    for a, b in zip(ring, ring[1:]):
        kit.rod(a, b, 0.018, "plate", 8)
    for i in range(3):
        kit.rod(at(x, y - 0.06, z), ring[i * 8 + 2], 0.01, "rust", 6)


def arm(kit, root, hub, radius):
    x, y, z = hub
    kit.rod(at(*root), at(x, y - 0.08, z), radius, "plate", 10)
    kit.tube([at(*root), at((root[0] + x) / 2, y + 0.02, (root[2] + z) / 2), at(x, y - 0.06, z)],
             radius * 0.3, "dark", 6, collars=False)


def scout(kit, kind):
    """Small and quick: a narrow body and four rotors."""
    kit.box(at(0, 0, 0), (0.3, 0.52, 0.14), "orange", 0.06)
    kit.box(at(0, 0.09, -0.04), (0.2, 0.34, 0.07), "panel", 0.03)
    kit.box(at(0, -0.08, -0.06), (0.22, 0.24, 0.08), "dark", 0.03)
    for k in range(5):
        kit.box(at(0, 0.135, -0.16 + 0.045 * k), (0.16, 0.018, 0.012), "plate", 0.003)
    eye(kit, 0, 0.01, 0.31, 0.055)
    barrel(kit, (0, -0.13, 0.08), 0.5, 0.022)
    for hub in kind["rotors"]:
        arm(kit, (hub[0] * 0.25, 0, hub[2] * 0.4), hub, 0.025)
        guard(kit, hub, BLADES[0])
    for side in (-1, 1):
        kit.rod(at(side * 0.1, 0.06, -0.24), at(side * 0.19, 0.34, -0.36), 0.006, "dark", 6)
        kit.box(at(side * 0.155, 0, 0.05), (0.012, 0.22, 0.035), "cold", 0.0)


def gunship(kit, kind):
    """Heavy and armoured, with a gun under each side."""
    kit.box(at(0, 0, 0), (0.8, 0.95, 0.36), "green", 0.1)
    kit.box(at(0, 0.23, -0.08), (0.56, 0.6, 0.14), "plate", 0.06)
    kit.box(at(0, 0.02, 0.5), (0.6, 0.18, 0.3), "green", 0.07)
    kit.box(at(0, 0.05, 0.6), (0.42, 0.03, 0.07), "red", 0.0)
    for i in (-1, 0, 1):
        kit.box(at(i * 0.27, 0.19, 0.3), (0.2, 0.28, 0.05), "rust", 0.015)
        eye(kit, i * 0.17, -0.09, 0.56 + (0.02 if i == 0 else 0), 0.04, "warm")
    for side in (-1, 1):
        # Armour plates on the flank, bolted on.
        for k in range(3):
            z = -0.28 + 0.29 * k
            kit.box(at(side * 0.43, 0.02, z), (0.06, 0.25, 0.3), "panel", 0.02)
            for up in (-0.09, 0.13):
                for along in (-0.09, 0.09):
                    kit.rod(at(side * 0.455, up, z + along), at(side * 0.475, up, z + along),
                            0.018, "plate", 6)
        kit.box(at(side * 0.5, -0.2, 0.2), (0.18, 0.5, 0.17), "dark", 0.05)
        kit.box(at(side * 0.5, -0.2, -0.1), (0.22, 0.22, 0.22), "yellow", 0.04)
        barrel(kit, (side * 0.5, -0.2, 0.4), 0.86, 0.045)
        # The belt that feeds the gun.
        for k in range(8):
            t = k / 7
            kit.box(at(side * (0.3 + 0.18 * t), -0.27 - 0.05 * math.sin(t * math.pi), -0.08),
                    (0.035, 0.1, 0.05), "yellow", 0.008)
        hub = kind["rotors"][0 if side < 0 else 1]
        arm(kit, (side * 0.38, 0.08, -0.05), hub, 0.07)
        guard(kit, hub, BLADES[1])
        kit.rod(at(side * 0.22, 0.08, -0.46), at(side * 0.22, 0.08, -0.62), 0.11, "plate", 16,
                top=0.085)
        kit.rod(at(side * 0.22, 0.08, -0.62), at(side * 0.22, 0.08, -0.63), 0.07, "warm", 16)
        kit.tube([at(side * 0.3, -0.18, -0.3), at(side * 0.2, -0.28, 0.1),
                  at(side * 0.3, -0.2, 0.45)], 0.02, "rust", 8, collars=False)


def sniper(kit, kind):
    """A thin spider of rotors round a long barrel and a great lens."""
    kit.rod(at(0, 0, -0.32), at(0, 0, 0.22), 0.17, "panel", 10)
    kit.rod(at(0, 0, -0.45), at(0, 0, -0.32), 0.09, "plate", 10, top=0.17)
    kit.rod(at(0, 0, 0.22), at(0, 0, 0.34), 0.17, "plate", 10, top=0.12)
    eye(kit, 0, 0.02, 0.43, 0.095)
    for k in range(4):
        kit.rod(at(0, 0, -0.26 + 0.13 * k), at(0, 0, -0.235 + 0.13 * k), 0.18, "rust", 10)
    # A scope on top, and the long gun underneath.
    kit.rod(at(0.0, 0.23, -0.1), at(0.0, 0.23, 0.24), 0.05, "dark", 14)
    kit.rod(at(0.0, 0.23, 0.24), at(0.0, 0.23, 0.27), 0.062, "plate", 14)
    kit.rod(at(0.0, 0.23, 0.27), at(0.0, 0.23, 0.275), 0.045, "cold", 14)
    kit.box(at(0, -0.17, 0.05), (0.12, 0.55, 0.12), "dark", 0.03)
    barrel(kit, (0, -0.17, 0.3), 1.3, 0.028)
    kit.box(at(0, -0.3, -0.02), (0.08, 0.14, 0.16), "yellow", 0.02)
    for side in (-1, 1):
        kit.rod(at(0, -0.17, 0.75), at(side * 0.17, -0.42, 0.85), 0.012, "plate", 6)
    for hub in kind["rotors"]:
        knee = (hub[0] * 0.6, 0.3, (hub[2] + 0.1) * 0.6 - 0.1)
        kit.tube([at(hub[0] * 0.2, 0.05, -0.1), at(*knee), at(hub[0], hub[1] - 0.08, hub[2])],
                 0.022, "plate", 8)
        kit.tube([at(*knee), at(hub[0] * 1.05, -0.3, (hub[2] + 0.1) * 1.05 - 0.1)], 0.012, "rust",
                 6, collars=False)
        guard(kit, hub, BLADES[2])


def mine(kit, kind):
    """A ball of spikes that flies into you."""
    from mathutils import Vector

    rings, sides = 8, 16
    points = [(0.27 * math.sin(math.pi * (j + 0.5) / (rings + 1)) * math.cos(math.tau * i / sides),
               0.27 * math.sin(math.pi * (j + 0.5) / (rings + 1)) * math.sin(math.tau * i / sides),
               -0.27 * math.cos(math.pi * (j + 0.5) / (rings + 1)))
              for j in range(rings) for i in range(sides)]
    faces = [(j * sides + i, j * sides + (i + 1) % sides, (j + 1) * sides + (i + 1) % sides,
              (j + 1) * sides + i) for j in range(rings - 1) for i in range(sides)]
    faces += [tuple(range(sides))[::-1], tuple(range((rings - 1) * sides, rings * sides))]
    kit.mesh(points, faces, "rust")
    kit.rod((0, 0, -0.04), (0, 0, 0.04), 0.3, "plate", 24)
    kit.rod((0, 0, -0.012), (0, 0, 0.012), 0.315, "red", 24)
    for i in range(14):
        y = 1 - 2 * (i + 0.5) / 14
        a = i * 2.39996
        way = Vector((math.cos(a) * math.sqrt(1 - y * y), math.sin(a) * math.sqrt(1 - y * y), y * 0.85))
        way.normalize()
        kit.rod(way * 0.24, way * 0.31, 0.06, "plate", 10)
        kit.rod(way * 0.31, way * 0.47, 0.032, "dark", 8, top=0.004)
    eye(kit, 0, 0.09, 0.3, 0.06)
    eye(kit, 0, -0.1, 0.3, 0.035, "warm")
    kit.rod(at(0, 0.25, 0), at(0, 0.45, 0), 0.04, "plate", 10)


def rotor(kit, blade):
    """Two blades around the middle of the world."""
    kit.rod((0, 0, -0.02), (0, 0, 0.035), 0.03, "plate", 10)
    for way in (-1, 1):
        points = []
        for along, wide, lift in [(0.03, 0.02, 0.008), (blade * 0.45, 0.05, 0.012),
                                  (blade, 0.026, 0.002)]:
            points += [(way * along, way * -wide, -lift), (way * along, way * wide, lift)]
        kit.mesh(points, [(0, 2, 3, 1), (2, 4, 5, 3)], "dark")
        kit.box((way * blade * 0.93, 0, 0.004), (blade * 0.1, 0.05, 0.006), "yellow", 0.0)


def bullet(kit):
    """A cartridge's bullet with a pointed tip, and the streak it leaves. Bigger than a real one,
    so that it can be seen."""
    # How far along, and how thick there.
    shape = [(-0.14, 0.038), (-0.12, 0.044), (-0.1, 0.036), (-0.085, 0.045), (0.03, 0.045),
             (0.035, 0.041), (0.045, 0.043), (0.09, 0.036), (0.13, 0.022), (0.16, 0.004)]
    for n, ((z0, r0), (z1, r1)) in enumerate(zip(shape, shape[1:])):
        kit.rod(at(0, 0, z0), at(0, 0, z1), r0, "brass" if n < 4 else "copper", 20, top=r1)
    kit.rod(at(0, 0, -0.146), at(0, 0, -0.14), 0.024, "tracer", 16)
    kit.rod(at(0, 0, -1.3), at(0, 0, -0.145), 0.001, "tracer", 8, top=0.02)


def model(folder):
    import bpy
    from mathutils import Vector

    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    made = materials(folder)
    for name, color, rough, metal, glow in [("brass", (0.75, 0.52, 0.18), 0.3, 1.0, 0),
                                            ("copper", (0.72, 0.3, 0.14), 0.28, 1.0, 0),
                                            ("tracer", (1.0, 0.42, 0.08), 0.5, 0.0, 14)]:
        material = bpy.data.materials.new(name)
        material.use_nodes = True
        shader = material.node_tree.nodes["Principled BSDF"]
        shader.inputs["Base Color"].default_value = (*color, 1)
        shader.inputs["Roughness"].default_value = rough
        shader.inputs["Metallic"].default_value = metal
        if glow:
            shader.inputs["Emission Color"].default_value = (*color, 1)
            shader.inputs["Emission Strength"].default_value = glow
        made[name] = material

    def join(name, shape, *given):
        kit = Kit(made)
        shape(kit, *given)
        bpy.ops.object.select_all(action="DESELECT")
        for part in kit.parts:
            part.select_set(True)
        bpy.context.view_layer.objects.active = kit.parts[0]
        bpy.ops.object.join()
        joined = kit.parts[0]
        joined.name = name
        joined.data.calc_loop_triangles()
        print("TRIANGLES", name, len(joined.data.loop_triangles))
        return joined

    bodies = [join(kind["name"], shape, kind)
              for kind, shape in zip(KINDS, (scout, gunship, sniper, mine))]
    rotors = [join(f"rotor_{kind['name']}", rotor, blade) for kind, blade in zip(KINDS, BLADES)]
    shot = join("bullet", bullet)
    bpy.ops.export_scene.gltf(filepath=str(folder / "drones.gltf"), export_format="GLTF_SEPARATE",
                              export_yup=True, export_keep_originals=True)

    # Side by side with their rotors on, to look at.
    for n, (body, turning, kind) in enumerate(zip(bodies, rotors, KINDS)):
        body.location = ((n - 1.5) * 2.4, 0, 1.4)
        for k, hub in enumerate(kind["rotors"]):
            part = turning if k == 0 else turning.copy()
            if k:
                scene.collection.objects.link(part)
            part.location = body.location + Vector(at(*hub))
            part.rotation_euler.z = k * 0.7 + 0.4
    shot.location = (0.0, -1.6, 0.45)
    shot.rotation_euler.z = math.radians(75)
    shot.scale = (2.5, 2.5, 2.5)
    floor = bpy.data.meshes.new("floor")
    floor.from_pydata([(-40, -40, 0), (40, -40, 0), (40, 40, 0), (-40, 40, 0)], [], [(0, 1, 2, 3)])
    floor.materials.append(made["concrete"])
    scene.collection.objects.link(bpy.data.objects.new("floor", floor))
    for name, turn, energy in [("sun", -35, 4.0), ("fill", 60, 1.5)]:
        sun = bpy.data.objects.new(name, bpy.data.lights.new(name, "SUN"))
        sun.data.energy = energy
        sun.rotation_euler = (math.radians(50), 0, math.radians(turn))
        scene.collection.objects.link(sun)
    world = bpy.data.worlds.new("sky")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.35, 0.4, 0.48, 1)
    scene.world = world
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    camera.location = (2.6, -7.4, 3.9)
    camera.rotation_euler = (Vector((0, -0.3, 1.0)) - camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.lens = 31
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x, scene.render.resolution_y = 1920, 1080
    scene.render.filepath = str(folder / "drones.png")
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                area.spaces.active.shading.type = "MATERIAL"
                area.spaces.active.region_3d.view_perspective = "CAMERA"
    bpy.ops.wm.save_as_mainfile(filepath=str(folder / "drones.blend"))
    bpy.ops.render.render(write_still=True)


if __name__ == "__main__":
    if "--" in sys.argv:
        model(Path(sys.argv[sys.argv.index("--") + 1]))
    else:
        build(Path(__file__).resolve().parent.parent / "target" / "shooter")
