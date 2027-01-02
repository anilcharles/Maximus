"""Makes the scenes of the project templates in assets/templates, from the models and images beside them and the code
in docs/templates/scripts.

    python3 docs/templates/scenes.py
    cargo run --release -- --open assets/templates/architecture.json

models.py makes the models and images. All sizes are in meters, y is up, and -z is ahead.
"""

import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "assets" / "templates"
SCRIPTS = ROOT / "docs" / "templates" / "scripts"


class Scene:
    """Collects what one template is made of, and writes only what it uses."""

    def __init__(self, name, folders):
        self.name, self.folders = name, folders
        self.objects, self.materials, self.images, self.files, self.reusables = [], [], [], [], []
        self.scripts, self.known, self.folder = [], {}, None

    # ------------------------------------------------------------ Materials

    def image(self, name):
        for one in self.images:
            if one["name"] == name:
                return one["id"]
        self.images.append(dict(id=len(self.images) + 1, name=name, file=f"files/{name}.jpg", folder="Surfaces"))
        return len(self.images)

    def add_material(self, name, nodes, wires, **graph):
        nodes = [dict(id=number, kind=kind, settings=settings) for number, (kind, settings) in nodes.items()]
        wires = [{"from": one, "output": output, "to": to, "input": into} for one, output, to, into in wires]
        self.materials.append(dict(id=len(self.materials) + 1, name=name, folder="Materials",
                                   source=dict(nodes=dict(graph=dict(graph, nodes=nodes, wires=wires)))))
        self.known[name] = len(self.materials)

    def surface(self, name, images, size, tint=None, metallic=0.0, tiles=None):
        """From three photos. They lie over the whole scene, so that large things show no seams. With `tiles`, they
        stick to the object instead, which is needed if it moves."""
        nodes, wires = {1: ("Material", dict(metallic=metallic))}, []
        for number, (kind, read_as) in enumerate([("color", "Color"), ("normal", "Normal"), ("roughness", "Linear")], 2):
            own = dict(image=self.image(f"{images}-{kind}"), read_as=read_as)
            if tiles:
                nodes[number] = ("TextureSample", own)
                nodes[9] = ("TextureCoordinate", dict(u_tiling=tiles[0], v_tiling=tiles[1]))
                wires.append((9, "out", number, "uvs"))
            else:
                nodes[number] = ("WorldAlignedTexture", dict(own, size=size, vary=False))
        if tint:
            nodes[5] = ("Constant3Vector", dict(value=tint))
            nodes[6] = ("Multiply", {})
            wires += [(2, "rgb", 6, "a"), (5, "out", 6, "b"), (6, "out", 1, "base_color")]
        else:
            wires.append((2, "rgb", 1, "base_color"))
        wires += [(3, "rgb", 1, "normal"), (4, "r", 1, "roughness")]
        self.add_material(name, nodes, wires)

    def plain(self, name, color, roughness=0.5, metallic=0.0, glow=None, **graph):
        own = dict(base_color=color, roughness=roughness, metallic=metallic)
        if glow:
            own["emissive_color"] = glow
        self.add_material(name, {1: ("Material", own)}, [], **graph)

    def glass(self, name):
        self.add_material(name, {1: ("Material", dict(base_color=[0.9, 0.95, 0.95], roughness=0.02, opacity=0.04))},
                          [], blend="Translucent")

    # ------------------------------------------------------------ Objects

    def file(self, name):
        known = next((one for one in self.files if one["name"] == name), None)
        if not known:
            kind = "hdri" if name.endswith(".hdr") else "model"
            self.files.append(dict(id=len(self.files) + 1, kind=kind, name=name, file=f"files/{name}", folder="Models"))
        return f"files/{name}"

    def add(self, name, shape="cube", at=(0, 0, 0), turn=0.0, size=None, **more):
        rotation = more.pop("rotation", [0.0, turn, 0.0])
        thing = dict(name=name, shape=shape, position=[round(part, 3) for part in at], rotation=rotation, **more)
        if size is not None:
            thing["scale"] = [round(part, 3) for part in (size if isinstance(size, (list, tuple)) else [size] * 3)]
        if isinstance(thing.get("material"), str):
            thing["material"] = self.known[thing["material"]]
        if "folder" not in thing and self.folder:
            thing["folder"] = self.folder
        self.objects.append(thing)
        return thing

    def box(self, name, material, low, high, **more):
        """A box from one corner to the other."""
        middle = [(a + b) / 2 for a, b in zip(low, high)]
        return self.add(name, at=middle, size=[b - a for a, b in zip(low, high)], material=material, **more)

    def model(self, file, at, turn=0.0, name=None, size=1.0, **more):
        name = name or file.replace("-", " ").title()
        return self.add(name, "model", at, turn, size, model=self.file(f"{file}.glb"), **more)

    def sun(self, high, turn, color, power):
        """`high` is the height of the sun in degrees, and `turn` where it stands: 0 is behind +z, 90 is +x."""
        self.add("Sun", "sun", (-3, 3, 0), rotation=[-high, turn, 0.0], color=color, power=power, folder="Light")

    def lamp(self, name, at, power, reach, color=(1.0, 0.72, 0.42), **more):
        self.add(name, "lamp", at, size=more.pop("size", 0.05), color=list(color), power=power, reach=reach,
                 folder="Light", **more)

    def camera(self, name, at, to, lens=24.0, **more):
        way = [b - a for a, b in zip(at, to)]
        turn = math.degrees(math.atan2(-way[0], -way[2]))
        up = math.degrees(math.atan2(way[1], math.hypot(way[0], way[2])))
        self.add(name, "camera", at, rotation=[round(up, 2), round(turn, 2), 0.0], focal_length=lens, f_stop=8.0,
                 body="none", folder="Cameras", **more)

    # ------------------------------------------------------------ Code and reusable objects

    def code(self, *files):
        for number, file in enumerate(files, 1):
            path = SCRIPTS / f"{file}.rs"
            self.scripts.append(dict(id=number, name=path.stem, code=path.read_text(), folder="Scripts"))

    def runs(self, name, **values):
        own = dict(script=next(one["id"] for one in self.scripts if one["name"] == name))
        return dict(own, values=values) if values else own

    def reusable(self, name, **parts):
        before = len(self.objects)
        whole = self.add(name, **parts) if "model" not in parts else self.model(parts.pop("model"), (0, 0, 0), name=name, **parts)
        del self.objects[before:]
        for part in ("position", "rotation", "folder"):
            whole.pop(part, None)
        self.reusables.append(dict(id=len(self.reusables) + 1, name=name, object=whole, folder="Objects"))

    def put(self, name, at, turn=0.0, called=None, **own):
        """Puts a reusable object into the scene. What is given besides is changed for this one only."""
        one = next(one for one in self.reusables if one["name"] == name)
        thing = self.add(called or name, at=at, turn=turn, reusable=one["id"], hidden=one["object"].get("hidden", False), **own)
        if own:
            thing["own"] = list(own)
        return thing

    def write(self, file, world, view):
        folders = {part.get("folder") for part in self.objects}
        whole = dict(
            version=17, name=self.name, view=dict(zip(("from", "to"), view)), world=world, objects=self.objects,
            materials=self.materials, images=self.images, files=self.files, scripts=self.scripts,
            reusables=self.reusables, object_folders=[one for one in self.folders if one in folders],
            asset_folders=["Scripts", "Objects", "Materials", "Models", "Surfaces"],
        )
        whole["asset_folders"] = [
            one for one in whole["asset_folders"]
            if any(part.get("folder") == one for key in ("scripts", "reusables", "materials", "files", "images")
                   for part in whole[key])
        ]
        path = OUT / f"{file}.json"
        path.write_text(json.dumps(whole, indent=1) + "\n")
        print(f"{path.name}: {len(self.objects)} objects, {len(self.scripts)} scripts, {len(self.files)} files")


