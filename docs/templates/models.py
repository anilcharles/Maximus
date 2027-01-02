"""Makes the models, images and the sky of the project templates, in assets/templates/files.

    pip install bpy pillow
    git clone --depth 1 --filter=blob:none --no-checkout \\
        https://github.com/microsoft/Microsoft-Rocketbox target/rocketbox
    python3 docs/templates/models.py
    python3 docs/templates/scenes.py

Furniture, props, surfaces and the sky are from Poly Haven (CC0), the people and how they move from Microsoft
Rocketbox (MIT). The sofa, the drone and the bullet are modelled here. Names after the command make only those.
"""

import json
import math
import subprocess
import sys
import urllib.request
from pathlib import Path

import bpy
import bmesh  # only there after bpy
from mathutils import Euler, Matrix, Quaternion, Vector
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
CACHE = ROOT / "target" / "templates"
ROCKETBOX = ROOT / "target" / "rocketbox"
OUT = ROOT / "assets" / "templates" / "files"

# Name here: name at Poly Haven, pixels of its images, and how many triangles are enough.
MODELS = {
    "armchair": ("modern_arm_chair_01", 768, 9000),
    "lounge-chair": ("mid_century_lounge_chair", 768, 9000),
    "coffee-table": ("modern_coffee_table_01", 512, 5000),
    "dining-chair": ("dining_chair_02", 512, 9000),
    "plant-tall": ("potted_plant_01", 512, 40000),
    "plant-wide": ("potted_plant_02", 512, 40000),
    "plant-small": ("potted_plant_04", 512, 7000),
    "pendant-lamp": ("modern_ceiling_lamp_01", 512, 6000),
    "vase": ("ceramic_vase_01", 512, 5000),
    "shelf": ("wooden_display_shelves_01", 512, 5000),
    "sideboard": ("modern_wooden_cabinet", 768, 12000),
    "pillows": ("throw_pillows_01", 512, 7000),
    "bar-stool": ("bar_chair_round_01", 512, 8000),
    "bowl": ("wooden_bowl_01", 256, 5000),
    "chest": ("wooden_military_crate", 768, 9000),
    "barrier": ("concrete_road_barrier", 768, 6000),
    "barrel": ("barrel_03", 1024, 5000),
    "cardboard-box": ("cardboard_box_01", 512, 6000),
    "medkit": ("medical_box", 512, 5000),
    "wall-lamp": ("industrial_wall_lamp", 512, 8000),
    "pistol": ("service_pistol", 768, 14000),
}
# Name here: name at Poly Haven and pixels.
SURFACES = {
    "oak-floor": ("laminate_floor_02", 2048),
    "plaster": ("painted_plaster_wall", 1024),
    "concrete": ("concrete_wall_008", 1024),
    "walnut": ("walnut_veneer", 1024),
    "marble": ("marble_01", 1024),
    "grass": ("leafy_grass", 1024),
    "ground": ("concrete_floor_worn_001", 1024),
    "brick": ("red_brick_03", 1024),
    "iron": ("corrugated_iron_02", 1024),
    "steel": ("metal_plate", 1024),
}
SKY = "lilienstein"
# Name here: which person of Rocketbox, and the animations.
PEOPLE = {"soldier": "Military_Male_03", "guard": "Security_Male_01"}
MOVES = {
    "Idle": "static/m_idle_neutral_01",
    "Walk": "xy/m_walk_neutral_01",
    "Run": "xy/m_run_neutral_01",
}


def fetch(url, file):
    if not file.exists():
        file.parent.mkdir(parents=True, exist_ok=True)
        request = urllib.request.Request(url, headers={"User-Agent": "maximus-templates"})
        file.write_bytes(urllib.request.urlopen(request, timeout=120).read())
    return file


def poly_haven(name):
    file = fetch(f"https://api.polyhaven.com/files/{name}", CACHE / "lists" / f"{name}.json")
    return json.loads(file.read_text())


