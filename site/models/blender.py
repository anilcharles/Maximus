"""The Blender half of build.sh. Needs `pip install bpy pillow`.

    python blender.py source WORK V8_FOLDER   makes WORK/v8-engine/source.glb and tex/
    python blender.py export WORK MODEL       makes the files to download of each LOD
"""

import json
import re
import sys
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import bpy
from PIL import Image

HERE = Path(__file__).parent
MODELS = json.loads((HERE / "models.json").read_text())


def picture(source, to, size=2048):
    """A texture as a JPEG no larger than `size`."""
    image = Image.open(source).convert("RGB")
    if image.width > size:
        image = image.resize((size, size), Image.LANCZOS)
    image.save(to, quality=92, subsampling=0)


def surface(source, to, metallic, size=2048):
    """Roughness in green and metalness in blue, as glTF wants it."""
    rough = Image.open(source).convert("L")
    if rough.width > size:
        rough = rough.resize((size, size), Image.LANCZOS)
    full = Image.new("L", rough.size, 255)
    Image.merge("RGB", (full, rough, Image.new("L", rough.size, round(metallic * 255)))).save(to, quality=92, subsampling=0)


def v8_materials(folder, tex):
    """The materials of the V8 demo's scene file."""
    scene = json.loads((folder / "v8.json").read_text())
    files = {i["id"]: folder / i["file"] for i in scene["images"]}
    made, jobs = {}, {}
    for material in scene["materials"]:
        graph = material["source"].get("nodes", {}).get("graph")
        if not graph or material["folder"] != "V8 engine":
            continue
        nodes = {n["id"]: n for n in graph["nodes"]}
        spec = {"color": [1, 1, 1], "roughness": 1.0, "metallic": nodes[1]["settings"].get("metallic", 0.0)}
        for wire in graph["wires"]:
            node = nodes[wire["from"]]
            if node["kind"] != "TextureSample":
                raise SystemExit(f"{material['name']}: a {node['kind']} node is not supported")
            file = files[int(node["settings"]["image"])]
            spec[wire["input"]] = file.name
            jobs[file.name] = file
        name = material["name"].lower().replace(" ", "_")
        made[name] = spec
    for name, file in jobs.items():
        picture(file, tex / name)
    for name, spec in made.items():
        if isinstance(spec["roughness"], str):
            spec["surface"] = f"{name}_surface.jpg"
            surface(jobs[spec["roughness"]], tex / spec["surface"], spec["metallic"])
    return made


def shade(specs, tex, packed):
    """Gives every material its textures: `packed` for glTF, or an image for each value."""
    for material in list(bpy.data.materials):
        spec = specs.get(re.sub(r"\.\d+$", "", material.name))
        if not spec:
            continue
        material.use_nodes = True
        tree = material.node_tree
        tree.nodes.clear()
        shader = tree.nodes.new("ShaderNodeBsdfPrincipled")
        tree.links.new(shader.outputs[0], tree.nodes.new("ShaderNodeOutputMaterial").inputs[0])
        shader.inputs["Base Color"].default_value = (*spec["color"], 1)
        shader.inputs["Metallic"].default_value = spec["metallic"]
        if not isinstance(spec["roughness"], str):
            shader.inputs["Roughness"].default_value = spec["roughness"]

        def image(name, data=True):
            node = tree.nodes.new("ShaderNodeTexImage")
            node.image = bpy.data.images.load(str(tex / name), check_existing=True)
            node.image.colorspace_settings.name = "Non-Color" if data else "sRGB"
            return node.outputs["Color"]

        if "base_color" in spec:
            tree.links.new(image(spec["base_color"], False), shader.inputs["Base Color"])
        if "normal" in spec:
            bump = tree.nodes.new("ShaderNodeNormalMap")
            tree.links.new(image(spec["normal"]), bump.inputs["Color"])
            tree.links.new(bump.outputs["Normal"], shader.inputs["Normal"])
        if "surface" in spec and packed:
            split = tree.nodes.new("ShaderNodeSeparateColor")
            tree.links.new(image(spec["surface"]), split.inputs[0])
            tree.links.new(split.outputs["Green"], shader.inputs["Roughness"])
            tree.links.new(split.outputs["Blue"], shader.inputs["Metallic"])
        elif isinstance(spec["roughness"], str):
            tree.links.new(image(spec["roughness"]), shader.inputs["Roughness"])