# ---------------------------------------------------------------- Architecture

def house():
    scene = Scene("House", ["Building", "Living Room", "Dining", "Kitchen", "Terrace", "Light", "Cameras"])
    scene.code("house/visitor", "house/lamps")
    scene.surface("Oak Floor", "oak-floor", 2.0)
    scene.surface("Plaster", "plaster", 2.5)
    scene.surface("Concrete", "concrete", 3.0)
    scene.surface("Walnut", "walnut", 1.4)
    scene.surface("Marble", "marble", 1.6)
    scene.surface("Lawn", "grass", 2.2)
    scene.plain("Black Steel", [0.018, 0.018, 0.02], 0.38, 0.6)
    scene.plain("Chrome", [0.62, 0.62, 0.62], 0.16, 1.0)
    scene.plain("Black Glass", [0.008, 0.008, 0.01], 0.06)
    scene.surface("Terracotta Rug", "concrete", 0.9, [0.5, 0.11, 0.045])
    scene.plain("Sage Green", [0.13, 0.19, 0.13], 0.55)
    scene.plain("Canvas Cream", [0.72, 0.62, 0.48], 0.9)
    scene.plain("Canvas Orange", [0.62, 0.2, 0.05], 0.9)
    scene.plain("Canvas Blue", [0.03, 0.1, 0.17], 0.9)
    scene.plain("Warm Light", [0.8, 0.7, 0.55], 0.6, glow=[5.0, 3.2, 1.7])
    scene.glass("Window Glass")

    high = 2.8
    scene.folder = "Building"
    scene.box("Floor", "Oak Floor", (-6, -0.2, -3.75), (6, 0, 3.75))
    scene.box("Ceiling", "Plaster", (-6, high, -3.75), (6, high + 0.1, 3.75))
    scene.box("Roof", "Concrete", (-6.9, high + 0.1, -4.5), (6.9, high + 0.45, 4.9))
    scene.box("West Wall", "Plaster", (-6.3, -0.2, -4.05), (-6, high + 0.1, 3.9))
    scene.box("East Wall", "Plaster", (6, -0.2, -4.05), (6.3, high + 0.1, 3.9))
    # The north wall has a window over the sideboard.
    scene.box("North Wall Left", "Plaster", (-6, -0.2, -4.05), (-1.3, high + 0.1, -3.75))
    scene.box("North Wall Right", "Plaster", (1.9, -0.2, -4.05), (6, high + 0.1, -3.75))
    scene.box("North Wall Below", "Plaster", (-1.3, -0.2, -4.05), (1.9, 1.05, -3.75))
    scene.box("North Wall Above", "Plaster", (-1.3, 2.3, -4.05), (1.9, high + 0.1, -3.75))
    scene.box("North Window", "Window Glass", (-1.3, 1.05, -3.96), (1.9, 2.3, -3.94))
    for x in (-1.3, 0.27, 1.84):
        scene.box("Window Frame", "Black Steel", (x, 1.05, -3.99), (x + 0.06, 2.3, -3.91))
    for y in (1.05, 2.24):
        scene.box("Window Frame", "Black Steel", (-1.3, y, -3.99), (1.9, y + 0.06, -3.91))
    # Everything to the south is glass, and one part of it is open.
    for number in range(7):
        x = -6 + number * 2
        x = min(max(x - 0.03, -6), 5.94)
        scene.box("Glass Front Post", "Black Steel", (x, 0, 3.72), (x + 0.06, high, 3.84))
        if number < 6 and number != 3:
            scene.box("Glass Front Pane", "Window Glass", (x + 0.06, 0.06, 3.77), (x + 2.0, high - 0.08, 3.79))
    scene.box("Glass Front Top", "Black Steel", (-6, high - 0.08, 3.72), (6, high, 3.84))
    scene.box("Glass Front Bottom", "Black Steel", (-6, 0, 3.72), (0, 0.06, 3.84))
    scene.box("Glass Front Bottom", "Black Steel", (2, 0, 3.72), (6, 0.06, 3.84))
    scene.box("Base Board", "Plaster", (-6, 0, -3.75), (2.6, 0.08, -3.735))
    # Boards of walnut behind the sofa.
    scene.box("Wall Panel", "Black Steel", (-5.999, 0, -3.745), (-5.97, high, 3.7))
    for number in range(62):
        z = -3.72 + number * 0.12
        scene.box("Wall Slat", "Walnut", (-5.97, 0, z), (-5.93, high, z + 0.085))

    scene.folder = "Living Room"
    scene.box("Rug", "Terracotta Rug", (-5.2, 0, -2.3), (-1.7, 0.018, 1.3))
    scene.model("sofa", (-3.5, 0, -2.75))
    scene.model("pillows", (-4.1, 0.43, -2.72))
    scene.model("coffee-table", (-3.5, 0.018, -1.1), 90)
    scene.model("bowl", (-3.25, 0.408, -1.12))
    scene.model("plant-small", (-3.8, 0.408, -1.05))
    scene.model("armchair", (-5.05, 0.018, 0.0), 65)
    scene.model("lounge-chair", (-1.75, 0.018, -0.35), -118)
    scene.model("plant-tall", (-5.4, 0, 3.0), 30, size=1.35)
    scene.model("plant-tall", (-5.4, 0, -3.15), 100, name="Plant in the Corner", size=1.3)
    scene.model("plant-wide", (-1.65, 0, -3.25), name="Plant by the Sofa", size=1.15)
    scene.model("shelf", (-5.72, 0, 1.6))
    scene.model("vase", (-5.72, 1.56, 1.5), size=0.8)
    # A painting over the sofa.
    scene.box("Painting Frame", "Black Steel", (-4.4, 1.25, -3.75), (-2.6, 2.35, -3.71))
    scene.box("Painting", "Canvas Cream", (-4.37, 1.28, -3.715), (-2.63, 2.32, -3.7))
    scene.box("Painting Orange", "Canvas Orange", (-4.37, 1.28, -3.701), (-3.35, 1.92, -3.697))
    scene.box("Painting Blue", "Canvas Blue", (-3.15, 1.28, -3.701), (-2.63, 2.32, -3.697))
    scene.add("Painting Sun", "sphere", (-3.55, 2.08, -3.70), size=[0.14, 0.14, 0.004], material="Canvas Orange")

    scene.folder = "Dining"
    scene.model("sideboard", (0.3, 0, -3.46))
    scene.model("plant-small", (-0.5, 0.68, -3.45), 40, name="Plant", size=1.4)
    scene.model("vase", (1.1, 0.68, -3.45))
    scene.model("bowl", (0.35, 0.68, -3.4), size=1.3)
    scene.box("Table Top", "Walnut", (-0.05, 0.71, -0.05), (2.15, 0.76, 0.95))
    for x in (0.2, 1.84):
        scene.box("Table Leg", "Black Steel", (x, 0, 0.05), (x + 0.06, 0.71, 0.11))
        scene.box("Table Leg", "Black Steel", (x, 0, 0.79), (x + 0.06, 0.71, 0.85))
        scene.box("Table Foot", "Black Steel", (x, 0, 0.11), (x + 0.06, 0.05, 0.79))
    for x in (0.4, 1.05, 1.7):
        scene.model("dining-chair", (x, 0, -0.28), 0)
        scene.model("dining-chair", (x, 0, 1.18), 180)
    scene.model("vase", (1.05, 0.76, 0.42), 20, name="Table Vase", size=0.75)
    scene.model("bowl", (0.6, 0.76, 0.5), name="Table Bowl")
    for x in (0.55, 1.55):
        scene.model("pendant-lamp", (x, high, 0.45))
        scene.lamp("Dining Light", (x, high - 1.0, 0.45), 1.6, 6.0)

    scene.folder = "Kitchen"
    scene.box("Counter", "Sage Green", (2.7, 0.1, -3.75), (5.35, 0.88, -3.15))
    scene.box("Counter Foot", "Black Steel", (2.7, 0, -3.75), (5.35, 0.1, -3.22))
    scene.box("Counter Top", "Marble", (2.66, 0.88, -3.75), (5.35, 0.92, -3.12))
    scene.box("Splashback", "Marble", (2.66, 0.92, -3.75), (5.35, 1.5, -3.73))
    scene.box("Upper Cabinets", "Walnut", (2.7, 1.5, -3.75), (5.35, 2.35, -3.4))
    for number in range(1, 4):
        x = 2.7 + number * 0.6625
        scene.box("Cabinet Gap", "Black Steel", (x - 0.003, 0.1, -3.16), (x + 0.003, 0.88, -3.148))
        scene.box("Cabinet Gap", "Black Steel", (x - 0.003, 1.5, -3.41), (x + 0.003, 2.35, -3.398))
    for number in range(4):
        x = 2.7 + (number + 0.5) * 0.6625
        scene.box("Handle", "Black Steel", (x - 0.1, 0.8, -3.15), (x + 0.1, 0.815, -3.12))
    scene.box("Cabinet Light", "Warm Light", (2.8, 1.49, -3.5), (5.25, 1.5, -3.47))
    scene.lamp("Kitchen Light", (4.0, 1.46, -3.4), 0.8, 3.0, size=0.012)
    scene.box("Hob", "Black Glass", (4.3, 0.92, -3.68), (5.0, 0.926, -3.22))
    scene.add("Tap", "post", (3.35, 0.92, -3.62), size=[0.03, 0.3, 0.03], material="Chrome")
    scene.box("Tap Spout", "Chrome", (3.335, 1.2, -3.62), (3.365, 1.225, -3.4))
    scene.box("Sink", "Chrome", (3.1, 0.915, -3.58), (3.6, 0.924, -3.25))
    scene.box("Tall Cabinets", "Walnut", (5.35, 0.1, -3.75), (6, 2.35, -0.6))
    scene.box("Tall Cabinets Foot", "Black Steel", (5.42, 0, -3.75), (6, 0.1, -0.6))
    scene.box("Tall Cabinets Top", "Plaster", (5.35, 2.35, -3.75), (6, high, -0.6))
    scene.box("Upper Cabinets Top", "Plaster", (2.7, 2.35, -3.75), (5.35, high, -3.4))
    for z in (-3.0, -2.2, -1.4):
        scene.box("Cabinet Gap", "Black Steel", (5.342, 0.1, z - 0.003), (5.352, 2.35, z + 0.003))
    scene.box("Oven", "Black Glass", (5.33, 1.0, -2.15), (5.352, 1.55, -1.45))
    scene.box("Oven Handle", "Chrome", (5.29, 1.47, -2.1), (5.31, 1.49, -1.5))
    scene.box("Island", "Sage Green", (3.75, 0.1, -1.9), (4.55, 0.88, 0.5))
    scene.box("Island Foot", "Black Steel", (3.82, 0, -1.83), (4.48, 0.1, 0.43))
    scene.box("Island Top", "Marble", (3.5, 0.88, -1.95), (4.6, 0.93, 0.55))
    scene.box("Island Side", "Marble", (3.5, 0, 0.5), (4.6, 0.93, 0.55))
    scene.box("Island Side", "Marble", (3.5, 0, -1.95), (4.6, 0.93, -1.9))
    for z in (-1.4, -0.7, 0.0):
        scene.model("bar-stool", (3.25, 0, z), 90)
    scene.model("bowl", (4.1, 0.93, -0.3), name="Fruit Bowl", size=1.5)
    for number, (x, z) in enumerate([(0.06, 0.02), (-0.05, 0.05), (0.0, -0.06)]):
        scene.add("Orange", "sphere", (4.1 + x, 1.0, -0.3 + z), size=0.042, color=[0.8, 0.24, 0.02], roughness=0.5)
    scene.model("plant-small", (4.05, 0.93, -1.4), 80, name="Herbs", size=1.3)

    scene.folder = "Terrace"
    scene.box("Terrace", "Concrete", (-6.9, -0.25, 3.84), (6.9, -0.03, 7.6))
    scene.add("Lawn", "plane", (0, -0.26, 0), size=[60, 1, 60], material="Lawn")
    for x in (-6.6, 6.4):
        scene.box("Roof Post", "Black Steel", (x, -0.03, 4.65), (x + 0.14, high + 0.1, 4.79))
    scene.model("lounge-chair", (-4.4, -0.03, 5.6), 20, name="Garden Chair")
    scene.model("lounge-chair", (-2.9, -0.03, 5.6), -20, name="Garden Chair")
    scene.model("coffee-table", (-3.65, -0.03, 6.2), 90, name="Garden Table", size=0.8)
    scene.model("plant-wide", (4.9, -0.03, 5.2), size=1.5)
    scene.model("plant-tall", (-6.2, -0.03, 5.0), 70, size=1.2)
    scene.model("wall-lamp", (-6.2, 1.5, 3.92), size=0.8, name="Terrace Lamp")

    scene.folder = None
    scene.sun(27, 32, [1.0, 0.86, 0.68], 1.0)
    scene.add("Sky", "sky", folder="Light",
              sky=dict(source="hdri", file=scene.file("meadow.hdr"), turn=0.0, strength=10.0, background=True))
    # Small lamps in the ceiling, with a dark ring around each.
    for x, z in [(-4.9, -2.9), (-3.5, -2.9), (-2.1, -2.9), (-4.9, 0.6), (-2.1, 0.6)]:
        scene.add("Downlight Ring", "post", (x, high - 0.012, z), size=[0.11, 0.014, 0.11], material="Black Steel", folder="Light")
        scene.add("Downlight Glow", "post", (x, high - 0.014, z), size=[0.085, 0.014, 0.085], material="Warm Light", folder="Light")
        scene.lamp("Living Light", (x, high - 0.05, z), 1.3, 5.0, size=0.02)
    scene.camera("Living Room", (-1.2, 1.4, 3.3), (-4.0, 0.85, -2.3), 20)
    scene.camera("Dining", (-1.6, 1.5, 2.7), (2.0, 1.0, -1.6), 24)
    scene.camera("Kitchen", (1.2, 1.5, 1.9), (4.9, 1.05, -2.4), 26)
    scene.camera("Terrace", (-8.2, 1.7, 12.2), (-0.4, 1.3, 2.0), 28)
    scene.add("Visitor", at=(5.5, 0.91, 1.6), turn=76, size=[0.45, 1.8, 0.45], body="moving", mass=70.0, hidden=False,
              color=[0.3, 0.3, 0.3], scripts=[scene.runs("visitor")])
    world = dict(fog=0.0, exposure=1.9, film_tone=True, bloom=0.1)
    scene.write("architecture", world, ([-1.2, 1.4, 3.3], [-4.0, 0.85, -2.3]))