def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def shrink(pixels):
    for image in bpy.data.images:
        most = max(image.size)
        if most > pixels:
            image.scale(image.size[0] * pixels // most, image.size[1] * pixels // most)
        if most:
            image.pack()


def join(objects):
    bpy.ops.object.select_all(action="DESELECT")
    for thing in objects:
        thing.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    bpy.ops.object.parent_clear(type="CLEAR_KEEP_TRANSFORM")
    if len(objects) > 1:
        bpy.ops.object.join()
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    return bpy.context.view_layer.objects.active


def export(name, folder=None, **more):
    folder = folder or OUT
    folder.mkdir(parents=True, exist_ok=True)
    file = folder / f"{name}.glb"
    bpy.ops.export_scene.gltf(filepath=str(file), export_format="GLB", export_image_quality=82,
                              export_jpeg_quality=82, export_yup=True, **more)
    print(f"{file.name}: {file.stat().st_size // 1000} KB")


def model(name):
    source, pixels, triangles = MODELS[name]
    files = poly_haven(source)["gltf"]["1k"]["gltf"]
    folder = CACHE / source
    main = fetch(files["url"], folder / f"{source}.gltf")
    for path, file in files["include"].items():
        fetch(file["url"], folder / path)
    clear()
    bpy.ops.import_scene.gltf(filepath=str(main))
    for action in list(bpy.data.actions):
        bpy.data.actions.remove(action)
    meshes = [thing for thing in bpy.data.objects if thing.type == "MESH"]
    if name == "pistol":
        # Two pistols and loose cartridges lie side by side. This keeps the one with the wooden grip.
        ends = ("_pistol_a", "_slide_a", "_trigger_a", "_hammer_a")
        meshes = [mesh for mesh in meshes if mesh.name.endswith(ends)]
    whole = join(meshes)
    for thing in list(bpy.data.objects):
        if thing != whole:
            bpy.data.objects.remove(thing)
    simplify(whole, triangles)
    center(whole, name)
    shrink(pixels)
    # The pistol is only used in the hand: see `hand`.
    export(name, CACHE if name == "pistol" else OUT, export_image_format="AUTO" if "plant" in name else "JPEG")


def simplify(whole, triangles):
    now = sum(len(face.vertices) - 2 for face in whole.data.polygons)
    if now > triangles:
        less = whole.modifiers.new("less", "DECIMATE")
        less.ratio = triangles / now
        bpy.ops.object.modifier_apply(modifier="less")


def center(whole, name):
    """Puts the middle of its floor at 0, or of its back for what hangs."""
    points = [vertex.co for vertex in whole.data.vertices]
    low = [min(point[axis] for point in points) for axis in range(3)]
    high = [max(point[axis] for point in points) for axis in range(3)]
    up = high[2] if name == "pendant-lamp" else low[2]
    if name == "pistol":
        # Held at its grip, with the barrel ahead.
        whole.data.transform(Matrix.Rotation(math.pi / 2, 4, "Z"))
    else:
        whole.data.transform(Matrix.Translation((-(low[0] + high[0]) / 2, -(low[1] + high[1]) / 2, -up)))
    whole.name = whole.data.name = name


def surface(name):
    source, pixels = SURFACES[name]
    files = poly_haven(source)
    for map_name, short in [("Diffuse", "color"), ("nor_gl", "normal"), ("Rough", "roughness")]:
        size = "2k" if pixels > 1024 else "1k"
        file = fetch(files[map_name][size]["jpg"]["url"], CACHE / "surfaces" / f"{source}_{short}_{size}.jpg")
        picture = Image.open(file).convert("L" if short == "roughness" else "RGB")
        picture = picture.resize((min(pixels, 1024), min(pixels, 1024))) if short == "roughness" else picture
        OUT.mkdir(parents=True, exist_ok=True)
        picture.save(OUT / f"{name}-{short}.jpg", quality=80, optimize=True)


def sky():
    data = fetch(poly_haven(SKY)["hdri"]["2k"]["hdr"]["url"], CACHE / f"{SKY}.hdr").read_bytes()
    (OUT / "meadow.hdr").write_bytes(data)


# ---------------------------------------------------------------- People

def rocketbox(path):
    file = ROCKETBOX / "files" / path
    if not file.exists():
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(subprocess.check_output(["git", "-C", str(ROCKETBOX), "show", f"HEAD:{path}"]))
    return file


def channels(action):
    return action.layers[0].strips[0].channelbags[0]


def person(name, kind="Professions", has_jump=True, images="JPEG"):
    source = PEOPLE[name]
    clear()
    bpy.context.scene.render.fps = 30
    folder = f"Assets/Avatars/{kind}/{source}"
    bpy.ops.import_scene.fbx(filepath=str(rocketbox(f"{folder}/Export/{source}.fbx")))
    figure = next(thing for thing in bpy.data.objects if thing.type == "ARMATURE")
    body = next(thing for thing in bpy.data.objects if thing.type == "MESH")
    paint(body, folder)
    if figure.animation_data:
        figure.animation_data_clear()
    for action in list(bpy.data.actions):
        bpy.data.actions.remove(action)
    for move, file in MOVES.items():
        before = set(bpy.data.objects)
        path = f"Assets/Animations/all_animations_max_motextr_{file}.max.fbx"
        bpy.ops.import_scene.fbx(filepath=str(rocketbox(path)))
        new = [thing for thing in bpy.data.objects if thing not in before]
        mover = next(thing for thing in new if thing.type == "ARMATURE")
        action = mover.animation_data.action
        fit(figure, mover, action)
        take(figure, action, move)
        for thing in new:
            bpy.data.objects.remove(thing)
    if has_jump:
        jump(figure)
    for action in list(bpy.data.actions):
        if action.name not in [*MOVES, "Jump"]:
            bpy.data.actions.remove(action)
    for thing in list(bpy.data.objects):
        if thing not in (figure, body):
            bpy.data.objects.remove(thing)
    body.name = body.data.name = name
    # The middle of the body is at 0, which is where others look at and shoot at. Maximus takes the place of the
    # topmost part as that of the object, so this is one below it.
    top, middle = (bpy.data.objects.new(part, None) for part in (name, "middle"))
    for thing in (top, middle):
        bpy.context.scene.collection.objects.link(thing)
    middle.parent = top
    middle.location.z = -0.92
    figure.parent = middle
    shrink(1024)
    export(name, export_image_format=images, export_animation_mode="ACTIONS", export_force_sampling=True,
           export_frame_step=2, export_optimize_animation_size=True, export_def_bones=False)


def paint(body, folder):
    listed = subprocess.check_output(
        ["git", "-C", str(ROCKETBOX), "ls-tree", "-r", "--name-only", "HEAD", f"{folder}/Textures"], text=True)
    files = listed.splitlines()
    for material in body.data.materials:
        color = next(file for file in files if f"{material.name}_color" in file)
        normal = next((file for file in files if f"{material.name}_normal" in file), None)
        material.use_nodes = True
        nodes, links = material.node_tree.nodes, material.node_tree.links
        nodes.clear()
        output = nodes.new("ShaderNodeOutputMaterial")
        shader = nodes.new("ShaderNodeBsdfPrincipled")
        links.new(shader.outputs[0], output.inputs[0])
        shader.inputs["Metallic"].default_value = 0.0
        shader.inputs["Roughness"].default_value = 0.55 if "head" in material.name else 0.8
        picture = nodes.new("ShaderNodeTexImage")
        picture.image = load(color)
        links.new(picture.outputs[0], shader.inputs["Base Color"])
        # Hair and lashes, which have holes.
        if "opacity" in material.name:
            picture.image = load_clear(color)
            links.new(picture.outputs[1], shader.inputs["Alpha"])
        if normal is None:
            continue
        bumps = nodes.new("ShaderNodeTexImage")
        bumps.image = load(normal)
        bumps.image.colorspace_settings.name = "Non-Color"
        turn = nodes.new("ShaderNodeNormalMap")
        links.new(bumps.outputs[0], turn.inputs["Color"])
        links.new(turn.outputs[0], shader.inputs["Normal"])


def load(path):
    """Without what the alpha channel says, which would be taken for see-through."""
    file = rocketbox(path).with_suffix(".png")
    if not file.exists():
        Image.open(rocketbox(path)).convert("RGB").resize((1024, 1024)).save(file)
    return bpy.data.images.load(str(file))


def load_clear(path):
    """With its alpha channel."""
    file = rocketbox(path).with_suffix(".rgba.png")
    if not file.exists():
        Image.open(rocketbox(path)).convert("RGBA").resize((1024, 1024)).save(file)
    return bpy.data.images.load(str(file))


def fit(figure, mover, action):
    """The person was modelled with the arms further out than the one who moved. This turns each bone by as much."""
    curves = {}
    for curve in channels(action).fcurves:
        if curve.data_path.endswith("rotation_quaternion"):
            curves.setdefault(curve.data_path.split('"')[1], {})[curve.array_index] = curve
    kinds = {bone.rotation_mode for bone in mover.pose.bones}
    assert kinds == {"QUATERNION"}, kinds
    for name, own in curves.items():
        if name not in figure.data.bones or len(own) < 4:
            continue
        lies = []
        for rig in (figure, mover):
            bone = rig.data.bones[name]
            above = bone.parent.matrix_local.inverted() if bone.parent else Matrix.Identity(4)
            lies.append((above @ bone.matrix_local).to_quaternion())
        more = lies[0].inverted() @ lies[1]
        last = None
        for keys in zip(*(own[part].keyframe_points for part in range(4))):
            turn = more @ Quaternion([key.co.y for key in keys])
            if last and turn.dot(last) < 0:
                turn.negate()
            last = turn
            for key, value in zip(keys, turn):
                key.co.y = value
        for curve in own.values():
            curve.update()


def take(figure, action, name):
    """Gives an animation to the person, who stays in place and goes on where it began."""
    action.name = name
    action.use_fake_user = True
    bag = channels(action)
    for curve in list(bag.fcurves):
        keys = curve.keyframe_points
        if curve.data_path == "location" and curve.array_index < 2:
            first, last = keys[0], keys[-1]
            slope = (last.co.y - first.co.y) / max(last.co.x - first.co.x, 1.0)
            start = first.co.copy()
            for key in keys:
                key.co.y -= start.y + slope * (key.co.x - start.x)
            curve.update()
    figure.animation_data_create()
    track = figure.animation_data.nla_tracks.new()
    track.name = name
    print("  ", name, *action.frame_range)


def jump(figure):
    """One moment of running in which both feet are in the air."""
    run = bpy.data.actions["Run"]
    low, high = (int(frame) for frame in run.frame_range)
    figure.animation_data.action = run
    figure.animation_data.action_slot = run.slots[0]
    feet = ["Bip01 L Toe0", "Bip01 R Toe0"]

    def height(frame):
        bpy.context.scene.frame_set(frame)
        return min((figure.matrix_world @ figure.pose.bones[foot].head).z for foot in feet)

    best = max(range(low, high), key=height)
    jump = run.copy()
    jump.name = "Jump"
    jump.use_fake_user = True
    for curve in channels(jump).fcurves:
        value = curve.evaluate(best)
        while len(curve.keyframe_points) > 2:
            curve.keyframe_points.remove(curve.keyframe_points[-1], fast=True)
        for key, frame in zip(curve.keyframe_points, [1, 11]):
            key.co = (frame, value)
            key.interpolation = "LINEAR"
        curve.update()
    figure.animation_data.action = None


# ---------------------------------------------------------------- What is modelled here

def plain(name, color, roughness, metallic=0.0, glow=0.0):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    shader = material.node_tree.nodes["Principled BSDF"]
    shader.inputs["Base Color"].default_value = (*color, 1.0)
    shader.inputs["Roughness"].default_value = roughness
    shader.inputs["Metallic"].default_value = metallic
    if glow:
        shader.inputs["Emission Color"].default_value = (*color, 1.0)
        shader.inputs["Emission Strength"].default_value = glow
    return material


def finish(thing, material, bevel=0.0, steps=3):
    thing.data.materials.clear()
    thing.data.materials.append(material)
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    if bevel:
        edge = thing.modifiers.new("edge", "BEVEL")
        edge.width, edge.segments, edge.limit_method = bevel, steps, "ANGLE"
        bpy.ops.object.modifier_apply(modifier="edge")
    bpy.ops.object.shade_auto_smooth(angle=math.radians(40))
    return thing


def box(size, place, material, bevel=0.01, turn=(0, 0, 0)):
    bpy.ops.mesh.primitive_cube_add(size=1, location=place, rotation=turn)
    thing = bpy.context.object
    thing.scale = size
    return finish(thing, material, bevel)


def tube(radius, length, place, material, turn=(0, 0, 0), bevel=0.004, sides=40):
    bpy.ops.mesh.primitive_cylinder_add(radius=radius, depth=length, location=place, rotation=turn, vertices=sides)
    return finish(bpy.context.object, material, bevel)


def ring(radius, thick, place, material, turn=(0, 0, 0)):
    bpy.ops.mesh.primitive_torus_add(major_radius=radius, minor_radius=thick, location=place, rotation=turn,
                                     major_segments=48, minor_segments=12)
    return finish(bpy.context.object, material)


def ball(size, place, material):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=1, location=place, segments=48, ring_count=24)
    bpy.context.object.scale = size
    return finish(bpy.context.object, material)


