"""Makes docs/outposts.json, a game with many levels: six stations of 9 to 49 rooms each, and an ending.

    python3 docs/outposts.py
    cargo run --release -- --open docs/outposts.json

It shows how a larger game is put together: every wall, crate, enemy and coin is one of a few reusable
objects, which all levels share with the code and the materials. Choose Game > Play From First Scene
to play all of it. `--times 4` makes each level four times as large, to see what that costs, and
`--out` writes it somewhere else.
"""

import argparse
import json
import random
from collections import deque
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROOM = 16.0
HIGH = 3.2
random.seed(11)

# ---------------------------------------------------------------- Code

ARENA = json.loads((ROOT / "docs" / "arena.json").read_text())
PERSON = next(one["mesh"] for one in ARENA["objects"] if one["name"] == "Player")
CODE = {
    "player": (ROOT / "src" / "player_script.rs").read_text(),
    "hud": '''use maximus::*;

/// Says something for a few seconds, below the numbers. All files can use it: `crate::hud::say("Hi")`.
pub fn say(text: impl std::fmt::Display) {
    remember("says", text.to_string());
}

game! {
    /// Shows the name of the level, what was collected, and what somebody says.
    pub struct Hud {
        said: String = String::new(),
        left: f32 = 0.0,
        next: Timer = Timer::new(),
    }
}

impl Game for Hud {
    fn start(&mut self) {
        say("Find the key. It opens the red gate.");
    }

    fn update(&mut self, dt: f32) {
        if !self.next.every(0.1, dt) {
            return;
        }
        let new: String = recall("says");
        if !new.is_empty() {
            self.said = new;
            self.left = 5.0;
            say("");
        }
        self.left -= 0.1;
        if self.left < 0.0 {
            self.said.clear();
        }
        let (coins, beaten) = (recall::<i32>("coins"), recall::<i32>("beaten"));
        show(format!("{}   Coins: {coins}   Beaten: {beaten}\\n{}", scene_name(), self.said));
    }

    fn died(&mut self, _who: Object) {
        count("beaten", 1);
    }
}
''',
    "blaster": '''use maximus::*;

script! {
    /// Shoots at what is in the middle of the picture, with the left mouse button or E, or the
    /// right trigger of a controller.
    pub struct Blaster {
        /// Seconds between two shots while it is held.
        pub pause: f32 = 0.2,
        wait: f32 = 0.0,
    }
}

impl Script for Blaster {
    fn update(&mut self, me: Object, dt: f32) {
        self.wait -= dt;
        if self.wait > 0.0 || !key(Key::MouseLeft) && !key(Key::E) && !key(Key::PadR2) {
            return;
        }
        self.wait = self.pause;
        let (eye, ahead) = (camera::position(), camera::forward());
        let goal = ray(eye, ahead, 60.0, Some(me)).map_or(eye + ahead * 60.0, |hit| hit.position);
        shoot("Bolt", me, me.position(), goal - me.position());
    }
}
''',
    "bolt": '''use maximus::*;

projectile! {
    /// What the player and the drones shoot. The Inspector makes a slower one of it for the drones.
    pub struct Bolt {}
}

impl Projectile for Bolt {
    fn flight() -> Flight {
        Flight::new().speed(32.0).damage(25.0).life(2.0)
    }
}
''',
    "grunt": '''use maximus::*;

enemy! {
    /// Runs to the player and hits. The Big Grunt and the Warden are variants with other values.
    pub struct Grunt {}
}

impl Enemy for Grunt {
    fn body() -> Body {
        Body::new().health(50.0).speed(3.0).sight(11.0).damage(6.0)
    }
}
''',
    "drone": '''use maximus::*;

enemy! {
    /// Flies, and shoots from far away.
    pub struct Drone {}
}

impl Enemy for Drone {
    fn body() -> Body {
        Body::new().flies().health(25.0).speed(3.5).sight(12.0).reach(8.0).pause(2.0)
    }

    fn attack(&mut self, me: Object, target: Object) {
        shoot("Drone Bolt", me, me.position(), target.position() - me.position());
    }
}
''',
    "engineer": '''use crate::hud::say;
use maximus::*;

character! {
    /// Lives in the station, and says something to the player who comes close.
    pub struct Engineer {
        /// What they say.
        pub says: String = "Good to see you!".into(),
    }
}

impl Character for Engineer {
    fn met(&mut self, _me: Object, _who: Object) {
        say(&self.says);
    }
}
''',
    "collect": '''use crate::hud::say;
use maximus::*;

pickup! {
    /// Coins and keys. What it counts is set in the Inspector.
    pub struct Collect {}
}

impl Pickup for Collect {
    fn taken(&mut self, _me: Object, _by: Object) {
        if self.item.counts != "coins" {
            say(format!("You have the {}.", self.item.counts));
        }
    }
}
''',
    "medkit": '''use maximus::*;

pickup! {
    /// Makes the player healthy again.
    pub struct Medkit {
        /// How much health it gives.
        pub health: f32 = 40.0,
    }
}

impl Pickup for Medkit {
    fn taken(&mut self, _me: Object, by: Object) {
        by.heal(self.health);
    }
}
''',
    "gate": '''use crate::hud::say;
use maximus::*;

door! {
    /// Slides into the floor. The red one in front of the exit needs the key of its level.
    pub struct Gate {}
}

impl Door for Gate {
    fn leaf() -> Leaf {
        Leaf::new().opens(vec3(0.0, -3.3, 0.0)).speed(4.0).near(4.0)
    }

    fn refused(&mut self, _me: Object, _who: Object) {
        say(format!("Locked. It needs the {}.", self.leaf.needs));
    }
}
''',
    "nest": '''use maximus::*;

spawner! {
    /// Sends grunts when the player comes close.
    pub struct Nest {}
}

impl Spawner for Nest {
    fn supply() -> Supply {
        Supply::new().brings("Grunt").every(4.0).most(2).total(3).near(13.0)
    }
}
''',
    "exit": '''use maximus::*;

trigger! {
    /// Leads to the next level.
    pub struct Exit {}
}

impl Trigger for Exit {
    fn entered(&mut self, _me: Object, _who: Object) {
        next_scene();
    }
}
''',
    "ending": '''use maximus::*;

game! {
    /// The rules of the last scene only. The other rules don't run here, and this doesn't run there.
    pub struct Ending {}
}

impl Game for Ending {
    fn start(&mut self) {
        let (coins, beaten) = (recall::<i32>("coins"), recall::<i32>("beaten"));
        let again = if uses_controller() { Key::PadA } else { Key::R };
        show(format!("You made it out!\\nCoins: {coins}   Beaten: {beaten}\\nPress {} to play again.", button_name(again)));
    }

    fn update(&mut self, _dt: f32) {
        if key_pressed(Key::R) || key_pressed(Key::PadA) {
            new_game();
        }
    }
}
''',
}
IDS = {name: place + 1 for place, name in enumerate(CODE)}
SCRIPTS = [dict(id=IDS[name], name=name, code=code) for name, code in CODE.items()]
RULES = [IDS["hud"], IDS["ending"]]