# ---------------------------------------------------------------- What both games are built from

def game_materials(scene):
    scene.surface("Yard", "ground", 3.5)
    scene.surface("Brick", "brick", 2.4)
    scene.surface("Concrete", "concrete", 3.0)
    scene.surface("Rust Red Iron", "iron", 1.6, [0.9, 0.16, 0.06])
    scene.surface("Blue Iron", "iron", 1.6, [0.03, 0.22, 0.62])
    scene.surface("Green Iron", "iron", 1.6, [0.12, 0.42, 0.14])
    scene.surface("Yellow Iron", "iron", 1.6, [1.0, 0.5, 0.03])
    scene.surface("Steel", "steel", 1.5, metallic=0.9)
    scene.surface("Steel Plate", "steel", 1.0, metallic=0.9, tiles=(2, 2))
    scene.plain("Dark Steel", [0.03, 0.032, 0.036], 0.45, 0.7)
    scene.plain("Window", [0.01, 0.014, 0.018], 0.08)
    scene.plain("Lit Window", [0.5, 0.35, 0.2], 0.3, glow=[1.6, 0.9, 0.35])
    scene.plain("Yellow Paint", [0.72, 0.42, 0.02], 0.6)
    scene.plain("Green Light", [0.1, 0.5, 0.15], 0.4, glow=[0.4, 5.0, 1.0])
    scene.plain("Red Light", [0.02, 0.0, 0.0], 0.9, glow=[1.5, 0.01, 0.005])