def cushion(size, place, material, turn=(0, 0, 0), puff=0.035):
    """A soft box: rounded, and fuller in the middle."""
    bpy.ops.mesh.primitive_cube_add(size=1, location=place, rotation=turn)
    thing = bpy.context.object
    thing.scale = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.subdivide(number_cuts=11)
    bpy.ops.object.mode_set(mode="OBJECT")
    half = [part / 2 for part in size]
    radius = 0.055
    for vertex in thing.data.vertices:
        point = vertex.co
        inner = Vector([max(-h + radius, min(h - radius, p)) for p, h in zip(point, half)])
        way = point - inner
        if way.length > 1e-6:
            point = inner + way.normalized() * radius
        full = math.prod(max(0.0, 1 - (point[axis] / half[axis]) ** 2) ** 0.5 if axis != 2 else 1 for axis in range(3))
        point.z += math.copysign(puff * full, point.z)
        vertex.co = point
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.cube_project(cube_size=0.35)
    bpy.ops.object.mode_set(mode="OBJECT")
    thing.data.materials.append(material)
    bpy.ops.object.shade_smooth()
    return thing


def hand():
    """The pistol in the right hand of the soldier, with the arm up to the elbow. The camera sees it from behind."""
    clear()
    bpy.ops.import_scene.gltf(filepath=str(OUT / "soldier.glb"))
    rig = next(thing for thing in bpy.data.objects if thing.type == "ARMATURE")
    body = next(thing for thing in bpy.data.objects if thing.type == "MESH" and thing.parent == rig)
    joint = {bone.name.removeprefix("Bip01 R "): rig.matrix_world @ bone.head_local
             for bone in rig.data.bones if bone.name.startswith("Bip01 R ")}
    wrist = joint["Hand"]
    ahead = ((joint["Finger2"] + joint["Finger3"]) / 2 - wrist).normalized()
    up = joint["Finger1"] - joint["Finger4"]
    up = (up - ahead * up.dot(ahead)).normalized()
    # To the palm, which is where the fingers bend to.
    palm = up.cross(ahead)
    if palm.dot(joint["Finger22"] - joint["Finger2"]) < 0:
        palm = -palm
    axis = ahead.cross(palm)

    def turned(place, around, degrees):
        return Matrix.Translation(place) @ Matrix.Rotation(math.radians(degrees), 4, around) @ Matrix.Translation(-place)

    moves = {"Hand": Matrix.Identity(4)}
    for finger, bends in {"1": (24, 42, 28), "2": (62, 78, 45), "3": (66, 80, 45), "4": (68, 80, 45)}.items():
        now = Matrix.Identity(4)
        for part, bend in zip(("", "1", "2"), bends):
            now = now @ turned(joint[f"Finger{finger}{part}"], axis, bend)
            moves[f"Finger{finger}{part}"] = now
    now = turned(joint["Finger0"], up, -8) @ turned(joint["Finger0"], axis, 14)
    moves["Finger0"] = now
    for part in ("1", "2"):
        now = now @ turned(joint[f"Finger0{part}"], up, -12)
        moves[f"Finger0{part}"] = now
    moves["Forearm"] = turned(wrist, axis, 8) @ turned(wrist, palm, 24)
    groups = {group.index: group.name.removeprefix("Bip01 R ") for group in body.vertex_groups
              if group.name.startswith("Bip01 R ")}
    # From the arm to the gun: ahead is +y, up is +z, and the palm looks to the left.
    grip = (joint["Finger2"] + joint["Finger3"]) / 2 - ahead * 0.022 + palm * 0.03
    lay = Matrix((-palm, ahead, up)).to_4x4() @ Matrix.Translation(-grip)
    lay = Matrix.Translation((0.0, -0.02, 0.0)) @ Matrix.Rotation(math.radians(8), 4, "X") @ lay
    edit, gone = bmesh.new(), []
    edit.from_mesh(body.data)
    weights = edit.verts.layers.deform.verify()
    for vertex in edit.verts:
        own = {groups[index]: share for index, share in vertex[weights].items() if index in groups}
        known = {("Forearm" if "Fore" in name else name): share for name, share in own.items()
                 if name in moves or "Fore" in name}
        whole = sum(known.values())
        if whole < 0.5:
            gone.append(vertex)
            continue
        at = body.matrix_world @ vertex.co
        vertex.co = lay @ (sum((moves[name] @ at * share for name, share in known.items()), Vector()) / whole)
    bmesh.ops.delete(edit, geom=gone, context="VERTS")
    edit.to_mesh(body.data)
    edit.free()
    body.data.transform(Matrix.Identity(4))
    body.modifiers.clear()
    body.parent = None
    body.matrix_world = Matrix.Identity(4)
    body.vertex_groups.clear()
    for thing in list(bpy.data.objects):
        if thing != body:
            bpy.data.objects.remove(thing)
    bpy.ops.import_scene.gltf(filepath=str(CACHE / "pistol.glb"))
    whole = join([thing for thing in bpy.data.objects if thing.type == "MESH"])
    bpy.ops.object.material_slot_remove_unused()
    whole.name = whole.data.name = "pistol-hand"
    export("pistol-hand", export_image_format="JPEG", export_animations=False)