def runs(name, **values):
    own = {"script": IDS[name]}
    if values:
        own["values"] = values
    return own


# ---------------------------------------------------------------- Reusable objects

def frame(x, y, z):
    """The edges of a box, for what only the editor shows."""
    points, faces, wide = [], [], 0.05
    size = [x / 2, y / 2, z / 2]
    for along in range(3):
        others = [axis for axis in range(3) if axis != along]
        for a in [-1, 1]:
            for b in [-1, 1]:
                middle, half = [0, 0, 0], [wide / 2] * 3
                middle[others[0]], middle[others[1]] = a * size[others[0]], b * size[others[1]]
                half[along] = size[along] + wide / 2
                first = len(points)
                for corner in range(8):
                    side = [1 if corner >> axis & 1 else -1 for axis in range(3)]
                    points.append([round(middle[i] + side[i] * half[i], 3) for i in range(3)])
                for face in ["0462", "1375", "0154", "2673", "0231", "4576"]:
                    faces.append(" ".join(str(first + int(corner)) for corner in face))
    text = ", ".join(" ".join(f"{part:g}" for part in point) for point in points)
    return dict(points=text, faces=", ".join(faces), smooth=35.0)


MATERIALS = []


def material(name, base, second, rough, scale, metallic=0.0):
    """Two colors that are mixed by the engine's Noise node."""
    nodes = [
        {"id": 1, "kind": "Material", "settings": {"roughness": rough, "metallic": metallic}},
        {"id": 2, "kind": "Constant3Vector", "settings": {"value": base}},
        {"id": 3, "kind": "Constant3Vector", "settings": {"value": second}},
        {"id": 4, "kind": "Noise", "settings": {"scale": scale, "levels": 5, "output_min": 0.0, "output_max": 1.0}},
        {"id": 5, "kind": "Lerp"},
    ]
    wires = [
        {"from": 2, "output": "out", "to": 5, "input": "a"},
        {"from": 3, "output": "out", "to": 5, "input": "b"},
        {"from": 4, "output": "out", "to": 5, "input": "alpha"},
        {"from": 5, "output": "out", "to": 1, "input": "base_color"},
    ]
    MATERIALS.append({"id": len(MATERIALS) + 1, "name": name, "source": {"nodes": {"graph": {"nodes": nodes, "wires": wires}}}})
    return len(MATERIALS)