def game_objects(scene):
    gone = lambda life: [scene.runs("effects", life=life)]
    scene.reusable("Hit", shape="sparks", size=0.06, color=[1.0, 0.6, 0.2], power=1.0, reach=0.5, sway=0.1,
                   body="none", scripts=gone(0.25))
    scene.reusable("Spark Burst", shape="sparks", size=0.5, color=[1.0, 0.45, 0.1], power=4.0, reach=1.6, sway=0.2,
                   body="none", scripts=gone(0.7))
    scene.reusable("Smoke Burst", shape="smoke", size=0.8, color=[0.12, 0.12, 0.12], power=2.0, reach=2.5, sway=0.4,
                   body="none", scripts=gone(2.2))
    scene.reusable("Dust Burst", shape="dust", size=1.5, color=[0.7, 0.62, 0.5], power=2.0, sway=0.5,
                   body="none", scripts=gone(1.2))
    bolt = dict(shape="sphere", body="none", size=[0.035, 0.035, 0.22], color=[1.0, 0.3, 0.1], glow=10.0)
    scene.reusable("Drone Bolt", **bolt, scripts=[scene.runs("bolt")])
    scene.reusable("Drone", model="drone", body="moving", mass=12.0, scripts=[scene.runs("drone")])
    scene.reusable("Medkit", model="medkit", body="none", size=1.3, scripts=[scene.runs("medkit")])