def sofa():
    clear()
    files = poly_haven("denim_fabric")
    fabric = plain("Fabric", (0.46, 0.43, 0.38), 0.95)
    nodes, links = fabric.node_tree.nodes, fabric.node_tree.links
    shader = nodes["Principled BSDF"]
    color = fetch(files["Diffuse"]["1k"]["jpg"]["url"], CACHE / "surfaces/denim_color.jpg")
    weave = Image.open(color).convert("L")
    middle = sum(weave.resize((1, 1)).getdata())
    tint = [[int(min(255, base * (0.72 + 0.28 * value / middle))) for value in range(256)] for base in (186, 177, 163)]
    dyed = Image.merge("RGB", [weave.point(table) for table in tint])
    dyed.save(CACHE / "sofa_color.png")
    picture = nodes.new("ShaderNodeTexImage")
    picture.image = bpy.data.images.load(str(CACHE / "sofa_color.png"))
    links.new(picture.outputs[0], shader.inputs["Base Color"])
    bumps = nodes.new("ShaderNodeTexImage")
    bumps.image = bpy.data.images.load(str(fetch(files["nor_gl"]["1k"]["jpg"]["url"], CACHE / "surfaces/denim_normal.jpg")))
    bumps.image.colorspace_settings.name = "Non-Color"
    turn = nodes.new("ShaderNodeNormalMap")
    links.new(bumps.outputs[0], turn.inputs["Color"])
    links.new(turn.outputs[0], shader.inputs["Normal"])
    oak = plain("Oak", (0.36, 0.2, 0.1), 0.5)
    parts = [box((2.5, 0.92, 0.05), (0, 0, 0.17), oak, 0.008)]
    parts += [box((0.05, 0.05, 0.15), (x, y, 0.075), oak, 0.006) for x in (-1.15, 1.15) for y in (-0.38, 0.38)]
    parts += [cushion((0.2, 0.94, 0.44), (x, 0, 0.41), fabric, puff=0.012) for x in (-1.15, 1.15)]
    parts.append(cushion((2.12, 0.2, 0.6), (0, 0.37, 0.49), fabric, puff=0.01))
    for x in (-0.7, 0.0, 0.7):
        parts.append(cushion((0.695, 0.74, 0.22), (x, -0.1, 0.31), fabric, puff=0.022))
        parts.append(cushion((0.68, 0.46, 0.2), (x, 0.19, 0.66), fabric, turn=(math.radians(74), 0, 0), puff=0.045))
    center(join(parts), "sofa")
    shrink(1024)
    export("sofa", export_image_format="JPEG")