def stand():
    """Puts what is in the scene on the ground, with its middle at the origin, at its real size."""
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.object.make_single_user(object=True, obdata=True)
    bpy.ops.object.parent_clear(type="CLEAR_KEEP_TRANSFORM")
    for thing in list(bpy.data.objects):
        if thing.type != "MESH":
            bpy.data.objects.remove(thing)
    bpy.ops.object.select_all(action="SELECT")
    bpy.context.view_layer.objects.active = bpy.context.selected_objects[0]
    bpy.ops.object.transform_apply(location=False, rotation=True, scale=True)
    corners = [o.matrix_world @ v.co for o in bpy.data.objects for v in o.data.vertices]
    low = [min(c[i] for c in corners) for i in range(3)]
    high = [max(c[i] for c in corners) for i in range(3)]
    for thing in bpy.data.objects:
        thing.location.x -= (low[0] + high[0]) / 2
        thing.location.y -= (low[1] + high[1]) / 2
        thing.location.z -= low[2]
    print("SIZE", [round(h - l, 3) for h, l in zip(high, low)])


def source(work, v8):
    model = work / "v8-engine"
    (model / "tex").mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.fbx(filepath=str(v8 / "v8-engine.fbx"))
    specs = v8_materials(v8, model / "tex")
    stand()
    shade(specs, model / "tex", True)
    (model / "materials.json").write_text(json.dumps(specs, indent=1))
    bpy.ops.export_scene.gltf(filepath=str(model / "source.glb"), export_image_format="JPEG", export_image_quality=92)


def export(work, model):
    out = work / "out"
    out.mkdir(exist_ok=True)
    specs = json.loads((work / model / "materials.json").read_text())
    for lod, size in enumerate(MODELS[model]["textures"]):
        name = f"{model}-lod{lod}"
        tex = work / model / f"tex{size}"
        tex.mkdir(exist_ok=True)
        wanted = {s[k] for s in specs.values() for k in ("base_color", "normal", "roughness") if isinstance(s.get(k), str)}
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda n: (tex / n).exists() or picture(work / model / "tex" / n, tex / n, size), wanted))
        bpy.ops.wm.read_factory_settings(use_empty=True)
        bpy.ops.import_scene.gltf(filepath=str(work / model / f"lod{lod}.glb"))
        shade(specs, tex, False)
        bpy.ops.export_scene.fbx(filepath=str(out / f"{name}.fbx"), path_mode="COPY", embed_textures=True, mesh_smooth_type="OFF")
        bpy.ops.wm.usd_export(filepath=str(out / f"{name}.usdz"), export_materials=True, generate_preview_surface=True)
        folder = work / model / f"obj{lod}"
        folder.mkdir(exist_ok=True)
        bpy.ops.wm.obj_export(filepath=str(folder / f"{name}.obj"), path_mode="RELATIVE", export_pbr_extensions=True)
        mtl = folder / f"{name}.mtl"
        mtl.write_text(re.sub(r"\S*[/\\]tex\d+[/\\]", "textures/", mtl.read_text()))
        with zipfile.ZipFile(out / f"{name}-obj.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=6) as pack:
            pack.write(folder / f"{name}.obj", f"{name}.obj")
            pack.write(mtl, f"{name}.mtl")
            for n in sorted(wanted):
                pack.write(tex / n, f"textures/{n}", zipfile.ZIP_STORED)


if __name__ == "__main__":
    if sys.argv[1] == "source":
        source(*map(Path, sys.argv[2:4]))
    else:
        export(Path(sys.argv[2]), sys.argv[3])