def container(scene, x, z, turn, color, y=0.0, long=6.1):
    """A shipping container: its iron walls, the frame, and the doors."""
    wide, high = 2.44, 2.6
    a, b = (wide, long) if turn == 0 else (long, wide)
    scene.box("Container", f"{color} Iron", (x - a / 2 + 0.05, y + 0.08, z - b / 2 + 0.05), (x + a / 2 - 0.05, y + high - 0.05, z + b / 2 - 0.05))
    for across in (-1, 1):
        for along in (-1, 1):
            px, pz = x + across * (a / 2 - 0.07), z + along * (b / 2 - 0.07)
            scene.box("Container Post", "Dark Steel", (px - 0.07, y, pz - 0.07), (px + 0.07, y + high, pz + 0.07))
    for level in (y, y + high - 0.12):
        for way in (-1, 1):
            scene.box("Container Edge", "Dark Steel", (x - a / 2, level, z + way * (b / 2 - 0.05) - 0.05), (x + a / 2, level + 0.12, z + way * (b / 2 - 0.05) + 0.05))
            scene.box("Container Edge", "Dark Steel", (x + way * (a / 2 - 0.05) - 0.05, level, z - b / 2), (x + way * (a / 2 - 0.05) + 0.05, level + 0.12, z + b / 2))


