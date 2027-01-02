"""Makes docs/demolition.json, a street with buildings that can be shot down.

    python3 docs/demolition.py
    cargo run --release -- --open docs/demolition.json

Every column, floor, wall and window is an object of its own that is Breakable. Where they touch, they hold
together as one building. A small hole changes little, and with too few columns left, a part of the building or
all of it comes down. The red barrels explode when something hits them.
"""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ARENA = json.loads((ROOT / "docs" / "arena.json").read_text())

# ---------------------------------------------------------------- Code

CODE = {
    "player": (ROOT / "src" / "player_script.rs").read_text(),
    "launcher": '''use maximus::*;

script! {
    /// Shoots shells with the left mouse button, E or the right trigger of a controller. F or the left trigger
    /// throws an iron ball, and R or Y builds everything up again.
    pub struct Launcher {
        /// Seconds between two shots.
        pub pause: f32 = 0.6,
        /// How fast the ball is, in meters per second.
        pub throw: f32 = 32.0,
        wait: f32 = 0.0,
    }
}

const HELP: &str = "Left mouse button: shell    F: iron ball    R: build everything up again";

impl Script for Launcher {
    fn start(&mut self, _me: Object) {
        show(HELP);
    }

    fn update(&mut self, me: Object, dt: f32) {
        if key_pressed(Key::R) || key_pressed(Key::PadY) {
            restart();
        }
        if let Some(office) = Object::find("Office Column") {
            let stands = (office.standing() * 100.0).round();
            show(&format!("{HELP}\n{stands}% of the office stands"));
        }
        self.wait -= dt;
        let shoots = key(Key::MouseLeft) || key(Key::E) || key(Key::PadR2);
        let throws = key(Key::F) || key(Key::PadL2);
        if self.wait > 0.0 || !shoots && !throws {
            return;
        }
        self.wait = self.pause;
        let (eye, ahead) = (camera::position(), camera::forward());
        let goal = ray(eye, ahead, 150.0, Some(me)).map_or(eye + ahead * 150.0, |hit| hit.position);
        let from = me.position() + Vec3::Y * 0.6;
        let way = (goal - from).normalize();
        if shoots {
            shoot("Shell", me, from, way);
        } else if let Some(ball) = spawn("Ball", from + way * 1.2) {
            ball.set_velocity(way * self.throw + Vec3::Y * 2.0);
        }
    }
}
''',
    "shell": '''use maximus::*;

projectile! {
    /// Explodes where it hits.
    pub struct Shell {
        /// How far the explosion reaches, in meters. Concrete breaks up to about half of that.
        pub explosion: f32 = 4.5,
    }
}

impl Projectile for Shell {
    fn flight() -> Flight {
        Flight::new().speed(60.0).falls(3.0)
    }

    fn hit(&mut self, me: Object, hit: Hit) {
        explosion_by(me, hit.position, self.explosion, 80.0);
    }
}
''',
}
IDS = {name: place + 1 for place, name in enumerate(CODE)}
SCRIPTS = [dict(id=IDS[name], name=name, code=code) for name, code in CODE.items()]

# ---------------------------------------------------------------- Materials

MATERIALS = []


def material(name, nodes, wires):
    nodes = [dict(id=number, kind=kind, settings=settings) for number, (kind, settings) in nodes.items()]
    wires = [{"from": a, "output": "out", "to": b, "input": name} for a, b, name in wires]
    MATERIALS.append(dict(id=len(MATERIALS) + 1, name=name, source=dict(nodes=dict(graph=dict(nodes=nodes, wires=wires)))))
    return len(MATERIALS)


def spotted(name, base, second, rough, scale):
    """Two colors, mixed by spots that stay where they are on the surface when a piece falls."""
    return material(name, {
        1: ("Material", dict(roughness=rough)),
        2: ("Constant3Vector", dict(value=base)),
        3: ("Constant3Vector", dict(value=second)),
        4: ("TextureCoordinate", {}),
        5: ("Constant", dict(value=0.0)),
        6: ("Append", {}),
        7: ("Noise", dict(scale=scale, levels=6, output_min=0.0, output_max=1.0)),
        8: ("Lerp", {}),
    }, [(4, 6, "a"), (5, 6, "b"), (6, 7, "position"), (2, 8, "a"), (3, 8, "b"), (7, 8, "alpha"), (8, 1, "base_color")])