PANEL = material("Panel", [0.34, 0.36, 0.38], [0.24, 0.26, 0.28], 0.55, 1.5)
FLOOR = material("Floor", [0.15, 0.16, 0.17], [0.21, 0.21, 0.21], 0.7, 0.8)
RUST = material("Rust", [0.32, 0.15, 0.07], [0.12, 0.09, 0.08], 0.8, 2.5)

REUSABLES = []
KNOWN = {}


def reusable(name, base=None, **parts):
    """Saves an object, or a variant of another one, and returns nothing: `put` finds it by name."""
    whole = dict(KNOWN[base]["object"]) if base else dict(shape="cube")
    whole.update(name=name, **parts)
    one = dict(id=len(REUSABLES) + 1, name=name, object=whole)
    if base:
        one["base"] = KNOWN[base]["id"]
    KNOWN[name] = one
    REUSABLES.append(one)


HALF = (ROOM - 3.0) / 2
reusable("Floor", material=FLOOR, scale=[ROOM, 0.4, ROOM])
reusable("Wall", material=PANEL, scale=[ROOM + 0.4, HIGH, 0.4])
reusable("Half Wall", "Wall", scale=[HALF, HIGH, 0.4])
reusable("Pillar", material=PANEL, scale=[0.9, HIGH, 0.9])
reusable("Barrier", material=RUST, scale=[3.2, 1.0, 0.5])
reusable("Crate", material=RUST, scale=[1.0, 1.0, 1.0], body="moving", mass=30.0)
reusable("Big Crate", "Crate", scale=[1.6, 1.6, 1.6], mass=120.0)
reusable("Light", shape="lamp", color=[1.0, 0.82, 0.6], scale=[0.1, 0.1, 0.1], power=14.0, reach=13.0)
reusable("Guide", shape="sphere", body="none", color=[0.2, 0.9, 1.0], glow=4.0, scale=[0.09, 0.09, 0.09])
BODY = dict(mesh=PERSON, body="moving", mass=70.0, roughness=0.5)
reusable("Grunt", **BODY, color=[0.5, 0.1, 0.07], scripts=[runs("grunt")])
reusable("Big Grunt", "Grunt", scale=[1.35, 1.35, 1.35], color=[0.4, 0.05, 0.16],
         scripts=[runs("grunt", health=150.0, speed=2.2, damage=15.0)])
reusable("Warden", "Big Grunt", scale=[1.7, 1.7, 1.7], color=[0.1, 0.02, 0.2],
         scripts=[runs("grunt", health=500.0, speed=2.6, damage=20.0, sight=15.0)])
reusable("Drone", shape="sphere", body="moving", mass=10.0, scale=[0.35, 0.22, 0.35],
         color=[0.1, 0.12, 0.14], metallic=True, roughness=0.3, scripts=[runs("drone")])
reusable("Bolt", shape="sphere", body="none", scale=[0.05, 0.05, 0.18], color=[0.3, 0.9, 1.0], glow=8.0,
         scripts=[runs("bolt")])