def building(scene, low, high, faces, material="Brick", lit=()):
    """A house with rows of windows. `faces` are the sides that have them: +x, -x, +z or -z."""
    (x0, z0), (x1, z1) = low, high[:2]
    top = high[2]
    scene.box("Building", material, (x0, 0, z0), (x1, top, z1))
    scene.box("Building Base", "Concrete", (x0 - 0.06, 0, z0 - 0.06), (x1 + 0.06, 0.6, z1 + 0.06))
    scene.box("Building Edge", "Concrete", (x0 - 0.15, top, z0 - 0.15), (x1 + 0.15, top + 0.3, z1 + 0.15))
    number = 0
    for face in faces:
        along_x = face[1] == "z"
        start, end = (x0, x1) if along_x else (z0, z1)
        count = max(1, int((end - start) // 2.6))
        for row in range(max(1, int((top - 1.2) // 2.9))):
            for column in range(count):
                middle = start + (column + 0.5) * (end - start) / count
                y = 1.6 + row * 2.9
                place = {"+x": x1, "-x": x0, "+z": z1, "-z": z0}[face]
                out = 1 if face[0] == "+" else -1
                number += 1

                def part(name, kind, half, bottom, height, depth):
                    near, far = sorted([place - out * 0.02, place + out * depth])
                    if along_x:
                        scene.box(name, kind, (middle - half, bottom, near), (middle + half, bottom + height, far))
                    else:
                        scene.box(name, kind, (near, bottom, middle - half), (far, bottom + height, middle + half))

                part("Window", "Lit Window" if number in lit else "Window", 0.62, y, 1.5, 0.012)
                part("Window Sill", "Concrete", 0.78, y - 0.14, 0.14, 0.14)
                part("Window Lintel", "Concrete", 0.78, y + 1.5, 0.2, 0.05)
                part("Window Bar", "Dark Steel", 0.03, y, 1.5, 0.04)
                part("Window Bar", "Dark Steel", 0.62, y + 0.95, 0.05, 0.04)


def stripes(scene, x0, x1, z, name="Yellow Line"):
    scene.box(name, "Yellow Paint", (x0, 0.0, z - 0.06), (x1, 0.006, z + 0.06), body="none")


def outside_light(scene, high, turn, color, power):
    scene.folder = None
    scene.sun(high, turn, color, power)
    scene.add("Sky", "sky", folder="Light",
              sky=dict(source="physical", zenith=[0.1, 0.103, 0.108], horizon=[0.13, 0.133, 0.138], haze=0.02,
                       turn=0.0, strength=2.3, background=True))


# ---------------------------------------------------------------- Third person

def third_person():
    scene = Scene("Old Harbor", ["Level", "Buildings", "Containers", "Props", "Items", "Enemies", "Zones", "Light"])
    scene.code("shared/player", "shared/hud", "shared/effects", "third/guard", "shared/drone", "shared/bolt",
               "third/key_card", "shared/door", "shared/medkit", "third/checkpoint", "third/platform", "third/hazard",
               "third/goal", "third/progress")
    game_materials(scene)
    game_objects(scene)
    scene.reusable("Guard", model="guard", body="moving", mass=80.0, animator=dict(clip="Idle"), scripts=[scene.runs("guard")])
    scene.reusable("Key Card", body="none", size=[0.22, 0.14, 0.012], material="Green Light", scripts=[scene.runs("key_card")])
    scene.reusable("Checkpoint", body="none", hidden=True, size=[6.0, 3.0, 2.0], scripts=[scene.runs("checkpoint")])
    scene.reusable("Steel Door", size=[3.0, 2.9, 0.2], material="Steel Plate", scripts=[scene.runs("door")])

    scene.folder = "Level"
    scene.box("Yard Floor", "Yard", (-10, -0.6, -16), (10, 0, 8))
    scene.box("Dock Floor", "Yard", (-10, -0.6, -50), (10, 0, -23))
    scene.box("Canal Floor", "Concrete", (-10, -9, -23), (10, -8.4, -16))
    scene.box("Canal Wall", "Concrete", (-10, -9, -16), (10, -0.6, -15.5))
    scene.box("Canal Wall", "Concrete", (-10, -9, -23.5), (10, -0.6, -23))
    for z in (-16.15, -22.85):
        for x in range(-9, 10, 2):
            if abs(x) > 1.5:
                scene.add("Railing Post", "post", (x, 0, z + (0.3 if z > -20 else -0.3)), size=[0.05, 1.0, 0.05], material="Yellow Paint")
        for side in (-1, 1):
            for y in (0.5, 0.97):
                zz = z + (0.3 if z > -20 else -0.3)
                low, high = sorted([side * 2.9, side * 9.0])
                scene.box("Railing", "Yellow Paint", (low, y, zz - 0.025), (high, y + 0.05, zz + 0.025))
        stripes(scene, -2.5, 2.5, z + (0.3 if z > -20 else -0.3))
    scene.add("Platform", at=(0, -0.13, -17.4), size=[2.8, 0.24, 2.6], material="Steel Plate",
              scripts=[scene.runs("platform", way=[0.0, 0.0, -4.2])])
    # A wall across the dock with a door in the steam.
    scene.box("Inner Wall", "Brick", (-10, 0, -31.3), (-1.5, 3.6, -30.9))
    scene.box("Inner Wall", "Brick", (1.5, 0, -31.3), (10, 3.6, -30.9))
    scene.box("Inner Wall Top", "Concrete", (-10, 3.6, -31.35), (10, 3.8, -30.85))
    scene.box("Pipe Box", "Dark Steel", (-1.5, 2.7, -31.35), (1.5, 3.6, -30.85))
    # The way out.
    scene.box("Outer Wall", "Brick", (-10, 0, -44.3), (-1.5, 4.4, -43.9))
    scene.box("Outer Wall", "Brick", (1.5, 0, -44.3), (10, 4.4, -43.9))
    scene.box("Outer Wall Middle", "Brick", (-1.5, 2.9, -44.3), (1.5, 4.4, -43.9))
    scene.box("Outer Wall Top", "Concrete", (-10.0, 4.4, -44.35), (10, 4.6, -43.85))
    scene.put("Steel Door", (0, 1.45, -43.82), scripts=[scene.runs("door", needs="key card", near=3.5)])
    scene.box("Exit Sign", "Green Light", (-0.5, 3.1, -43.9), (0.5, 3.3, -43.86), body="none")
    # Where the key card is.
    scene.box("Loading Deck", "Concrete", (-10, 0, -43.9), (-5.2, 1.7, -37.5))
    scene.box("Loading Deck Edge", "Yellow Paint", (-5.24, 1.58, -43.9), (-5.19, 1.705, -37.5))

    scene.folder = "Buildings"
    building(scene, (-18, -16), (-10, 8, 7.4), ["+x"], lit=(3, 9))
    building(scene, (10, -7), (18, 8, 10.2), ["-x"], lit=(4,))
    building(scene, (10, -23), (17, -7, 6.2), ["-x"], "Concrete", lit=(2,))
    building(scene, (-18, -37), (-10, -16, 9.6), ["+x"], lit=(5, 12))
    building(scene, (10, -44), (18, -23, 7.0), ["-x"], lit=(7,))
    building(scene, (-18, -52), (-10, -37, 6.4), ["+x"])
    building(scene, (10, -52), (18, -44, 9.0), ["-x"])
    building(scene, (-9, -62), (9, -50, 11.0), ["+z"], lit=(2, 8, 13))
    building(scene, (-10, 8), (10, 14, 3.4), ["-z"], lit=(6,))

    scene.folder = "Containers"
    container(scene, -6.2, -3.5, 0, "Rust Red")
    container(scene, -6.2, -3.3, 0, "Blue", 2.6)
    container(scene, 6.4, -1.5, 0, "Green")
    container(scene, 4.9, -12.9, 90, "Blue")
    container(scene, 7.0, -27.0, 0, "Yellow")
    container(scene, -7.2, -27.2, 0, "Rust Red")
    container(scene, 6.6, -37.5, 0, "Blue")
    container(scene, 6.6, -37.2, 0, "Rust Red", 2.6)

    scene.folder = "Props"
    for x, z, turn in [(-2.9, 2.0, 12), (-3.2, -9.2, 85), (2.2, -6.9, -6), (2.6, -28.2, 8), (-2.5, -35.2, -10), (2.0, -38.6, 4)]:
        scene.model("barrier", (x, 0, z), turn)
    for x, y, z, turn in [(3.4, 0, 2.3, 8), (3.5, 0.46, 2.35, -3), (3.3, 0, 1.4, 20), (-4.0, 0, -7.9, 90),
                          (-7.7, 0, -12.7, 6), (-7.6, 0.46, -12.6, -4), (-6.1, 0, -12.5, 30), (3.6, 0, -33.0, 85),
                          (-4.3, 0, -40.6, 90), (-4.55, 0, -41.9, 92), (-4.5, 0.46, -41.95, 88), (-9.3, 1.7, -43.3, 2)]:
        scene.model("chest", (x, y, z), turn)
    for x, z in [(4.6, 2.9), (5.25, 3.0), (-8.9, 0.6), (-9.2, 1.3), (8.9, -8.6), (9.3, -9.3), (8.5, -9.4),
                 (-9.3, -24.2), (9.3, -32.0), (8.7, -32.3), (-9.2, -32.0), (3.0, -42.9), (3.7, -43.2)]:
        scene.model("barrel", (x, 0, z), x * 40 % 360)
    for x, y, z, turn in [(4.3, 0, 1.2, 10), (4.2, 0.34, 1.25, 40), (-8.3, 0, -9.8, 15), (-7.9, 0, -9.3, 70), (-9.3, 1.7, -38.4, 30), (-8.8, 1.7, -38.2, 5)]:
        scene.model("cardboard-box", (x, y, z), turn)

    scene.folder = "Items"
    scene.put("Key Card", (-7.4, 2.45, -41.0), scripts=[scene.runs("key_card")])
    scene.put("Medkit", (7.9, 0.02, -14.7), 30)
    scene.put("Medkit", (8.6, 0.02, -42.6), 70)

    scene.folder = "Enemies"
    scene.put("Guard", (-3.0, 0.96, -11.2), 180, scripts=[scene.runs("guard", patrol=[6.0, 0.0, 0.6])])
    scene.put("Guard", (3.3, 0.96, -35.4), scripts=[scene.runs("guard", patrol=[-6.6, 0.0, -1.0], patrol_speed=1.3)])
    scene.put("Drone", (-1.0, 2.3, -40.0), 180)

    scene.folder = "Zones"
    scene.put("Checkpoint", (0, 1.5, -24.6), scripts=[scene.runs("checkpoint", goal="Wait for the steam to stop. Find the key card.")])
    scene.put("Checkpoint", (0, 1.5, -32.6), size=[4.0, 3.0, 1.6], scripts=[scene.runs("checkpoint", goal="Find the key card. It is on the loading deck.")])
    scene.put("Checkpoint", (0, 1.5, 2.6), scripts=[scene.runs("checkpoint", goal="Sneak past the guard and take the platform over the canal.")])
    scene.add("Steam Zone", at=(0, 1.35, -31.1), size=[3.0, 2.7, 1.2], hidden=True, body="none", scripts=[scene.runs("hazard")])
    for x in (-0.9, 0.0, 0.9):
        scene.add("Steam", "smoke", (x, 0.15, -31.1), size=[0.5, 0.2, 0.5], color=[0.85, 0.87, 0.9], power=2.2, reach=2.6, sway=0.1, body="none")
    scene.add("Goal", at=(0, 1.5, -47.6), size=[14.0, 3.0, 4.0], hidden=True, body="none", scripts=[scene.runs("goal")])

    outside_light(scene, 46, 14, [1.0, 0.8, 0.56], 1.5)
    scene.lamp("Exit Light", (0, 3.0, -43.3), 2.0, 6.0, (0.3, 1.0, 0.45))
    scene.lamp("Key Card Light", (-7.4, 3.3, -41.0), 2.0, 5.0, (0.3, 1.0, 0.45))
    for x, z in [(-9.85, -20.0), (9.85, -25.2), (-9.85, -33.6)]:
        scene.model("wall-lamp", (x, 2.6, z), 90 if x < 0 else -90, name="Wall Lamp")
        scene.lamp("Lamp", (x * 0.96, 2.75, z), 2.5, 7.0)
    scene.model("soldier", (0, 0.97, 2.8), 180, name="Player", body="moving", mass=80.0, animator=dict(clip="Idle"),
                scripts=[scene.runs("player")])
    scene.write("third-person", dict(fog=0.006, exposure=0.5, clouds=0.35, film_tone=True, bloom=0.12, fog_height=12.0, temperature=0.12, saturation=1.1),
                ([1.3, 1.9, 6.4], [-0.5, 1.25, -1.0]))


# ---------------------------------------------------------------- First person

def first_person():
    scene = Scene("Container Yard", ["Level", "Buildings", "Containers", "Props", "Barrels", "Items", "Zones", "Light"])
    scene.code("shared/player", "first/weapon", "first/waves", "shared/hud", "shared/drone", "shared/bolt",
               "first/barrel", "shared/medkit", "first/ammo", "shared/door", "shared/effects")
    game_materials(scene)
    game_objects(scene)
    gone = lambda life: [scene.runs("effects", life=life)]
    scene.reusable("Heavy Drone", model="drone", body="moving", mass=30.0, size=1.6,
                   scripts=[scene.runs("drone", health=150.0, speed=2.0, pause=0.9, worth=30)])
    scene.reusable("Bullet", model="bullet", body="none", scripts=[scene.runs("bolt", speed=90.0, damage=25.0, life=1.5)])
    scene.reusable("Muzzle Flash", shape="lamp", size=0.006, color=[1.0, 0.6, 0.25], power=3.0, reach=5.0, scripts=gone(0.06))
    scene.reusable("Blast", shape="lamp", size=0.05, color=[1.0, 0.5, 0.18], power=120.0, reach=16.0, scripts=gone(0.3))
    scene.reusable("Blast Fire", shape="sparks", size=1.1, color=[1.0, 0.42, 0.08], power=8.0, reach=3.0, sway=0.2, body="none", scripts=gone(0.9))
    scene.reusable("Barrel", model="barrel", scripts=[scene.runs("barrel")])
    scene.reusable("Ammo Box", model="chest", body="none", size=0.45, scripts=[scene.runs("ammo")])
    scene.reusable("Sliding Door", size=[2.4, 2.7, 0.14], material="Steel Plate", scripts=[scene.runs("door", near=3.2)])

    scene.folder = "Level"
    scene.box("Yard Floor", "Yard", (-17, -0.6, -19), (17, 0, 17))
    for x in (-5.0, 5.0):
        scene.box("Yellow Line", "Yellow Paint", (x - 0.06, 0, -15), (x + 0.06, 0.006, 13), body="none")
    for z in (-15, -1, 13):
        stripes(scene, -5, 5, z)
    # The store room, with supplies inside.
    scene.box("Store Wall", "Brick", (-17, 0, -12.2), (-10.2, 3.4, -11.9))
    scene.box("Store Wall", "Brick", (-10.5, 0, -19), (-10.2, 3.4, -16.9))
    scene.box("Store Wall", "Brick", (-10.5, 0, -14.5), (-10.2, 3.4, -12.2))
    scene.box("Store Wall Top", "Brick", (-10.5, 2.7, -16.9), (-10.2, 3.4, -14.5))
    scene.box("Store Roof", "Concrete", (-17, 3.4, -19), (-10.0, 3.65, -11.7))
    scene.put("Sliding Door", (-10.1, 1.35, -15.7), 90)
    # A deck to shoot from, with a ramp.
    scene.box("Deck", "Steel", (10.5, 1.5, -6), (17, 1.7, 2))
    scene.box("Deck Side", "Concrete", (10.6, 0, -5.9), (17, 1.5, 1.9))
    scene.add("Ramp", at=(13.75, 0.74, 4.95), rotation=[15.9, 0, 0], size=[2.6, 0.16, 6.2], material="Steel")
    for y in (2.2, 2.65):
        scene.box("Railing", "Yellow Paint", (10.55, y, -5.95), (10.6, y + 0.05, 1.95))
    for z in (-5.9, -3.3, -0.7, 1.9):
        scene.add("Railing Post", "post", (10.575, 1.7, z), size=[0.05, 1.0, 0.05], material="Yellow Paint")

    scene.folder = "Buildings"
    building(scene, (-25, -19), (-17, 17, 8.2), ["+x"], lit=(4, 15, 22))
    building(scene, (17, -19), (25, 17, 10.6), ["-x"], lit=(3, 12, 30))
    building(scene, (-17, -27), (17, -19, 9.4), ["+z"], lit=(6, 11, 19, 27))
    building(scene, (-17, 17), (17, 24, 7.2), ["-z"], "Concrete", lit=(5, 9))

    scene.folder = "Containers"
    container(scene, -8.0, 1.5, 0, "Rust Red")
    container(scene, -8.0, 1.2, 0, "Blue", 2.6)
    container(scene, 6.9, -11.5, 90, "Blue")
    container(scene, 7.3, -11.5, 90, "Yellow", 2.6)
    container(scene, -12.5, -6.2, 90, "Green")
    container(scene, 7.6, 7.5, 0, "Green")
    container(scene, -3.2, -16.4, 90, "Rust Red")
    container(scene, -13.4, 11.0, 0, "Yellow")
    container(scene, 1.5, 15.0, 90, "Blue")

    scene.folder = "Props"
    for x, z, turn in [(-1.4, 2.5, 4), (0.3, 2.45, -5), (3.3, -4.0, 86), (-3.6, -6.0, 12), (-2.0, -6.2, -4), (2.4, -8.5, 30), (-4.6, 8.7, 75), (11.9, -9.2, 3), (13.2, 11.0, 60)]:
        scene.model("barrier", (x, 0, z), turn)
    for x, y, z, turn in [(-3.1, 0, -1.7, 15), (-3.0, 0.46, -1.75, 4), (-4.4, 0, -1.5, 80), (4.2, 0, 4.2, -12), (4.25, 0.46, 4.2, 6),
                          (-16.2, 0, -13.0, 2), (-16.2, 0.46, -13.0, -3), (-14.8, 0, -12.7, 4), (-16.5, 0, -18.0, 88), (15.9, 1.7, -5.3, 5), (1.0, 0, -12.4, 50)]:
        scene.model("chest", (x, y, z), turn)
    for x, y, z, turn in [(-5.9, 0, -1.4, 20), (4.0, 0, 5.3, 50), (-13.3, 0, -18.4, 12), (-13.9, 0, -18.5, 70), (-13.6, 0.34, -18.45, 30), (11.4, 1.7, 1.3, 15)]:
        scene.model("cardboard-box", (x, y, z), turn)

    scene.folder = "Barrels"
    for x, z in [(2.1, -5.7), (2.8, -6.2), (-6.0, 5.6), (-5.9, 6.3), (4.0, -14.2), (-8.6, -9.0), (9.6, 2.7), (-1.0, -12.6), (-11.0, 7.3)]:
        scene.put("Barrel", (x, 0, z), x * 40 % 360)

    scene.folder = "Items"
    for x, y, z in [(-12.3, 0.0, -14.0), (16.0, 1.7, 0.9), (0.4, 0.0, -10.4)]:
        scene.put("Ammo Box", (x, y + 0.01, z), x * 25 % 360)
    for x, z in [(-15.0, -17.0), (15.8, 14.8), (-15.9, 4.0)]:
        scene.put("Medkit", (x, 0.02, z), x * 31 % 360)

    scene.folder = "Zones"
    for x, z in [(-9, 14.5), (14, 8), (9, -16), (-8.3, -14.2), (2.3, -17)]:
        scene.add("Drone Gate", at=(x, 2.4, z), size=0.4, hidden=True, body="none")

    outside_light(scene, 40, 48, [1.0, 0.8, 0.56], 1.5)
    for x, z, turn in [(-16.85, -4.0, 90), (-16.85, 8.0, 90), (16.85, -9.0, -90), (16.85, 13.0, -90)]:
        scene.model("wall-lamp", (x, 2.8, z), turn, name="Wall Lamp")
        scene.lamp("Lamp", (x * 0.97, 2.95, z), 2.5, 7.0)
    scene.lamp("Store Light", (-13.5, 3.1, -15.5), 3.0, 7.0)
    scene.add("Player", at=(0, 0.71, 9.5), size=[0.5, 1.4, 0.5], body="moving", mass=80.0, color=[0.2, 0.22, 0.2],
              scripts=[scene.runs("player", speed=4.2, run_speed=7.0, camera_distance=0.0, camera_height=0.95)])
    scene.model("pistol-hand", (0.13, 1.5, 8.68), name="Weapon", body="none", scripts=[scene.runs("weapon")])
    scene.add("Aim Dot", "sphere", (0, 1.65, 4.0), size=0.006, body="none", material="Red Light")
    scene.write("first-person", dict(fog=0.006, exposure=0.5, clouds=0.4, film_tone=True, bloom=0.12, fog_height=12.0, temperature=0.12, saturation=1.1),
                ([0.0, 1.65, 9.1], [0.0, 1.5, 0.0]))


house()
third_person()
first_person()