def bricks(name, base, second, mortar):
    """Rows of bricks of 25 by 8 cm, every other one moved by half a brick."""
    return material(name, {
        1: ("Material", dict(roughness=0.9)),
        2: ("TextureCoordinate", dict(u_tiling=4.0, v_tiling=12.0)),
        3: ("ComponentMask", dict(r=True, g=False, b=False, a=False)),
        4: ("ComponentMask", dict(r=False, g=True, b=False, a=False)),
        5: ("Floor", {}),
        6: ("Multiply", dict(b=0.5)),
        7: ("Add", {}),
        8: ("Frac", {}),
        9: ("Frac", {}),
        10: ("SmoothStep", dict(min=0.03, max=0.06)),
        11: ("SmoothStep", dict(min=0.1, max=0.16)),
        12: ("Multiply", {}),
        13: ("Constant3Vector", dict(value=mortar)),
        14: ("Constant3Vector", dict(value=base)),
        15: ("Constant3Vector", dict(value=second)),
        16: ("Constant", dict(value=0.0)),
        17: ("Append", {}),
        18: ("Noise", dict(scale=0.9, levels=5, output_min=0.0, output_max=1.0)),
        19: ("Lerp", {}),
        20: ("Lerp", {}),
    }, [(2, 3, "input"), (2, 4, "input"), (4, 5, "input"), (5, 6, "a"), (3, 7, "a"), (6, 7, "b"), (7, 8, "input"),
        (4, 9, "input"), (8, 10, "value"), (9, 11, "value"), (10, 12, "a"), (11, 12, "b"), (2, 17, "a"), (16, 17, "b"),
        (17, 18, "position"), (14, 19, "a"), (15, 19, "b"), (18, 19, "alpha"), (13, 20, "a"), (19, 20, "b"),
        (12, 20, "alpha"), (20, 1, "base_color")])


PLASTER = spotted("Plaster", [0.56, 0.52, 0.45], [0.42, 0.38, 0.32], 0.9, 1.2)
CONCRETE = spotted("Concrete", [0.36, 0.35, 0.33], [0.24, 0.235, 0.225], 0.85, 1.7)
BRICK = bricks("Brick", [0.36, 0.13, 0.08], [0.23, 0.08, 0.055], [0.34, 0.32, 0.29])
PLANKS = spotted("Planks", [0.33, 0.2, 0.1], [0.2, 0.115, 0.055], 0.75, 3.0)
ASPHALT = spotted("Asphalt", [0.085, 0.085, 0.09], [0.05, 0.05, 0.053], 0.9, 0.6)
STONE = spotted("Stone", [0.45, 0.42, 0.36], [0.3, 0.28, 0.24], 0.9, 1.3)

# ---------------------------------------------------------------- Objects

OBJECTS = []
NAMES = {}


def put(name, shape, at, size, folder, material=None, breaks=None, **more):
    NAMES[name] = NAMES.get(name, 0) + 1
    number = f" {NAMES[name]}" if NAMES[name] > 1 else ""
    own = dict(name=name + number, shape=shape, position=[round(part, 4) for part in at],
               scale=[round(part, 4) for part in size], body="fixed", folder=folder, **more)
    if material:
        own["material"] = material
    if breaks:
        own["breaks"] = breaks
    OBJECTS.append(own)
    return own


def made_of(substance, **more):
    return dict(substance=substance, **more)


def building(name, x, z, bays, storeys, front="Glass", high=3.2, wide=4.0, deep=4.5, wall=PLASTER):
    """Columns at every corner of every bay, floors on them, and walls in between that carry nothing."""
    concrete, brick = made_of("concrete"), made_of("brick")
    tall = high - 0.25
    for storey in range(storeys):
        low = storey * high
        for i in range(bays[0] + 1):
            for k in range(bays[1] + 1):
                put(f"{name} Column", "cube", [x + i * wide, low + tall / 2, z - k * deep], [0.4, tall, 0.4], name, CONCRETE, concrete)
        for i in range(bays[0]):
            for k in range(bays[1]):
                # The outer floors reach over the columns.
                left, right = (0.35 if i == 0 else 0), (0.35 if i == bays[0] - 1 else 0)
                near, far = (0.35 if k == 0 else 0), (0.35 if k == bays[1] - 1 else 0)
                put(f"{name} Floor", "cube",
                    [x + (i + 0.5) * wide + (right - left) / 2, low + high - 0.125, z - (k + 0.5) * deep + (near - far) / 2],
                    [wide + left + right, 0.25, deep + near + far], name, CONCRETE, concrete)
            # A wall up to the chest, and a window over it. The back is all brick.
            middle = x + (i + 0.5) * wide
            is_door = storey == 0 and i == bays[0] // 2
            if not is_door:
                put(f"{name} Wall", "cube", [middle, low + 0.45, z], [wide - 0.4, 0.9, 0.2], name, wall, brick)
                put(f"{name} Window", "cube", [middle, low + 0.9 + (tall - 0.9) / 2, z], [wide - 0.4, tall - 0.9, 0.05], name,
                    breaks=made_of("glass"), color=[0.03, 0.05, 0.06], roughness=0.06)
            put(f"{name} Back", "cube", [middle, low + tall / 2, z - bays[1] * deep], [wide - 0.4, tall, 0.2], name, BRICK, brick)
        for k in range(bays[1]):
            for i in [0, bays[0]]:
                put(f"{name} Side", "cube", [x + i * wide, low + tall / 2, z - (k + 0.5) * deep], [0.2, tall, deep - 0.4], name, BRICK, brick)