def drone():
    clear()
    shell = plain("Shell", (0.55, 0.57, 0.58), 0.35, 0.2)
    dark = plain("Dark Metal", (0.045, 0.05, 0.055), 0.4, 0.9)
    warn = plain("Orange", (0.8, 0.2, 0.02), 0.45)
    eye = plain("Eye", (1.0, 0.1, 0.03), 0.2, glow=9.0)
    flat = math.pi / 2
    # It looks along -y here, and is turned at the end: ahead is -z in Maximus.
    parts = [ball((0.2, 0.27, 0.11), (0, 0, 0), shell), ball((0.17, 0.25, 0.12), (0, 0.01, -0.035), dark),
             box((0.09, 0.34, 0.03), (0, 0.02, 0.1), dark, 0.01), box((0.03, 0.2, 0.02), (0, 0.04, 0.12), warn, 0.006),
             tube(0.062, 0.05, (0, -0.255, 0.0), dark, (flat, 0, 0)), ball((0.045, 0.025, 0.045), (0, -0.275, 0.0), eye),
             ring(0.056, 0.008, (0, -0.28, 0.0), shell, (flat, 0, 0))]
    for side in (-1, 1):
        parts.append(tube(0.018, 0.26, (side * 0.07, -0.19, -0.115), dark, (flat, 0, 0)))
        parts.append(tube(0.026, 0.1, (side * 0.07, -0.1, -0.115), shell, (flat, 0, 0)))
        parts.append(tube(0.004, 0.16, (side * 0.06, 0.2, 0.16), dark, sides=12, bevel=0))
        for end in (-1, 1):
            x, y = side * 0.37, end * 0.3
            parts.append(box((0.3, 0.045, 0.03), (side * 0.22, end * 0.19, 0.015), dark, 0.01,
                             (0, 0, math.atan2(y * 0.5, x) )))
            parts += [ring(0.15, 0.016, (x, y, 0.03), shell), tube(0.032, 0.07, (x, y, 0.02), dark),
                      ring(0.15, 0.006, (x, y, 0.046), warn)]
            for blade in range(3):
                turn = blade * math.tau / 3 + side * 0.4
                place = (x + math.cos(turn) * 0.07, y + math.sin(turn) * 0.07, 0.045)
                parts.append(box((0.13, 0.026, 0.004), place, dark, 0, (0.2, 0, turn)))
    whole = join(parts)
    whole.data.transform(Matrix.Rotation(math.pi, 4, "Z"))
    whole.name = whole.data.name = "drone"
    export("drone", export_image_format="JPEG")


def bullet():
    clear()
    brass = plain("Hot Brass", (1.0, 0.55, 0.15), 0.25, 1.0, glow=5.0)
    bpy.ops.mesh.primitive_cylinder_add(radius=0.012, depth=0.05, vertices=24, rotation=(math.pi / 2, 0, 0))
    parts = [finish(bpy.context.object, brass, 0.001), ball((0.012, 0.03, 0.012), (0, -0.025, 0), brass)]
    whole = join(parts)
    whole.data.transform(Matrix.Rotation(math.pi, 4, "Z"))
    whole.name = whole.data.name = "bullet"
    export("bullet", export_image_format="JPEG")


def main():
    jobs = {name: lambda name=name: model(name) for name in MODELS}
    jobs |= {name: lambda name=name: surface(name) for name in SURFACES}
    jobs |= {name: lambda name=name: person(name) for name in PEOPLE}
    jobs |= {"sky": sky, "sofa": sofa, "drone": drone, "bullet": bullet, "pistol-hand": hand}
    for name in sys.argv[1:] or jobs:
        jobs[name]()


if __name__ == "__main__":
    main()