reusable("Drone Bolt", "Bolt", color=[1.0, 0.25, 0.1], scripts=[runs("bolt", speed=11.0, damage=8.0)])
reusable("Engineer", **BODY, color=[0.7, 0.42, 0.06], scripts=[runs("engineer")])
GOLD = dict(body="none", roughness=0.25, metallic=True, rotation=[90.0, 0.0, 0.0])
reusable("Coin", shape="torus", **GOLD, scale=[0.18, 0.18, 0.18], color=[0.9, 0.55, 0.1],
         scripts=[runs("collect", counts="coins")])
reusable("Key", "Coin", shape="cube", scale=[0.16, 0.5, 0.06], color=[0.9, 0.08, 0.05], glow=1.0, scripts=[runs("collect")])
reusable("Medkit", body="none", scale=[0.4, 0.3, 0.25], color=[0.85, 0.85, 0.85], scripts=[runs("medkit")])
reusable("Gate", material=PANEL, body="fixed", scale=[3.0, HIGH, 0.25], scripts=[runs("gate")])
reusable("Red Gate", "Gate", material=None, color=[0.5, 0.04, 0.03], scripts=[runs("gate")])
reusable("Nest", body="none", mesh=frame(1.0, 1.8, 1.0), color=[0.7, 0.12, 0.05], glow=1.0, scripts=[runs("nest")])
reusable("Exit", body="none", mesh=frame(5.0, 2.4, 5.0), color=[0.05, 0.55, 0.2], glow=1.0, scripts=[runs("exit")])
# Coins lie around in every direction; the turn is not part of what is saved.
TURNED = {"Coin": [90.0, 0.0, 0.0]}
for one in REUSABLES:
    one["object"].pop("rotation", None)
    if one["object"].get("material") is None:
        one["object"].pop("material", None)


def put(name, x, y, z, turn=0.0, called=None, folder=None, own=None):
    rotation = list(TURNED.get(name, [0.0, 0.0, 0.0]))
    rotation[1] += turn
    thing = dict(name=called or name, shape="cube", reusable=KNOWN[name]["id"],
                 position=[round(x, 2), round(y, 2), round(z, 2)])
    if any(rotation):
        thing["rotation"] = rotation
    if folder:
        thing["folder"] = folder
    if own:
        thing.update(own)
        thing["own"] = list(own)
    return thing


# ---------------------------------------------------------------- Levels