def shed(name, x, z):
    """Posts, beams, a roof and walls of wood."""
    wood = made_of("wood")
    for i in [0, 1]:
        for k in [0, 1]:
            put(f"{name} Post", "cube", [x + i * 5, 1.25, z - k * 4], [0.2, 2.5, 0.2], name, PLANKS, wood)
    for k in [0, 1]:
        put(f"{name} Beam", "cube", [x + 2.5, 2.6, z - k * 4], [5.2, 0.2, 0.2], name, PLANKS, wood)
    for number in range(5):
        put(f"{name} Roof", "cube", [x + 0.1 + number * 1.2, 2.74, z - 2], [1.18, 0.08, 4.8], name, PLANKS, wood)
    for side in [0, 1]:
        put(f"{name} Wall", "cube", [x + side * 5, 1.2, z - 2], [0.08, 2.4, 3.8], name, PLANKS, wood)
    put(f"{name} Back", "cube", [x + 2.5, 1.2, z - 4], [4.8, 2.4, 0.08], name, PLANKS, wood)


def barrel(x, z, up=0.0):
    put("Barrel", "post", [x, up, z], [0.32, 0.95, 0.32], "Barrels", color=[0.5, 0.03, 0.02], roughness=0.4,
        explodes=6.0)
    OBJECTS[-1].update(body="moving", mass=60.0)


def main():
    for one in ARENA["objects"]:
        if one["name"] in ("Sun", "Sky"):
            one = dict(one)
            if one["name"] == "Sun":
                one.update(rotation=[-34, 38, 0], power=3.0, color=[1.0, 0.91, 0.8])
            else:
                one["sky"] = dict(one["sky"], source="physical", strength=1.0)
            OBJECTS.append(one)
        if one["name"] == "Player":
            player = dict(one, position=[2.0, 0.9, 22.0], scripts=[dict(script=IDS["player"]), dict(script=IDS["launcher"])])
            OBJECTS.append(player)
    put("Ground", "plane", [0, 0, 0], [220, 1, 220], "Street", ASPHALT)
    building("Office", -6.0, 0.0, [3, 2], 5)
    building("House", 14.0, -2.0, [2, 2], 3, wall=BRICK)
    shed("Shed", -19.0, 4.0)
    # A tower that stands on its own.
    put("Chimney", "post", [-15.0, 0.0, -8.0], [1.1, 14.0, 1.1], "Chimney", BRICK, made_of("brick", size=0.9))
    put("Statue Foot", "cube", [-9.5, 0.5, 9.0], [1.6, 1.0, 1.6], "Statue", STONE, made_of("stone", joints=0.05))
    put("Statue", "sphere", [-9.5, 1.95, 9.0], [0.97, 0.97, 0.97], "Statue", STONE, made_of("stone"))
    for x, z, up in [(-5.0, -1.2, 0), (-5.0, -2.1, 0), (-4.2, -1.3, 0), (16.5, 1.2, 0), (17.3, 1.5, 0), (-16.5, 2.2, 0), (-9.0, -6.5, 0)]:
        barrel(x, z, up)
    put("Shell", "sphere", [0, 1, 60], [0.09, 0.09, 0.09], "Ammunition", color=[1.0, 0.5, 0.15], glow=12.0, hidden=True,
        scripts=[dict(script=IDS["shell"])])
    OBJECTS[-1]["body"] = "none"
    put("Ball", "sphere", [1, 1, 60], [0.45, 0.45, 0.45], "Ammunition", color=[0.12, 0.12, 0.13], roughness=0.35, metallic=True,
        hidden=True)
    OBJECTS[-1].update(body="moving", mass=1000.0)
    world = dict(ARENA["world"], exposure=0.3, fog=0.004)
    folders = []
    for one in OBJECTS:
        if one.get("folder") and one["folder"] not in folders:
            folders.append(one["folder"])
    made = dict(version=ARENA["version"], name="Demolition", world=world, objects=OBJECTS, materials=MATERIALS,
                scripts=SCRIPTS, object_folders=folders)
    out = ROOT / "docs" / "demolition.json"
    out.write_text(json.dumps(made, separators=(",", ":")) + "\n")
    print(out, len(OBJECTS), "objects")


main()