def maze(wide, deep):
    """Which rooms have a doorway between them. Every room can be reached."""
    doors, seen, trail = set(), {(0, 0)}, [(0, 0)]
    while trail:
        x, z = trail[-1]
        around = [(x + a, z + b) for a, b in [(1, 0), (-1, 0), (0, 1), (0, -1)]]
        fresh = [one for one in around if one not in seen and 0 <= one[0] < wide and 0 <= one[1] < deep]
        if not fresh:
            trail.pop()
            continue
        there = random.choice(fresh)
        doors.add(frozenset([(x, z), there]))
        seen.add(there)
        trail.append(there)
    # A few more, so that there are ways around.
    for _ in range(wide * deep // 5):
        x, z = random.randrange(wide - 1), random.randrange(deep - 1)
        doors.add(frozenset([(x, z), random.choice([(x + 1, z), (x, z + 1)])]))
    return doors


def walk(doors, start, closed=()):
    """How to get from a room to all others."""
    ways, line = {start: [start]}, deque([start])
    while line:
        here = line.popleft()
        for pair in doors:
            if here in pair:
                there = next(one for one in pair if one != here)
                if there not in ways and there not in closed:
                    ways[there] = ways[here] + [there]
                    line.append(there)
    return ways


def sky(power, tilt, tone, background=0.02):
    return [
        dict(name="Sun", shape="sun", position=[-3.0, 3.0, 0.0], rotation=[tilt, 35.0, 0.0],
             scale=[1.0, 1.0, 1.0], color=tone, power=power),
        dict(name="Sky", shape="sky", position=[0.0, 0.0, 0.0], scale=[1.0, 1.0, 1.0],
             sky=dict(source="physical", zenith=[0.1, 0.103, 0.108], horizon=[0.13, 0.133, 0.138],
                      haze=background, turn=0.0, strength=0.35, background=True)),
    ]


def player(x, z):
    return dict(name="Player", shape="cube", **BODY, color=[0.12, 0.3, 0.52], position=[x, 0.9, z],
                scale=[1.0, 1.0, 1.0], scripts=[runs("player", health=150.0), runs("blaster")])


def level(name, wide, deep, tone, tilt, hard, hints):
    """Rooms in a grid. The player starts in one corner, and the exit is as far away as it gets."""
    doors = maze(wide, deep)
    start = (0, 0)
    ways = walk(doors, start)
    # The exit has one way in only, which the red gate shuts.
    ends = [room for room in ways if sum(room in pair for pair in doors) == 1 and room != start]
    last = max(ends or [max(ways, key=lambda room: len(ways[room]))], key=lambda room: len(ways[room]))
    doors = {pair for pair in doors if last not in pair or ways[last][-2] in pair}
    open_ways = walk(doors, start, [last])
    far = [room for room in open_ways if room != start]
    key_room = max(far, key=lambda room: (len(open_ways[room]), room))
    key = f"key of {name}"
    at = lambda room: (room[0] * ROOM, -room[1] * ROOM)
    objects = sky(0.3, tilt, tone) + [player(*at(start))]

    for room in ways:
        x, z = at(room)
        objects.append(put("Floor", x, -0.2, z, folder="Building"))
    # Each wall once: what is between two rooms, and what is around all of them.
    for x in range(-1, wide):
        for z in range(deep):
            objects += side((x, z), (x + 1, z), doors, last, key)
    for x in range(wide):
        for z in range(-1, deep):
            objects += side((x, z), (x, z + 1), doors, last, key)

    spots = [(a * 5.2, b * 5.2) for a in [-1, 1] for b in [-1, 1]]
    hints = list(hints)
    for place, room in enumerate(sorted(ways, key=lambda room: (len(ways[room]), room))):
        x, z = at(room)
        objects.append(put("Light", x, 2.9, z, folder="Lights"))
        corners = [(x + a + random.uniform(-0.6, 0.6), z + b + random.uniform(-0.6, 0.6)) for a, b in spots]
        random.shuffle(corners)
        for number, (a, b) in enumerate(corners):
            what = random.choice(["Pillar", "Barrier", "Crate", "Big Crate", "Crates"])
            if what == "Pillar":
                objects.append(put(what, a, HIGH / 2, b, folder="Building"))
            elif what == "Barrier":
                objects.append(put(what, a, 0.5, b, random.choice([0.0, 90.0]), folder="Building"))
            elif what == "Crates":
                objects.append(put("Crate", a, 0.5, b, random.uniform(-9, 9), folder="Crates"))
                objects.append(put("Crate", a + 0.05, 1.5, b, random.uniform(-9, 9), folder="Crates"))
            else:
                objects.append(put(what, a, 0.5 if what == "Crate" else 0.8, b, random.uniform(-20, 20), folder="Crates"))
        for _ in range(random.randrange(2, 5)):
            a, b = random.uniform(-3, 3), random.uniform(-3, 3)
            objects.append(put("Coin", x + a, 0.7, z + b, random.uniform(0, 180), folder="Coins"))
        if room == start:
            objects.append(put("Engineer", x + 3.0, 0.9, z - 3.0,
                               own=dict(scripts=[runs("engineer", says=hints.pop(0))])))
            continue
        if room == last:
            objects.append(put("Exit", x, 1.2, z))
            objects.append(put("Warden" if hard > 3 else "Big Grunt", x + 3.5, 1.55 if hard > 3 else 1.22, z + 3.0, folder="Enemies"))
            continue
        if room == key_room:
            objects.append(put("Key", x, 0.9, z, own=dict(scripts=[runs("collect", counts=key)])))
        if place % 6 == 4 and hints:
            objects.append(put("Engineer", x + 3.0, 0.9, z + 2.0,
                               own=dict(scripts=[runs("engineer", says=hints.pop(0))])))
            continue
        if place % 5 == 3:
            objects.append(put("Medkit", x - 2.5, 0.15, z + 2.5))
        for _ in range(min(3, (random.random() < 0.3 + hard * 0.1) + (random.random() < hard * 0.15))):
            kind = random.choice(["Grunt", "Grunt", "Drone", "Drone" if hard < 3 else "Big Grunt"])
            up = {"Grunt": 0.9, "Big Grunt": 1.22, "Drone": 2.0}[kind]
            objects.append(put(kind, x + random.uniform(-3, 3), up, z + random.uniform(-3, 3), folder="Enemies"))
        if place % 7 == 5:
            objects.append(put("Nest", x + 3.5, 0.9, z - 3.5, folder="Enemies"))

    # Small lights on the floor lead to the key and from there to the exit.
    trail = open_ways[key_room] + walk(doors, key_room)[last][1:]
    for number, room in enumerate(trail):
        x, z = at(room)
        objects.append(put("Guide", x, 0.06, z, called=f"Guide {number + 1}", folder="Guides"))
    return scene(name, objects, [IDS["ending"]], ["Building", "Lights", "Crates", "Coins", "Enemies", "Guides"])


def side(one, other, doors, last, key):
    """What is between two rooms."""
    x, z = (one[0] + other[0]) / 2 * ROOM, -(one[1] + other[1]) / 2 * ROOM
    across = one[0] == other[0]
    turn = 0.0 if across else 90.0
    pair = frozenset([one, other])
    if pair not in doors:
        return [put("Wall", x, HIGH / 2, z, turn, folder="Building")]
    off = 1.5 + HALF / 2
    parts = [put("Half Wall", x + (way if across else 0), HIGH / 2, z + (0 if across else way), turn, folder="Building")
             for way in [-off, off]]
    if last in pair:
        parts.append(put("Red Gate", x, HIGH / 2, z, turn, own=dict(scripts=[runs("gate", needs=key)])))
    elif random.random() < 0.35:
        parts.append(put("Gate", x, HIGH / 2, z, turn))
    return parts


def scene(name, objects, rules_off, folders):
    return dict(version=14, name=name, world=dict(ARENA["world"], exposure=0.3, fog=0.008), objects=objects,
                materials=MATERIALS, scripts=SCRIPTS, rules_off=rules_off, reusables=REUSABLES, object_folders=folders)


def ending():
    objects = sky(0.35, -12.0, [1.0, 0.7, 0.45]) + [player(0.0, 0.0)]
    for x in range(-2, 3):
        for z in range(-2, 3):
            objects.append(put("Floor", x * ROOM, -0.2, z * ROOM, folder="Building"))
    for number in range(40):
        objects.append(put("Coin", random.uniform(-20, 20), 0.7, random.uniform(-25, -4), random.uniform(0, 180), folder="Coins"))
    for number in range(8):
        objects.append(put("Engineer", -7.0 + number * 2, 0.9, -6.0 - number % 3))
    return scene("Outside", objects, [IDS["hud"]], ["Building", "Coins"])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--times", type=int, default=1, help="how many times as many rooms each level has")
    parser.add_argument("--levels", type=int, default=6)
    parser.add_argument("--out", type=Path, default=ROOT / "docs" / "outposts.json")
    given = parser.parse_args()
    named = [
        ("Landing", 3, 3, [1.0, 0.95, 0.85], -42.0, 1),
        ("Storage", 4, 4, [1.0, 0.9, 0.75], -35.0, 2),
        ("Workshops", 5, 4, [0.95, 0.95, 1.0], -50.0, 2),
        ("Reactor", 5, 5, [1.0, 0.8, 0.6], -30.0, 3),
        ("Quarters", 6, 6, [0.85, 0.9, 1.0], -55.0, 3),
        ("Command", 7, 7, [1.0, 0.72, 0.55], -24.0, 4),
    ]
    hints = [
        "Follow the small blue lights. Shoot with the left mouse button or the right trigger.",
        "The drones shoot slowly. Walk to the side!",
        "White boxes make you healthy again.",
        "Some rooms send more and more of them. It ends at some point.",
        "The one at the exit is strong. Keep away from it.",
    ]
    levels = []
    for number in range(given.levels):
        name, wide, deep, tone, tilt, hard = named[number % len(named)]
        if number >= len(named):
            name = f"{name} {number // len(named) + 1}"
        levels.append(level(name, wide, deep * given.times, tone, tilt, hard, hints))
    levels.append(ending())
    first, *others = levels
    # What all levels share is in the first one only.
    for one in others:
        del one["materials"], one["scripts"], one["reusables"]
    first["others"] = others
    given.out.write_text(json.dumps(first, separators=(",", ":")) + "\n")
    print(given.out, *(f"{one['name']}: {len(one['objects'])} objects" for one in levels), sep="\n")


main()
