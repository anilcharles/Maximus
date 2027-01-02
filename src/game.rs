//! Runs the scripts of a scene while it plays.
//!
//! scripts.rs makes the WebAssembly module, and script_api.rs is the other side of every function
//! here: both must match. The scripts run in the steps of physics.rs, so they are the same on every
//! computer. They change a copy of the document, which is gone when the game stops.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use glam::{Mat4, Quat, Vec3, vec3};
use wasmi::{
    Caller, Config, Engine, Extern, Instance, Linker, Memory, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};
use winit::keyboard::KeyCode;

use crate::{
    attached::{Place as BonePlace, bone_in_scene, inward, outward},
    camera::Camera,
    characters::{Characters, Order},
    controllers,
    cues::{CueKind, Value as CueValue, word},
    destruction::Breakage,
    document::{Body, CONE_ANGLES, Document, Library, Object, Shape, angles_of, turn_of},
    editor::Level,
    faces::{Said as SaidAloud, SharedVoice, Voice},
    hearing::{At, MOMENTS, OWN, Order as SoundOrder},
    music::SECTION,
    music_player::{Place, is_in},
    particle_settings::{Kind, Said},
    physics::{Physics, STEP},
    routes::Route,
    saves,
    scripts::{Built, Described},
    synth::hit_word,
    tracks::Mark,
};

/// How much one step may do. Far more than any game needs, and still over in a few seconds.
const FUEL: u64 = if cfg!(test) { 20_000_000 } else { 400_000_000 };
/// The first step may prepare a lot.
const FUEL_AT_START: u64 = 5 * FUEL;
/// What asking for a way counts for: about as much as it takes.
const WAY_FUEL: u64 = 20_000;
const MOST_MEMORY: usize = 256 << 20;
/// How many copies there are at once. A script that makes them without end has to stop at some point.
const MOST_OBJECTS: usize = if cfg!(test) { 500 } else { 20_000 };
/// How many bodies of those who died lie around. The oldest goes when there are more.
const MOST_DEAD: usize = 20;
/// Only the feet of so many characters follow the ground, and only this close to the camera, in meters.
/// Further away, nobody sees it.
const MOST_STANDING: usize = 24;
const STANDS_FROM: f32 = 40.0;
/// Lines in the console for each step, and letters in each.
const MOST_LINES: usize = 20;
const MOST_LETTERS: usize = 2000;
/// How many things scripts can say about sounds in one step.
const MOST_ORDERS: usize = 1000;
/// Everything that scripts remember, in letters. Far more than any game needs.
const MOST_REMEMBERED: usize = 1 << 20;
/// Each one waits for the disk.
const MOST_WRITES: usize = 10;
/// How close the camera is to a wall at least.
const WALL: f32 = 0.2;
/// `NOTHING` in script_api.rs.
const NOTHING: u32 = u32::MAX;
/// The part of an object's number that is its place in the list. `PLACE` in script_api.rs.
const PLACE: u32 = (1 << 20) - 1;

/// What each `Key` in script_api.rs is, in the same order.
#[rustfmt::skip]
pub const KEYS: [(&str, &[Button]); 66] = {
    use Button::{Key, Mouse, Pad};
    use controllers as pad;
    use KeyCode::*;
    [
        ("A", &[Key(KeyA)]), ("B", &[Key(KeyB)]), ("C", &[Key(KeyC)]), ("D", &[Key(KeyD)]),
        ("E", &[Key(KeyE)]), ("F", &[Key(KeyF)]), ("G", &[Key(KeyG)]), ("H", &[Key(KeyH)]),
        ("I", &[Key(KeyI)]), ("J", &[Key(KeyJ)]), ("K", &[Key(KeyK)]), ("L", &[Key(KeyL)]),
        ("M", &[Key(KeyM)]), ("N", &[Key(KeyN)]), ("O", &[Key(KeyO)]), ("P", &[Key(KeyP)]),
        ("Q", &[Key(KeyQ)]), ("R", &[Key(KeyR)]), ("S", &[Key(KeyS)]), ("T", &[Key(KeyT)]),
        ("U", &[Key(KeyU)]), ("V", &[Key(KeyV)]), ("W", &[Key(KeyW)]), ("X", &[Key(KeyX)]),
        ("Y", &[Key(KeyY)]), ("Z", &[Key(KeyZ)]),
        ("Digit0", &[Key(Digit0), Key(Numpad0)]), ("Digit1", &[Key(Digit1), Key(Numpad1)]),
        ("Digit2", &[Key(Digit2), Key(Numpad2)]), ("Digit3", &[Key(Digit3), Key(Numpad3)]),
        ("Digit4", &[Key(Digit4), Key(Numpad4)]), ("Digit5", &[Key(Digit5), Key(Numpad5)]),
        ("Digit6", &[Key(Digit6), Key(Numpad6)]), ("Digit7", &[Key(Digit7), Key(Numpad7)]),
        ("Digit8", &[Key(Digit8), Key(Numpad8)]), ("Digit9", &[Key(Digit9), Key(Numpad9)]),
        ("Up", &[Key(ArrowUp)]), ("Down", &[Key(ArrowDown)]),
        ("Left", &[Key(ArrowLeft)]), ("Right", &[Key(ArrowRight)]),
        ("Space", &[Key(Space)]), ("Enter", &[Key(Enter), Key(NumpadEnter)]),
        ("Tab", &[Key(Tab)]), ("Backspace", &[Key(Backspace)]),
        ("Shift", &[Key(ShiftLeft), Key(ShiftRight)]),
        ("Control", &[Key(ControlLeft), Key(ControlRight)]),
        ("Alt", &[Key(AltLeft), Key(AltRight)]),
        ("MouseLeft", &[Mouse(0)]), ("MouseRight", &[Mouse(1)]), ("MouseMiddle", &[Mouse(2)]),
        ("PadA", &[Pad(pad::Pad::A)]),
        ("PadB", &[Pad(pad::Pad::B)]),
        ("PadX", &[Pad(pad::Pad::X)]),
        ("PadY", &[Pad(pad::Pad::Y)]),
        ("PadUp", &[Pad(pad::Pad::Up)]),
        ("PadDown", &[Pad(pad::Pad::Down)]),
        ("PadLeft", &[Pad(pad::Pad::Left)]),
        ("PadRight", &[Pad(pad::Pad::Right)]),
        ("PadL1", &[Pad(pad::Pad::L1)]),
        ("PadR1", &[Pad(pad::Pad::R1)]),
        ("PadL2", &[Pad(pad::Pad::L2)]),
        ("PadR2", &[Pad(pad::Pad::R2)]),
        ("PadL3", &[Pad(pad::Pad::L3)]),
        ("PadR3", &[Pad(pad::Pad::R3)]),
        ("PadStart", &[Pad(pad::Pad::Start)]),
        ("PadBack", &[Pad(pad::Pad::Back)]),
    ]
};

/// A key of the keyboard, or a button of the mouse or of a controller.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Button {
    Key(KeyCode),
    /// 0 is the left one, 1 the right one and 2 the middle one.
    Mouse(u8),
    Pad(controllers::Pad),
}

/// What the person does with the keyboard, the mouse and controllers. A copy of it is in `Host` during a step.
#[derive(Clone, Default, Debug)]
pub struct Input {
    pub held: HashSet<Button>,
    /// Since the last step. A key can be pressed and let go between two of them.
    pub pressed: HashSet<Button>,
    pub mouse: [f32; 2],
    /// The left and the right one of a controller: to the right, and up.
    pub sticks: [[f32; 2]; 2],
    pub triggers: [f32; 2],
    /// The right stick with the speed and the direction that the player chose.
    pub look: [f32; 2],
    pub maker: controllers::Maker,
    /// A controller was used last, and not the keyboard or the mouse.
    pub by_controller: bool,
}

impl Input {
    /// Everything is let go.
    pub fn clear(&mut self) {
        self.held.clear();
        self.let_go_of_sticks();
    }

    pub fn let_go_of_sticks(&mut self) {
        self.sticks = Default::default();
        self.triggers = Default::default();
        self.look = Default::default();
    }

    pub fn set(&mut self, button: Button, is_down: bool) {
        if is_down {
            self.by_controller = matches!(button, Button::Pad(_));
        }
        if !is_down {
            self.held.remove(&button);
        } else if self.held.insert(button) {
            self.pressed.insert(button);
        }
    }
}

/// How the camera stays with an object.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Following {
    object: usize,
    distance: f32,
    height: f32,
    /// How far to the right of the object the camera looks, for a view over a shoulder.
    side: f32,
}

/// What scripts remember from scene to scene, by its name.
pub type Memories = BTreeMap<String, String>;

/// Which scene of the project is played.
#[derive(Clone, Default, Debug)]
pub struct Stage {
    /// The names of all scenes, in the order of their tabs.
    pub scenes: Vec<String>,
    /// Where this one is among them.
    pub place: usize,
    /// What the scenes before it remembered.
    pub memories: Memories,
    /// What saved games know each scene by: `Document::lasting_number`.
    pub numbers: Vec<u64>,
    pub saves: saves::Shared,
}

impl Stage {
    fn number(&self, place: usize) -> u64 {
        let name = self.scenes.get(place).map_or("", String::as_str);
        let number = self.numbers.get(place).copied();
        number.unwrap_or_else(|| number_of_scene(name))
    }

    /// The scene where a game was saved. One that was made again has another number, but maybe the name.
    pub fn find(&self, game: &saves::SavedGame) -> Option<usize> {
        let same = (0..self.scenes.len()).find(|place| self.number(*place) == game.scene_number);
        same.or_else(|| self.scenes.iter().position(|scene| *scene == game.scene))
    }
}

/// The number of a scene that never had another name. It is the same in every version of Maximus.
pub fn number_of_scene(name: &str) -> u64 {
    // Programs that read JSON know whole numbers up to here.
    saves::number_of(name.as_bytes()) >> 11
}

/// An object, if it stays apart from others, and where it is.
type Member = (usize, bool, Vec3);

/// Everything with a script by where it is, so that nobody has to ask all others.
#[derive(Default)]
struct Crowd {
    /// The objects, and if they stay apart from each other.
    members: BTreeMap<usize, bool>,
    /// What is in each square, as it was when someone asked first in this step.
    /// Sorted, so that sums are the same on every computer.
    squares: BTreeMap<(i32, i32), Vec<Member>>,
    is_fresh: bool,
}

/// How large a square of `Crowd` is, in meters.
const SQUARE: f32 = 2.0;

impl Crowd {
    fn square(at: Vec3) -> (i32, i32) {
        (
            (at.x / SQUARE).floor() as i32,
            (at.z / SQUARE).floor() as i32,
        )
    }

    /// Everything that is up to `far` away from a place.
    fn around(&self, at: Vec3, far: f32, mut act: impl FnMut(usize, bool, Vec3)) {
        let mut look = |found: &Vec<Member>| {
            for &(index, apart, place) in found {
                if place.distance_squared(at) <= far * far {
                    act(index, apart, place);
                }
            }
        };
        let (low, high) = (Self::square(at - far), Self::square(at + far));
        let across = |low: i32, high: i32| (i64::from(high) - i64::from(low) + 1) as u64;
        let count = across(low.0, high.0).saturating_mul(across(low.1, high.1));
        if count > self.squares.len() as u64 {
            self.squares.values().for_each(look);
            return;
        }
        for x in low.0..=high.0 {
            for z in low.1..=high.1 {
                self.squares.get(&(x, z)).into_iter().for_each(&mut look);
            }
        }
    }
}

/// If one more value doesn't make it too much.
fn has_room(known: &Memories, name: &str, value: &str) -> bool {
    let others = known.iter().filter(|(known, _)| *known != name);
    let letters: usize = others.map(|(name, value)| name.len() + value.len()).sum();
    letters + name.len() + value.len() <= MOST_REMEMBERED
}

/// What the functions here work with.
struct Host {
    limits: StoreLimits,
    memory: Option<Memory>,
    /// Only here during a step. Otherwise the editor has it.
    physics: Option<Physics>,
    document: Document,
    characters: Characters,
    /// What was just put into a hand, until physics knows.
    taken: Vec<usize>,
    /// The objects that were taken out of the game.
    removed: HashSet<usize>,
    /// If those who walked last stood on something then, and who walked in this step.
    on_floor: HashMap<usize, bool>,
    walked: HashSet<usize>,
    /// How fast those fall whose animations move them.
    falls: HashMap<usize, f32>,
    /// What those who collapsed looked like, and where they were as seen from their hips.
    fallen: HashMap<usize, Vec3>,
    /// The bodies of those who died, the oldest first.
    dead: VecDeque<usize>,
    /// Places in the list whose copy is gone, for the next ones. Without that, a game in which
    /// something is shot all the time would get slower and slower.
    free: Vec<usize>,
    /// Those that are free after this step.
    gone: Vec<usize>,
    /// How often each place was used again. It is part of the number that scripts know an object by, so
    /// that they don't take a new one for the one that is gone.
    uses: HashMap<usize, u32>,
    crowd: Crowd,
    /// What `nearby` found, until the script takes it.
    nearby: Vec<u32>,
    /// The scene has to be made again: something else is seen than before.
    changed: bool,
    input: Input,
    /// The script reads how the mouse moves.
    uses_mouse: bool,
    camera: Camera,
    placed_camera: bool,
    /// How fast the mouse and the stick turn the camera. 1 is as the player chose.
    look_speed: f32,
    /// What scripts pressed into soft ground, until the editor takes it.
    marks: Vec<Mark>,
    /// Screens to open or close, by their names.
    screen_orders: Vec<(bool, String)>,
    /// The names of those that are open.
    screens: Vec<String>,
    following: Option<Following>,
    said: Vec<(Level, String)>,
    /// Lines of this step, and those that weren't kept.
    lines: usize,
    unsaid: usize,
    shown: String,
    time: f32,
    seed: u64,
    restarts: bool,
    quits: bool,
    stage: Stage,
    /// What is remembered now. `stage` has what it was when the scene started.
    memories: Memories,
    /// The scene that the game goes on in.
    goes_to: Option<usize>,
    /// That is because of a saved game.
    loads: bool,
    /// The objects from here on, and before the copies, are only there to be copied.
    models: std::ops::Range<usize>,
    /// Where the objects of the scene were at its start.
    placed: Vec<Vec3>,
    /// How often this step wrote a saved game or deleted one.
    writes: usize,
    has_warned: bool,
    /// What was said about animations and sounds, which is only said once.
    complained: HashSet<String>,
    /// What mouths do for the sounds that somebody said, by their ids.
    voices: HashMap<u32, SharedVoice>,
    /// Whose mouth follows a sound, by the number that the script knows that by.
    talking: HashMap<u32, usize>,
    /// What scripts said about sounds, until the editor takes it.
    orders: Vec<SoundOrder>,
    /// The sounds that play, and how many scripts started.
    sounding: HashSet<u32>,
    /// Which sound of the assets each of them is, for those that scripts started.
    played: HashMap<u32, u32>,
    /// Where the music is that plays.
    music: HashMap<u32, (u32, Place)>,
    sounds: u32,
    /// The object whose script runs, for when it goes wrong.
    runs: usize,
}

/// The compiled code of all files.
pub struct Module {
    engine: Engine,
    module: wasmi::Module,
    /// What the compiler made, for a game that is exported.
    pub code: Vec<u8>,
}

type Of<'a> = Caller<'a, Host>;

impl Module {
    pub fn new(code: &[u8]) -> Result<Self, String> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = wasmi::Module::new(&engine, code).map_err(|error| error.to_string())?;
        let code = code.to_vec();
        Ok(Self {
            engine,
            module,
            code,
        })
    }

    fn start(&self, document: Document, camera: Camera) -> Result<Running, String> {
        let limits = StoreLimitsBuilder::new().memory_size(MOST_MEMORY);
        let host = Host {
            limits: limits.trap_on_grow_failure(true).build(),
            memory: None,
            physics: None,
            document,
            characters: Characters::default(),
            taken: Vec::new(),
            removed: HashSet::new(),
            on_floor: HashMap::new(),
            walked: HashSet::new(),
            falls: HashMap::new(),
            fallen: HashMap::new(),
            dead: VecDeque::new(),
            free: Vec::new(),
            gone: Vec::new(),
            uses: HashMap::new(),
            crowd: Crowd::default(),
            nearby: Vec::new(),
            changed: false,
            input: Input::default(),
            uses_mouse: false,
            camera,
            placed_camera: false,
            look_speed: 1.0,
            marks: Vec::new(),
            screen_orders: Vec::new(),
            screens: Vec::new(),
            following: None,
            said: Vec::new(),
            lines: 0,
            unsaid: 0,
            shown: String::new(),
            time: 0.0,
            seed: 0x9E37_79B9_7F4A_7C15,
            restarts: false,
            quits: false,
            stage: Stage::default(),
            memories: Memories::new(),
            goes_to: None,
            loads: false,
            models: 0..0,
            placed: Vec::new(),
            writes: 0,
            has_warned: false,
            complained: HashSet::new(),
            voices: HashMap::new(),
            talking: HashMap::new(),
            orders: Vec::new(),
            sounding: HashSet::new(),
            played: HashMap::new(),
            music: HashMap::new(),
            sounds: 0,
            runs: 0,
        };
        let mut store = Store::new(&self.engine, host);
        store.limiter(|host| &mut host.limits);
        let failed = |error: wasmi::Error| error.to_string();
        store.set_fuel(FUEL_AT_START).map_err(failed)?;
        let linker = linker(&self.engine).map_err(failed)?;
        let instance = linker.instantiate_and_start(&mut store, &self.module);
        let instance = instance.map_err(failed)?;
        store.data_mut().memory = instance.get_memory(&store, "memory");
        let mut running = Running { store, instance };
        running.call::<(), ()>("maximus_begin", ())?;
        Ok(running)
    }

    /// Asks each file for its script.
    pub fn describe(&self, files: usize) -> Result<Vec<Option<Described>>, String> {
        let camera = Camera::new(Vec3::Z, Vec3::ZERO);
        let mut running = self.start(Document::default(), camera)?;
        let files = 0..files as u32;
        let described = files.map(|file| {
            let place = running.call::<u32, u64>("maximus_describe", file)?;
            if place == 0 {
                return Ok(None);
            }
            let (from, length) = ((place >> 32) as usize, place as usize & 0x7FFF_FFFF);
            let memory = running.store.data().memory.ok_or("There is no memory.")?;
            let text = memory.data(&running.store).get(from..from + length);
            let text = text.ok_or("The script can't be read.")?;
            Ok(Some(Described::read(&String::from_utf8_lossy(text))))
        });
        described.collect()
    }
}

/// A module with its memory.
struct Running {
    store: Store<Host>,
    instance: Instance,
}

impl Running {
    fn call<Given, Back>(&mut self, name: &str, given: Given) -> Result<Back, String>
    where
        Given: wasmi::WasmParams,
        Back: wasmi::WasmResults,
    {
        let call: TypedFunc<Given, Back> = (self.instance)
            .get_typed_func(&self.store, name)
            .map_err(|error| error.to_string())?;
        call.call(&mut self.store, given).map_err(|error| {
            let host = self.store.data_mut();
            let whose = host.document.objects.get(host.runs);
            let whose = whose.map_or(String::new(), |object| format!(" of {}", object.name));
            // The script said itself what is wrong before it stopped.
            let said = &mut host.said;
            let own = said.iter().position(|(level, _)| *level == Level::Error);
            match (own, error.as_trap_code()) {
                (Some(own), _) => said.remove(own).1,
                (None, Some(wasmi::TrapCode::OutOfFuel)) => {
                    format!("A script{whose} takes too long, probably in a loop without an end.")
                }
                (None, Some(wasmi::TrapCode::StackOverflow)) => {
                    format!("A script{whose} calls itself without an end.")
                }
                (None, _) => format!("A script{whose} stopped: {error}"),
            }
        })
    }

    /// Writes a text for the next call.
    fn write(&mut self, text: &str) -> Result<(), String> {
        let place = self.call::<u32, u32>("maximus_room", text.len() as u32)?;
        let memory = self.store.data().memory.ok_or("There is no memory.")?;
        let written = memory.write(&mut self.store, place as usize, text.as_bytes());
        written.map_err(|error| error.to_string())
    }
}

/// The scripts of a scene that plays.
pub struct Game {
    running: Running,
    error: Option<String>,
    pub input: Input,
}

impl Game {
    /// Nothing starts yet, so that an error can still be shown before anything is seen. The scene that is
    /// played has more objects than `document`: see `Document::for_game`. Physics needs that one.
    pub fn new(
        document: &Document,
        library: &Library,
        built: &Built,
        camera: Camera,
        stage: Stage,
    ) -> Result<Self, String> {
        let (document, first) = &document.for_game();
        let mut running = built.module.start(document.clone(), camera)?;
        let host = running.store.data_mut();
        host.characters = Characters::new(document, library);
        host.taken = host
            .characters
            .all_held()
            .iter()
            .map(|held| held.0)
            .collect();
        host.models = *first..document.objects.len();
        host.memories = stage.memories.clone();
        // What players can set in screens has a value from the start.
        let screens = host.document.screens.clone();
        for part in screens.iter().flat_map(|screen| screen.all_parts()) {
            if let Some((name, start)) = part.sets()
                && has_room(&host.memories, name, &start)
            {
                let saves = stage.saves.get();
                let kept = saves.values().get(name).filter(|_| part.keeps());
                match kept {
                    Some(kept) => drop(host.memories.insert(name.into(), kept.clone())),
                    None => drop(host.memories.entry(name.into()).or_insert(start)),
                }
            }
        }
        host.stage = stage;
        let placed = document.objects[..*first].iter();
        host.placed = placed.map(|object| object.position).collect();
        for (index, object) in document.objects.iter().enumerate() {
            let host = running.store.data_mut();
            if host.is_gone_for_good(index) {
                host.remove(index);
                continue;
            }
            let own = object.sound.as_ref().filter(|_| !object.hidden);
            if own.is_some_and(|own| own.starts && own.sound.is_some()) {
                let sounding = &mut running.store.data_mut().sounding;
                sounding.insert(OWN + index as u32);
            }
            for given in &object.scripts {
                let place = built.place(given.script);
                let about = place.and_then(|place| built.described[place].as_ref());
                let (Some(place), Some(about)) = (place, about) else {
                    let name = document.script(given.script).map_or("", |file| &file.name);
                    let text = format!(
                        "{} has the file {name}.rs, but there is no script in it.",
                        object.name
                    );
                    running.store.data_mut().said.push((Level::Warning, text));
                    continue;
                };
                if about.is_game {
                    let text = format!(
                        "{} has the rules of the game. They run by themselves, so take them off it.",
                        object.name
                    );
                    running.store.data_mut().said.push((Level::Warning, text));
                    continue;
                }
                let values = about.settings.iter().filter_map(|setting| {
                    let value = given.values.get(&setting.name)?.like(&setting.usual)?;
                    Some(format!("{}\u{2}{}", setting.name, value.write()))
                });
                running.write(&values.collect::<Vec<_>>().join("\u{1}"))?;
                running.call::<(u32, u32), ()>("maximus_add", (index as u32, place as u32))?;
            }
        }
        // After all objects, so that the rules find everything.
        for (place, about) in built.described.iter().enumerate() {
            let runs = document
                .scripts
                .get(place)
                .is_some_and(|script| document.runs_rules(script.id));
            if runs && about.as_ref().is_some_and(|about| about.is_game) {
                running.write("")?;
                running.call::<(u32, u32), ()>("maximus_add", (NOTHING, place as u32))?;
            }
        }
        Ok(Self {
            running,
            error: None,
            input: Input::default(),
        })
    }

    fn host(&self) -> &Host {
        self.running.store.data()
    }

    fn host_mut(&mut self) -> &mut Host {
        self.running.store.data_mut()
    }

    /// The scene as the scripts changed it.
    pub fn document(&self) -> &Document {
        &self.host().document
    }

    /// What the objects with a skeleton play.
    pub fn characters(&self) -> &Characters {
        &self.host().characters
    }

    /// Something went wrong, or a script wants to end, to start again or to go to another scene. Then no more
    /// steps follow.
    pub fn has_ended(&self) -> bool {
        let host = self.host();
        self.error.is_some() || host.restarts || host.quits || host.goes_to.is_some()
    }

    /// The place of the scene that a script wants to go to, and what is remembered there.
    pub fn goes_to(&self) -> Option<(usize, Memories)> {
        Some((self.host().goes_to?, self.host().memories.clone()))
    }

    /// If that is because a script loaded a saved game.
    pub fn loads(&self) -> bool {
        self.host().loads
    }

    /// Which scene it is, with what was remembered when it started.
    pub fn stage(&self) -> &Stage {
        &self.host().stage
    }

    /// A script wants the scene to start again.
    pub fn restarts(&self) -> bool {
        self.host().restarts
    }

    /// A script wants the game to end.
    pub fn quits(&self) -> bool {
        self.host().quits
    }

    /// What went wrong, once.
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take_if(|error| !error.is_empty()).inspect(|_| {
            // It has ended all the same.
            self.error = Some(String::new());
        })
    }

    /// If scripts changed how the scene looks since this was asked last.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.host_mut().changed)
    }

    pub fn take_said(&mut self) -> Vec<(Level, String)> {
        std::mem::take(&mut self.host_mut().said)
    }

    pub fn take_marks(&mut self) -> Vec<Mark> {
        std::mem::take(&mut self.host_mut().marks)
    }

    pub fn take_sound_orders(&mut self) -> Vec<SoundOrder> {
        std::mem::take(&mut self.host_mut().orders)
    }

    /// Tells scripts which sounds started, and which are over.
    /// `music` says where each is.
    pub fn hear(&mut self, news: &[(u32, bool)], music: Vec<(u32, u32, Place)>) {
        let host = self.host_mut();
        host.music.clear();
        for (script, sound, place) in music {
            host.music.entry(script).or_insert((sound, place));
        }
        for &(sound, plays) in news {
            match plays {
                true => host.sounding.insert(sound),
                false => {
                    host.played.remove(&sound);
                    host.change_speech(sound, SaidAloud::Stops(0.0));
                    host.talking.remove(&sound);
                    host.sounding.remove(&sound)
                }
            };
        }
    }

    /// The object that the camera stays with.
    pub fn following(&self) -> Option<usize> {
        self.host().following.map(|following| following.object)
    }

    pub fn time(&self) -> f32 {
        self.host().time
    }

    /// The text over the game.
    pub fn shown(&self) -> &str {
        &self.host().shown
    }

    /// If the mouse belongs to the game: it turns the camera, or a script reads it.
    pub fn wants_mouse(&self) -> bool {
        self.host().following.is_some() || self.host().uses_mouse
    }

    /// If the picture is seen from where a script put the camera, or from behind an object.
    pub fn moves_camera(&self) -> bool {
        self.host().following.is_some() || self.host().placed_camera
    }

    fn with(
        &mut self,
        physics: &mut Option<Physics>,
        act: impl FnOnce(&mut Running) -> Result<(), String>,
    ) {
        // The functions need physics while a script runs, and the editor needs it otherwise.
        self.host_mut().physics = physics.take();
        let result = act(&mut self.running);
        *physics = self.host_mut().physics.take();
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    /// Call before each step of physics.
    pub fn step(&mut self, physics: &mut Option<Physics>) {
        let input = Input {
            held: self.input.held.clone(),
            pressed: std::mem::take(&mut self.input.pressed),
            mouse: std::mem::take(&mut self.input.mouse),
            sticks: self.input.sticks,
            triggers: self.input.triggers,
            look: self.input.look,
            maker: self.input.maker,
            by_controller: self.input.by_controller,
        };
        let host = self.host_mut();
        host.input = input;
        host.crowd.is_fresh = false;
        host.free_places(physics);
        host.lines = 0;
        host.writes = 0;
        let unsaid = std::mem::take(&mut host.unsaid);
        if unsaid > 0 {
            let text = format!("{unsaid} more lines in the same moment");
            host.said.push((Level::Warning, text));
        }
        let fuel = if host.time == 0.0 {
            FUEL_AT_START
        } else {
            FUEL
        };
        self.with(physics, |running| {
            running.store.set_fuel(fuel).map_err(|e| e.to_string())?;
            running.call::<f32, ()>("maximus_step", STEP)?;
            running.store.data_mut().let_walk();
            Ok(())
        });
        self.host_mut().time += STEP;
        self.host_mut().carry(physics);
    }

    /// Lets bodies lie where physics has them, and feet stand where the ground is. Call after each step of
    /// physics.
    pub fn follow(&mut self, physics: &mut Physics) {
        let host = self.host_mut();
        host.lie(physics);
        host.stand(physics);
    }

    /// Call after each step of physics.
    pub fn touch(&mut self, physics: &mut Option<Physics>) {
        let touched = physics.as_ref().map(|physics| physics.touched().to_vec());
        let touched = touched.unwrap_or_default();
        let news = physics.as_mut().map(Physics::take_news).unwrap_or_default();
        if touched.is_empty() && news.is_empty() || self.has_ended() {
            return;
        }
        self.with(physics, |running| {
            running.store.set_fuel(FUEL).map_err(|e| e.to_string())?;
            for (one, other) in touched {
                let host = running.store.data();
                // A sword in a hand touches its owner all the time.
                let owner = |index| host.characters.hold(index).map_or(index, |hold| hold.owner);
                if owner(one) == owner(other) {
                    continue;
                }
                let pair = (host.number(one), host.number(other));
                running.call::<(u32, u32), ()>("maximus_touched", pair)?;
            }
            for one in news {
                let host = running.store.data();
                match one {
                    Breakage::Broke(object) => {
                        let object = host.number(object);
                        running.call::<u32, ()>("maximus_broke", object)?;
                    }
                    Breakage::Blast(by, at, radius, damage) => {
                        let given = (host.number(by), at.x, at.y, at.z, radius, damage);
                        running
                            .call::<(u32, f32, f32, f32, f32, f32), ()>("maximus_blast", given)?;
                    }
                    Breakage::Hit(who, damage, by) => {
                        // What somebody holds doesn't hurt them.
                        let owner = host.characters.hold(by).map(|hold| hold.owner);
                        if owner != Some(who) {
                            let given = (host.number(who), damage, host.number(by));
                            running.call::<(u32, f32, u32), ()>("maximus_hit", given)?;
                        }
                    }
                }
            }
            Ok(())
        });
    }

    /// Tells the scripts where the camera is, which the mouse may have turned. One that a script put
    /// somewhere stays there.
    pub fn see(&mut self, camera: Camera) {
        let host = self.host_mut();
        if !host.placed_camera || host.following.is_some() {
            host.camera = camera;
        }
    }

    /// What the scripts remember now.
    pub fn memories(&self) -> &Memories {
        &self.host().memories
    }

    /// A value that a player set in a screen, maybe for every game. One too many is left out.
    pub fn set_memory(&mut self, name: &str, value: String, keeps: bool) {
        let host = self.host_mut();
        if keeps {
            let mut saves = host.stage.saves.get();
            if has_room(saves.values(), name, &value) {
                saves.keep(name.into(), value.clone());
            }
        }
        if has_room(&host.memories, name, &value) {
            host.memories.insert(name.into(), value);
        }
    }

    /// Where the first object with this name is that can be seen, at a moment.
    pub fn place_of(&self, physics: &Physics, name: &str, time: f32) -> Option<Vec3> {
        let host = self.host();
        let mut objects = host.document.objects.iter().enumerate();
        let (index, _) = objects.find(|(index, object)| {
            object.name == name && !object.hidden && !host.removed.contains(index)
        })?;
        physics.shown_at(index, time)
    }

    pub fn take_screen_orders(&mut self) -> Vec<(bool, String)> {
        std::mem::take(&mut self.host_mut().screen_orders)
    }

    pub fn know_screens(&mut self, names: Vec<String>) {
        self.host_mut().screens = names;
    }

    /// Tells the scripts that a button of a screen was pressed, also while the game waits.
    pub fn press(&mut self, physics: &mut Option<Physics>, screen: &str, button: &str) {
        if self.has_ended() {
            return;
        }
        self.with(physics, |running| {
            running.store.set_fuel(FUEL).map_err(|e| e.to_string())?;
            running.write(&format!("{screen}\u{1}{button}"))?;
            running.call::<(), ()>("maximus_pressed", ())
        });
    }

    pub fn look_speed(&self) -> f32 {
        self.host().look_speed
    }

    /// Where the camera is at a moment, after the steps until then.
    pub fn camera(&self, physics: &Physics, time: f32) -> Camera {
        let host = self.host();
        let mut camera = host.camera;
        let Some(following) = host.following else {
            return camera;
        };
        let Some(middle) = physics.shown_at(following.object, time) else {
            return camera;
        };
        let mut target = middle + Vec3::Y * following.height;
        let back = -camera.forward();
        let far = following.distance.max(0.0);
        let own = Some(following.object);
        // Not into a wall beside the object either.
        let aside = camera.sides()[0] * following.side.signum();
        let most = following.side.abs();
        if most > 0.0 {
            let wall = physics.ray(target, aside, most + WALL, own);
            target += aside * wall.map_or(most, |(.., wall)| (wall - WALL).clamp(0.0, most));
        }
        let wall = physics.ray(target, back, far + WALL, own);
        let far = wall.map_or(far, |(.., wall)| (wall - WALL).clamp(0.0, far));
        camera.position = target + back * far;
        camera
    }
}

impl Host {
    fn crowd(&mut self) -> &Crowd {
        if !self.crowd.is_fresh {
            let mut crowd = std::mem::take(&mut self.crowd);
            crowd.squares.clear();
            crowd
                .members
                .retain(|index, _| !self.removed.contains(index));
            for (&index, &apart) in &crowd.members {
                let object = &self.document.objects[index];
                if object.hidden {
                    continue;
                }
                let (at, _) = self.place(index);
                let square = crowd.squares.entry(Crowd::square(at)).or_default();
                square.push((index, apart, at));
            }
            crowd.is_fresh = true;
            self.crowd = crowd;
        }
        &self.crowd
    }

    /// Away from others that are closer than `room`, and the more the closer they are.
    fn apart(&mut self, object: u32, room: f32) -> Vec3 {
        let Some(own) = self.object(object).filter(|_| room > 0.0) else {
            return Vec3::ZERO;
        };
        let at = self.get(object, 0);
        let mut push = Vec3::ZERO;
        self.crowd().around(at, room, |index, apart, place| {
            if index != own && apart {
                let way = (at - place).with_y(0.0);
                let far = way.length();
                // Two in the same place go in different directions.
                let turn = index as f32 - own as f32;
                let way = match far > 1e-3 {
                    true => way / far,
                    false => vec3(turn.signum() * turn.cos().abs().max(0.1), 0.0, turn.sin()),
                };
                push += way * (1.0 - far / room).max(0.0);
            }
        });
        push.clamp_length_max(1.0)
    }

    fn find_nearby(&mut self, object: u32, far: f32) -> u32 {
        self.nearby.clear();
        if let Some(own) = self.object(object).filter(|_| far >= 0.0) {
            let at = self.get(object, 0);
            let mut found = Vec::new();
            self.crowd().around(at, far, |index, _, place| {
                if index != own {
                    found.push((place.distance_squared(at), index));
                }
            });
            found.retain(|(_, index)| !self.removed.contains(index));
            found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let numbers = found.into_iter().map(|(_, index)| self.number(index));
            self.nearby = numbers.collect();
        }
        self.nearby.len() as u32
    }

    /// What an object is remembered by in a saved game: the scene, its name, and where it was at the start.
    /// Numbers change when something is added to the scene. Nothing for what was made while playing.
    fn lasting_key(&self, index: usize) -> Option<String> {
        // Without the sum, there would be a zero and a minus zero.
        let at = (self.placed.get(index)? * 100.0).round() + 0.0;
        let scene = self.stage.number(self.stage.place);
        let name = &self.document.objects[index].name;
        Some(format!("{scene}/{name} {} {} {}", at.x, at.y, at.z))
    }

    /// `remove_for_good` in script_api.rs was called for it.
    fn is_gone_for_good(&self, index: usize) -> bool {
        // Most games start with nothing remembered, and a scene can have very many objects.
        !self.memories.is_empty()
            && self
                .lasting_key(index)
                .is_some_and(|key| self.memories.contains_key(&format!("{key}/gone")))
    }

    /// What `saved` in script_api.rs asks for. Returns if it worked.
    fn save(&mut self, what: u32, name: &str) -> Result<bool, wasmi::Error> {
        if [0, 2].contains(&what) {
            self.writes += 1;
            if self.writes > MOST_WRITES {
                let text = "Scripts save or delete too many games in one step.";
                self.say(Level::Error, text);
                return Err(wasmi::Error::new(text));
            }
        }
        let saves = self.stage.saves.clone();
        let mut saves = saves.get();
        let done = match what {
            0 => {
                // After `load_scene`, the game goes on there.
                let scene = self.goes_to.unwrap_or(self.stage.place);
                let number = self.stage.number(scene);
                let scene = self.stage.scenes.get(scene);
                let scene = (scene.map_or("", String::as_str), number);
                saves.save(name, scene, &self.memories)
            }
            1 => {
                let Some(game) = saves.game(name) else {
                    return Ok(false);
                };
                let text = format!(
                    "{name} was saved in the scene {}, which is gone.",
                    game.scene
                );
                self.stage.find(game).ok_or(text).map(|place| {
                    self.memories = game.values.clone();
                    (self.goes_to, self.loads) = (Some(place), true);
                })
            }
            2 => saves.delete(name),
            3 => {
                self.memories.remove(name);
                Ok(())
            }
            _ => {
                self.memories.clear();
                self.goes_to = Some(0);
                Ok(())
            }
        };
        let done = done.inspect_err(|error| self.say(Level::Error, error));
        Ok(done.is_ok())
    }

    /// Keeps a value that belongs to no saved game.
    fn keep(&mut self, name: String, value: String) -> Result<(), wasmi::Error> {
        let saves = self.stage.saves.clone();
        let mut saves = saves.get();
        // Before it is kept, or the game could never keep anything again.
        if !has_room(saves.values(), &name, &value) {
            return Err(self.remembers_too_much());
        }
        saves.keep(name, value);
        Ok(())
    }

    /// Goes on in another scene after this step.
    fn go_on(&mut self, name: &str, next: bool) {
        let scenes = &self.stage.scenes;
        let place = match next {
            true => Some((self.stage.place + 1) % scenes.len().max(1)),
            false => scenes.iter().position(|scene| scene == name),
        };
        if place.is_some() {
            self.goes_to = place;
            return;
        }
        let text = format!(
            "There is no scene called {name}. There is: {}.",
            scenes.join(", ")
        );
        self.complain(text);
    }

    fn remember(&mut self, name: String, value: String) -> Result<(), wasmi::Error> {
        if !has_room(&self.memories, &name, &value) {
            return Err(self.remembers_too_much());
        }
        self.memories.insert(name, value);
        Ok(())
    }

    fn remembers_too_much(&mut self) -> wasmi::Error {
        let text = "Scripts remember too much.";
        self.say(Level::Error, text);
        wasmi::Error::new(text)
    }

    /// An object that is still in the game.
    fn object(&self, object: u32) -> Option<usize> {
        let index = (object & PLACE) as usize;
        let is_it = index < self.document.objects.len()
            && !self.removed.contains(&index)
            && self.number(index) == object;
        is_it.then_some(index)
    }

    /// What scripts know an object by.
    fn number(&self, index: usize) -> u32 {
        let uses = self.uses.get(&index).copied().unwrap_or_default();
        index as u32 | uses << PLACE.count_ones()
    }

    /// Copies that were taken out of the game make room for new ones, but not before the step is over.
    /// Until then, they stay among the removed.
    fn free_places(&mut self, physics: &mut Option<Physics>) {
        for index in std::mem::take(&mut self.gone) {
            for (held, hold) in self.characters.all_held() {
                if hold.owner == index {
                    self.drop_from(held, physics);
                }
            }
            self.crowd.members.remove(&index);
            self.characters.remove(index);
            self.on_floor.remove(&index);
            self.falls.remove(&index);
            self.fallen.remove(&index);
            if self.following.is_some_and(|known| known.object == index) {
                self.following = None;
            }
            self.free.push(index);
        }
    }

    /// The scene draws some shapes only as they are in the document.
    fn is_in_scene(shape: Shape) -> bool {
        shape.is_far() || matches!(shape, Shape::Generator | Shape::Volume)
    }

    /// An object that a script can change. What a generator places is made before the game starts.
    fn changeable(&mut self, object: u32) -> Option<usize> {
        let index = self.object(object)?;
        let object = &self.document.objects[index];
        if object.shape != Shape::Generator {
            return Some(index);
        }
        if !self.has_warned {
            self.has_warned = true;
            let name = &object.name;
            let text = format!("Scripts can't change {name}. Turn it into objects first.");
            self.say(Level::Warning, &text);
        }
        None
    }

    fn put(&mut self, index: usize, place: (Vec3, Quat)) {
        if !place.0.is_finite() || !place.1.is_finite() {
            self.say(
                Level::Warning,
                "A script gave an object a place that is no number.",
            );
            return;
        }
        if let Some(physics) = &mut self.physics {
            self.changed |= physics.put(index, place) == Some(true);
        }
        let object = &mut self.document.objects[index];
        if Self::is_in_scene(object.shape) {
            object.position = place.0;
            self.changed = true;
        }
    }

    /// Where an object is now, and how it is turned. Physics knows better than the document.
    fn place(&self, index: usize) -> (Vec3, Quat) {
        let place = (self.physics.as_ref()).and_then(|physics| physics.place_now(index));
        let object = &self.document.objects[index];
        place.unwrap_or_else(|| (object.position, object.turn()))
    }

    fn get(&self, object: u32, what: u32) -> Vec3 {
        let Some(index) = self.object(object) else {
            return Vec3::ZERO;
        };
        let object = &self.document.objects[index];
        let physics = self.physics.as_ref();
        let (position, turn) = self.place(index);
        match what {
            0 => position,
            // As the script said it, because the same turn can be written in many ways.
            1 if object.turn().dot(turn).abs() > 0.99999 => object.rotation,
            1 => {
                let mut turned = Object::new(Shape::Cube);
                turned.set_turn(turn);
                turned.rotation
            }
            2 => physics.map_or(object.scale, |physics| physics.scale(index)),
            3 => physics.map_or(Vec3::ZERO, |physics| physics.velocity(index)),
            4 => Vec3::from_array(object.color),
            5 if object.shape == Shape::Lamp => vec3(object.power, 0.0, 0.0),
            5 => vec3(object.glow, 0.0, 0.0),
            _ => Vec3::ZERO,
        }
    }

    fn set(&mut self, object: u32, what: u32, value: Vec3) {
        let Some(index) = self.changeable(object) else {
            return;
        };
        if !value.is_finite() {
            self.say(
                Level::Warning,
                "A script gave an object something that is no number.",
            );
            return;
        }
        let (position, turn) = self.place(index);
        let object = &mut self.document.objects[index];
        match what {
            0 => self.put(index, (value, turn)),
            1 => {
                object.rotation = value;
                let turn = object.turn();
                self.put(index, (position, turn));
            }
            2 => {
                object.scale = value;
                // What is in a hand is drawn with the size that it had when the scene was made.
                self.changed |= object.is_rectangular_lamp()
                    || Self::is_in_scene(object.shape)
                    || self.characters.hold(index).is_some();
                if let Some(physics) = &mut self.physics {
                    self.changed |= physics.set_scale(index, value) == Some(true);
                }
            }
            4 => {
                let color = value.clamp(Vec3::ZERO, Vec3::ONE).to_array();
                self.changed |= object.color != color;
                object.color = color;
            }
            5 => {
                let glow = value.x.clamp(0.0, 1e6);
                let own = match object.shape {
                    Shape::Lamp => &mut object.power,
                    _ => &mut object.glow,
                };
                self.changed |= *own != glow;
                *own = glow;
            }
            7 => {
                let reach = value.x.clamp(0.01, 1e4);
                self.changed |= object.reach != reach;
                object.reach = reach;
            }
            8 => {
                let angle = value.x.clamp(*CONE_ANGLES.start(), *CONE_ANGLES.end());
                let cone = (angle, value.y.clamp(0.0, 1.0));
                self.changed |= (object.cone_angle, object.cone_softness) != cone;
                (object.cone_angle, object.cone_softness) = cone;
            }
            3 | 6 => {
                if let Some(physics) = &mut self.physics {
                    match what {
                        3 => physics.set_velocity(index, value),
                        _ => physics.push(index, value),
                    }
                }
            }
            _ => {}
        }
    }

    /// Lets an object play something else. `text` has names, and numbers that belong to them.
    fn animate(&mut self, object: u32, what: u32, text: &str, fade: f32, value: f32) -> bool {
        let Some(index) = self.changeable(object) else {
            return false;
        };
        let mut parts = text.split('\u{1}').map(str::to_owned);
        let clip = parts.next().unwrap_or_default();
        let order = match what {
            0 | 1 => Order::Play {
                clip,
                repeats: what == 0,
            },
            2 => Order::Once {
                clip,
                from: parts.next(),
            },
            3 => {
                let numbers: Vec<_> = text.split('\u{1}').collect();
                let pairs = numbers.as_chunks::<2>().0.iter();
                let pairs =
                    pairs.filter_map(|[name, at]| Some((name.to_string(), at.parse().ok()?)));
                Order::Mix {
                    clips: pairs.collect(),
                    value,
                }
            }
            4 => Order::Speed(value),
            5 => Order::Face {
                shape: clip,
                strength: value,
            },
            _ => {
                let sound = parts.next().and_then(|sound| sound.parse().ok());
                let (Some(order), Some(sound)) = (self.voice(&clip), sound) else {
                    return false;
                };
                self.talking.retain(|_, other| *other != index);
                self.talking.insert(sound, index);
                order
            }
        };
        let done = self.characters.order(index, self.time, fade, &order);
        self.changed |= done == Ok(true);
        if let Err(error) = &done {
            let text = format!("{}: {error}.", self.document.objects[index].name);
            self.complain(text);
        }
        done.is_ok()
    }

    /// Lets a mouth follow a sound of the assets. Nothing if that has no file of its own.
    fn voice(&mut self, name: &str) -> Option<Order> {
        // If it is missing, playing it says so.
        let sound = self
            .document
            .sounds
            .iter()
            .find(|sound| sound.name == name)?;
        if sound.file.as_os_str().is_empty() {
            self.complain(format!(
                "{name} has no file of its own, so nobody moves their mouth to it. Only sounds from files do that."
            ));
            return None;
        }
        let new = || Voice::start(sound.file.clone());
        let voice = self.voices.entry(sound.id).or_insert_with(new).clone();
        Some(Order::Speak {
            voice,
            speed: sound.pitch,
            repeats: sound.repeats,
        })
    }

    /// The mouth that follows a sound does what that does.
    fn change_speech(&mut self, sound: u32, said: SaidAloud) {
        if let Some(&object) = self.talking.get(&sound) {
            // Who is gone says nothing any more.
            let _ = (self.characters).order(object, self.time, 0.0, &Order::Speech(said));
        }
    }

    /// Warns about something that a script can ask for in every step.
    fn complain(&mut self, text: String) {
        if self.complained.insert(text.clone()) {
            self.say(Level::Warning, &text);
        }
    }

    /// Plays a sound of the assets. Returns the number that the script knows it by.
    fn play_sound(&mut self, name: &str, at: At) -> u32 {
        let known = self.document.sounds.iter().find(|sound| sound.name == name);
        let Some(id) = known.map(|sound| sound.id) else {
            self.complain(format!("There is no sound called {name} in the assets."));
            return NOTHING;
        };
        self.sounds += 1;
        // The others belong to objects and moments.
        let number = self.sounds % MOMENTS;
        if self.order(SoundOrder::Play(number, id, at)) {
            self.sounding.insert(number);
            self.played.insert(number, id);
        }
        number
    }

    fn order(&mut self, order: SoundOrder) -> bool {
        let fits = self.orders.len() < MOST_ORDERS;
        if fits {
            self.orders.push(order);
        } else {
            self.complain("Scripts play too many sounds at once, so some are left out.".into());
        }
        fits
    }

    /// Changes a sound that plays, or the one that an object has.
    fn change_sound(&mut self, sound: u32, what: u32, value: f32, seconds: f32) {
        if sound == NOTHING || !value.is_finite() || !seconds.is_finite() {
            return;
        }
        let order = match what {
            0 => SoundOrder::Start(sound),
            1 => SoundOrder::Fade(sound, value.clamp(0.0, 4.0), seconds.max(0.0)),
            2 => SoundOrder::Pitch(sound, value.clamp(0.01, 16.0)),
            3 => SoundOrder::Repeat(sound, value != 0.0),
            _ => SoundOrder::Stop(sound, seconds.max(0.0)),
        };
        let object = self.object(sound.wrapping_sub(OWN));
        let object = object.map(|index| &self.document.objects[index]);
        let can_start = object.is_some_and(|object| {
            let own = object.sound.as_ref();
            !object.hidden && own.is_some_and(|own| own.sound.is_some())
        });
        if what == 0 && can_start {
            self.sounding.insert(sound);
        }
        // The speed of the script comes on top of that of the asset.
        let usual = (self.asset_of(sound)).and_then(|id| self.document.sound(id));
        let usual = usual.map_or(1.0, |asset| asset.pitch);
        match what {
            2 => self.change_speech(sound, SaidAloud::Faster(usual * value.clamp(0.01, 16.0))),
            3 => self.change_speech(sound, SaidAloud::Repeats(value != 0.0)),
            4.. => self.change_speech(sound, SaidAloud::Stops(seconds.max(0.0))),
            _ => {}
        }
        self.order(order);
    }

    /// The sound of the assets that one is which a script knows.
    fn asset_of(&self, sound: u32) -> Option<u32> {
        let object = self.object(sound.wrapping_sub(OWN));
        let own = object.and_then(|index| self.document.objects[index].sound.as_ref());
        let played = self.played.get(&sound).copied();
        own.and_then(|own| own.sound).or(played)
    }

    /// Starts a trigger of a synth, or a short hit of music.
    fn hit_sound(&mut self, sound: u32, name: &str) {
        let Some(id) = self.asset_of(sound).filter(|_| sound != NOTHING) else {
            return;
        };
        let known = self.document.hits_of(id);
        if known.iter().any(|known| word(known) == word(name)) {
            self.order(SoundOrder::Hit(sound, hit_word(name)));
        } else {
            let called = self.document.sound(id).map_or("", |known| &known.name);
            self.complain(format!(
                "The sound {called} has no Trigger and no short hit called {name}."
            ));
        }
    }

    /// If music is in the section with this name.
    fn is_in_section(&self, sound: u32, name: &str) -> bool {
        let Some((id, place)) = self.music.get(&sound) else {
            return false;
        };
        let music = self.document.sound(*id);
        let music = music.and_then(|sound| sound.music.as_ref());
        music.is_some_and(|music| is_in(music, place, word(name)))
    }

    /// Changes a parameter of a Sound Cue, a synth or music.
    fn set_sound(&mut self, sound: u32, name: &str, value: CueValue, said: &str) {
        if sound == NOTHING || matches!(value, CueValue::Number(number) if !number.is_finite()) {
            return;
        }
        let Some(id) = self.asset_of(sound) else {
            return;
        };
        let called = self.document.sound(id).map_or("", |known| &known.name);
        let sections = self.document.sections_of(id);
        if word(name) == word(SECTION) && !sections.is_empty() {
            let CueValue::Word(wanted) = value else {
                return;
            };
            if sections.iter().any(|known| word(known) == wanted) {
                self.order(SoundOrder::Set(sound, word(SECTION), value));
            } else {
                self.complain(format!("The music {called} has no section called {said}."));
            }
            return;
        }
        let known = self.document.cue_parameters(id);
        let known = known.iter().find_map(|kind| match kind {
            CueKind::Parameter {
                name: own, choices, ..
            } if word(own) == word(name) => Some(choices),
            _ => None,
        });
        let wrong = match (known, value) {
            (None, _) => Some(format!(
                "The sound {called} has no parameter called {name}."
            )),
            (Some(choices), CueValue::Word(wanted)) => {
                let fits = choices.iter().any(|choice| word(choice) == wanted);
                (!fits).then(|| format!("{name} of the sound {called} can't be {said}."))
            }
            _ => None,
        };
        match wrong {
            Some(wrong) => self.complain(wrong),
            None => drop(self.order(SoundOrder::Set(sound, word(name), value))),
        }
    }

    /// Changes how loud a group of the Mixer is.
    fn change_group(&mut self, name: &str, volume: f32, seconds: f32) {
        if !volume.is_finite() || !seconds.is_finite() {
            return;
        }
        let Some(id) = self.document.mixer.called(name).map(|group| group.id) else {
            self.complain(format!("There is no group called {name} in the Mixer."));
            return;
        };
        self.order(SoundOrder::Group(
            id,
            volume.clamp(0.0, 4.0),
            seconds.max(0.0),
        ));
    }

    /// Lets an object walk for one step, and returns if it stands on something then. If its animation goes
    /// somewhere, that counts, and not where the script wants to go.
    fn walk(&mut self, index: usize, velocity: Vec3) -> bool {
        let Some(physics) = &mut self.physics else {
            return false;
        };
        if physics.is_lying(index) {
            return true;
        }
        let object = &self.document.objects[index];
        let carries = (object.animator.as_ref()).is_some_and(|animator| animator.carries);
        let way = self.characters.moved(index).filter(|_| carries);
        let way = way.and_then(|actor| actor.read(|playing| playing.travel(self.time)));
        let velocity = match way {
            Some(way) => {
                let turn = physics
                    .place_now(index)
                    .map_or(object.turn(), |(_, turn)| turn);
                let way = turn * (way * physics.scale(index));
                way.with_y(velocity.y)
            }
            None => velocity,
        };
        let (on_floor, is_new) = physics.walk(index, velocity).unwrap_or_default();
        self.changed |= is_new;
        self.on_floor.insert(index, on_floor);
        self.walked.insert(index);
        on_floor
    }

    /// Moves those whose animations carry them and that no script lets walk.
    fn let_walk(&mut self) {
        let walked = std::mem::take(&mut self.walked);
        for index in self.characters.all_moved() {
            let object = &self.document.objects[index];
            let carries = (object.animator.as_ref()).is_some_and(|animator| animator.carries);
            let is_free = object.body != Body::None && self.characters.hold(index).is_none();
            let is_there = !object.hidden && !self.removed.contains(&index);
            if !carries || !is_free || !is_there || walked.contains(&index) {
                continue;
            }
            let on_floor = self.on_floor.get(&index).copied().unwrap_or(false);
            let fall = self.falls.get(&index).copied().unwrap_or(0.0);
            // Enough to stay on stairs and slopes on the way down.
            let fall = if on_floor { -2.0 } else { fall - 20.0 * STEP };
            self.falls.insert(index, fall);
            self.walk(index, Vec3::Y * fall);
        }
        self.walked.clear();
    }

    /// Lets an object fall as if nothing held it up. Returns false if it has no body for that.
    fn collapse(&mut self, index: usize) -> bool {
        let Some(mut physics) = self.physics.take() else {
            return false;
        };
        let done = self.fall(index, &mut physics);
        self.physics = Some(physics);
        done
    }

    fn fall(&mut self, index: usize, physics: &mut Physics) -> bool {
        if physics.is_lying(index) {
            return true;
        }
        let animator = self.document.objects[index].animator.as_ref();
        if animator.is_some_and(|animator| !animator.collapses) {
            return false;
        }
        let object = self.transform_of(index, Some(physics));
        let Some(actor) = self.characters.get(index) else {
            return false;
        };
        let cast = actor.cast.clone();
        if cast.limbs.is_empty() || self.characters.hold(index).is_some() {
            return false;
        }
        let way = physics.velocity(index) * STEP;
        let limbs_at = |object: Mat4, time: f32| -> Vec<_> {
            let places = actor.places(time);
            let limbs = cast.limbs.0.iter();
            limbs
                .map(|limb| bone_in_scene(object, places[limb.bone]))
                .collect()
        };
        let places = limbs_at(object, self.time);
        let before = limbs_at(Mat4::from_translation(-way) * object, self.time - STEP);
        let is_sound = |(at, turn): &(Vec3, Quat)| at.is_finite() && turn.is_finite();
        if !places.iter().chain(&before).all(is_sound) {
            return false;
        }
        let scale = physics.scale(index).abs();
        let size = (scale.x * scale.y * scale.z).cbrt();
        let pose = actor.read(|playing| playing.pose(self.time, &cast.rig));
        let Some(is_new) = physics.collapse(index, &cast.limbs, [&places, &before], size) else {
            return false;
        };
        actor.change(|playing| playing.lie(self.time, pose));
        let lowest = (physics.all_lying().iter())
            .find(|body| body.object == index)
            .map_or(places[0].0.y, |body| body.lowest);
        let position = object.w_axis.truncate();
        self.fallen
            .insert(index, position - places[0].0.with_y(lowest));
        self.changed |= is_new | self.characters.wake(index);
        true
    }

    fn get_up(&mut self, index: usize) -> bool {
        let Some(physics) = &mut self.physics else {
            return false;
        };
        self.fallen.remove(&index);
        let did = physics.get_up(index);
        if did && let Some(actor) = self.characters.get(index) {
            actor.change(|playing| playing.get_up(self.time));
        }
        did
    }

    /// Something that dies leaves its body behind: an object that looks the same, has no script and keeps
    /// what it holds.
    fn leave_body(&mut self, index: usize) -> bool {
        let object = &self.document.objects[index];
        let made = self.document.objects.len().saturating_sub(self.models.end);
        let is_full = self.free.is_empty() && made >= MOST_OBJECTS;
        if object.hidden || is_full || !self.collapse(index) {
            return false;
        }
        let Ok(body) = self.copy(index) else {
            return false;
        };
        let body = (body & PLACE) as usize;
        let object = &mut self.document.objects[body];
        // Nobody should find it in place of someone who lives.
        object.name = format!("{} (Body)", object.name);
        object.scripts.clear();
        object.sound = None;
        self.characters.take_body(index, body);
        if let Some(physics) = &mut self.physics {
            physics.give_body(index, body);
        }
        if let Some(from) = self.fallen.remove(&index) {
            self.fallen.insert(body, from);
        }
        if let Some(following) = &mut self.following
            && following.object == index
        {
            following.object = body;
        }
        self.dead.push_back(body);
        if self.dead.len() > MOST_DEAD
            && let Some(oldest) = self.dead.pop_front()
        {
            self.remove(oldest);
        }
        true
    }

    /// Takes an object out of the game.
    fn remove(&mut self, index: usize) {
        if self.removed.contains(&index) {
            return;
        }
        self.hide(index, true);
        self.removed.insert(index);
        self.dead.retain(|&body| body != index);
        // The objects of the scene keep their places.
        if index >= self.models.end {
            self.gone.push(index);
        }
        if let Some(physics) = &mut self.physics {
            physics.remove(index);
        }
    }

    /// Takes over where the limbs of those are that lie.
    fn lie(&mut self, physics: &mut Physics) {
        for body in physics.all_lying() {
            let (index, places) = (body.object, body.places);
            let (Some(actor), Some(from)) = (self.characters.get(index), self.fallen.get(&index))
            else {
                continue;
            };
            let time = self.time;
            let last = actor.read(|playing| playing.last_lying().cloned());
            let Some(last) = last else { continue };
            // At rest that gives the same again, and scripts that turn or move the object don't move what lies.
            physics.lay(index, places[0].0.with_y(body.lowest) + *from);
            let object = self.transform_of(index, Some(physics));
            let cast = &actor.cast;
            let pose = cast.limbs.pose(&cast.rig, object, &places, &last);
            actor.change(|playing| playing.lie(time, pose));
        }
    }

    /// Lets the feet of those close to the camera stand on what is under them.
    fn stand(&mut self, physics: &Physics) {
        let eye = self.camera.position;
        let mut near = Vec::new();
        for index in self.characters.all_moved() {
            let object = &self.document.objects[index];
            let stands = (object.animator.as_ref()).is_none_or(|animator| animator.stands);
            let Some(actor) = self.characters.get(index).filter(|_| stands) else {
                continue;
            };
            let Some(legs) = &actor.cast.legs else {
                continue;
            };
            let is_there = !object.hidden && !self.removed.contains(&index);
            let far = self.place_in(physics, index).0.distance(eye);
            if is_there && !physics.is_lying(index) && far < STANDS_FROM {
                near.push((far, index));
            } else if actor.read(|playing| playing.footing().is_some()) {
                actor.change(|playing| playing.stand(self.time, legs, None));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (place, (_, index)) in near.into_iter().enumerate() {
            let Some(actor) = self.characters.get(index) else {
                continue;
            };
            let walks = self.on_floor.contains_key(&index);
            let (Some(legs), Some(floor)) = (&actor.cast.legs, physics.floor_of(index, walks))
            else {
                continue;
            };
            if place >= MOST_STANDING {
                if actor.read(|playing| playing.footing().is_some()) {
                    actor.change(|playing| playing.stand(self.time, legs, None));
                }
                continue;
            }
            let rig = &actor.cast.rig;
            let (pose, before) = actor.read(|playing| {
                let pose = playing.animated(self.time, rig);
                (pose, playing.footing().cloned())
            });
            let footing = legs.stand(
                rig,
                &pose,
                before.as_ref(),
                self.transform_of(index, Some(physics)),
                floor,
                self.on_floor.get(&index).copied().unwrap_or(true),
                STEP,
                |from, far| physics.ground(from, far, index),
            );
            actor.change(|playing| playing.stand(self.time, legs, Some(footing)));
        }
    }

    fn place_in(&self, physics: &Physics, index: usize) -> (Vec3, Quat) {
        let object = &self.document.objects[index];
        let place = physics.place_now(index);
        place.unwrap_or_else(|| (object.position, object.turn()))
    }

    /// What held something is gone. Then that isn't seen either.
    fn drop_from(&mut self, index: usize, physics: &mut Option<Physics>) {
        self.characters.detach(index);
        self.document.objects[index].hidden = true;
        if let Some(physics) = physics {
            physics.set_hidden(index, true);
        }
        self.changed = true;
    }

    /// Moves what characters hold to where their hands are after a step.
    fn carry(&mut self, physics: &mut Option<Physics>) {
        if physics.is_none() {
            return;
        }
        for index in std::mem::take(&mut self.taken) {
            if let Some(physics) = physics
                && self.characters.hold(index).is_some()
            {
                physics.hold(index, true, self.document.objects[index].body);
            }
        }
        for (index, hold) in self.characters.all_held() {
            if self.removed.contains(&hold.owner) {
                self.drop_from(index, physics);
                continue;
            }
            let Some(physics) = physics else {
                return;
            };
            // Nobody touches what is in a hand that isn't seen.
            let objects = &self.document.objects;
            let is_hidden = objects[index].hidden || objects[hold.owner].hidden;
            if physics.is_hidden(index) != is_hidden {
                physics.set_hidden(index, is_hidden);
            }
            let Some(actor) = self.characters.get(hold.owner) else {
                continue;
            };
            let bone = actor.places(self.time)[hold.bone];
            let from = bone_in_scene(self.transform_of(hold.owner, Some(physics)), bone);
            physics.put(index, outward(from, hold.place));
        }
    }

    /// Where an object is after the last step, with its size.
    fn transform_of(&self, index: usize, physics: Option<&Physics>) -> Mat4 {
        let object = &self.document.objects[index];
        let place = physics.and_then(|physics| physics.place_now(index));
        let (position, turn) = place.unwrap_or((object.position, object.turn()));
        let scale = physics.map_or(object.scale, |physics| physics.scale(index));
        Mat4::from_scale_rotation_translation(scale, turn, position)
    }

    /// Lets a character hold an object, where it is or at a place as seen from the bone.
    fn attach(&mut self, object: u32, to: u32, bone: &str, at: Option<BonePlace>) -> bool {
        let (Some(index), Some(owner)) = (self.changeable(object), self.object(to)) else {
            return false;
        };
        let name = self.document.objects[index].name.clone();
        if !self.document.objects[index].can_be_attached() {
            self.complain(format!("{name} can't be attached to anything."));
            return false;
        }
        let own = self.transform_of(index, self.physics.as_ref());
        let (_, turn, position) = own.to_scale_rotation_translation();
        let owners = self.transform_of(owner, self.physics.as_ref());
        // What holds it now lets go of it first.
        let before = self.characters.hold(index);
        self.characters.detach(index);
        let time = self.time;
        let done = self.characters.attach(index, owner, bone, |actor, bone| {
            let from = bone_in_scene(owners, actor.places(time)[bone]);
            at.unwrap_or_else(|| inward(from, (position, turn)))
        });
        match done {
            Ok(()) => {
                self.taken.push(index);
                self.changed = true;
                true
            }
            Err(error) => {
                if let Some(hold) = before {
                    self.characters.put_back(index, hold);
                }
                let holder = &self.document.objects[owner].name;
                self.complain(format!("{name} can't be attached to {holder}: {error}."));
                false
            }
        }
    }

    fn detach(&mut self, index: usize) {
        if !self.characters.detach(index) {
            return;
        }
        let body = self.document.objects[index].body;
        if let Some(physics) = &mut self.physics {
            physics.hold(index, false, body);
            physics.set_hidden(index, self.document.objects[index].hidden);
        }
        self.changed = true;
    }

    /// Where a bone of an object is in the scene, and how it is turned.
    fn bone(&self, object: u32, name: &str) -> Option<BonePlace> {
        let index = self.object(object)?;
        let bone = self.characters.bone(index, name, self.time)?;
        Some(bone_in_scene(
            self.transform_of(index, self.physics.as_ref()),
            bone,
        ))
    }

    fn hide(&mut self, index: usize, hidden: bool) {
        let object = &mut self.document.objects[index];
        if std::mem::replace(&mut object.hidden, hidden) != hidden {
            self.changed = true;
            if let Some(physics) = &mut self.physics {
                physics.set_hidden(index, hidden);
            }
            if !hidden {
                // What is shown again starts again.
                let began = self.time.into();
                (self.characters).say_of_particles(index, |said| {
                    *said = Said {
                        began,
                        ..Default::default()
                    }
                });
            }
        }
    }

    fn copy(&mut self, index: usize) -> Result<u32, wasmi::Error> {
        let count = self.document.objects.len();
        let new = self.free.pop().unwrap_or(count);
        let made = new.saturating_sub(self.models.end);
        if made >= MOST_OBJECTS {
            let text = format!("Scripts made too many objects: there are {made} now.");
            self.say(Level::Error, &text);
            return Err(wasmi::Error::new(text));
        }
        if let Some(physics) = &mut self.physics {
            physics.copy(index, new);
        }
        let mut object = self.document.objects[index].clone();
        object.hidden = false;
        let animator = object.animator.clone().unwrap_or_default();
        self.characters.copy(index, new, &animator, self.time);
        let began = object.shape.is_particles().then(|| self.time.into());
        self.characters.begin_particles(new, began);
        // A copy of an arrow in a hand is free.
        object.attached = None;
        if self.characters.hold(index).is_some()
            && let Some(physics) = &mut self.physics
        {
            physics.hold(new, false, object.body);
        }
        if new == count {
            self.document.objects.push(object);
        } else {
            self.document.objects[new] = object;
            self.removed.remove(&new);
            let uses = self.uses.entry(new).or_default();
            // It starts again long after everybody forgot the first one.
            *uses = (*uses + 1) % (u32::MAX >> PLACE.count_ones());
        }
        self.changed = true;
        Ok(self.number(new))
    }

    fn say(&mut self, level: Level, text: &str) {
        if self.lines >= MOST_LINES && level != Level::Error {
            self.unsaid += 1;
            return;
        }
        let text: String = text.chars().take(MOST_LETTERS).collect();
        self.lines += 1;
        self.said.push((level, text));
    }

    fn is_down(&self, key: u32, pressed: bool) -> bool {
        let Some((_, buttons)) = KEYS.get(key as usize) else {
            return false;
        };
        let known = if pressed {
            &self.input.pressed
        } else {
            &self.input.held
        };
        buttons.iter().any(|button| known.contains(button))
    }

    /// The same numbers in each game, so that a mistake can be seen again.
    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1 << 24) as f32
    }
}

fn bad_place() -> wasmi::Error {
    wasmi::Error::new("a place in memory that does not exist")
}

fn memory<'a>(caller: &'a mut Of) -> Result<(&'a mut [u8], &'a mut Host), wasmi::Error> {
    let memory = match caller.data().memory {
        Some(memory) => memory,
        None => caller
            .get_export("memory")
            .and_then(Extern::into_memory)
            .ok_or_else(bad_place)?,
    };
    Ok(memory.data_and_store_mut(caller))
}

fn write(caller: &mut Of, place: u32, numbers: &[f32]) -> Result<(), wasmi::Error> {
    let (memory, _) = memory(caller)?;
    let place = place as usize;
    let room = memory.get_mut(place..place + 4 * numbers.len());
    let room = room.ok_or_else(bad_place)?;
    for (room, number) in room.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
        room.copy_from_slice(&number.to_le_bytes());
    }
    Ok(())
}

fn put(memory: &mut [u8], place: u32, bytes: &[u8]) -> Result<(), wasmi::Error> {
    let place = place as usize;
    let room = memory.get_mut(place..place + bytes.len());
    room.ok_or_else(bad_place)?.copy_from_slice(bytes);
    Ok(())
}

fn read_text(caller: &mut Of, place: u32, length: u32) -> Result<String, wasmi::Error> {
    let (memory, _) = memory(caller)?;
    let place = place as usize;
    let text = memory.get(place..place + length as usize);
    Ok(String::from_utf8_lossy(text.ok_or_else(bad_place)?).into_owned())
}

/// Everything that a script can call, as in `mod host` in script_api.rs.
fn linker(engine: &Engine) -> Result<Linker<Host>, wasmi::Error> {
    let mut linker = Linker::<Host>::new(engine);
    const M: &str = "maximus";
    linker.func_wrap(M, "is", |caller: Of, object: u32, what: u32| {
        let host = caller.data();
        let found = host.object(object);
        u32::from(found.is_some_and(|index| match what {
            0 => true,
            1 => host.document.objects[index].hidden,
            3 => host.models.contains(&index),
            _ => host.characters.has_ended(index, host.time),
        }))
    })?;
    linker.func_wrap(
        M,
        "get",
        |mut caller: Of, object: u32, what: u32, out: u32| {
            let value = caller.data().get(object, what);
            write(&mut caller, out, &value.to_array())
        },
    )?;
    linker.func_wrap(
        M,
        "set",
        |mut caller: Of, object: u32, what: u32, x: f32, y: f32, z: f32| {
            caller.data_mut().set(object, what, vec3(x, y, z));
        },
    )?;
    linker.func_wrap(
        M,
        "walk",
        |mut caller: Of, object: u32, x: f32, y: f32, z: f32| {
            let host = caller.data_mut();
            let velocity = vec3(x, y, z);
            let index = host.changeable(object).filter(|_| velocity.is_finite());
            u32::from(index.is_some_and(|index| host.walk(index, velocity)))
        },
    )?;
    linker.func_wrap(
        M,
        "animate",
        |mut caller: Of, object: u32, what: u32, text: u32, length: u32, fade: f32, value: f32| {
            let text = read_text(&mut caller, text, length)?;
            let host = caller.data_mut();
            Ok(u32::from(host.animate(object, what, &text, fade, value)))
        },
    )?;
    // The names of all animations, of the one that plays, or of the shapes of its face. Returns how long that is, even if there
    // is no room for it.
    linker.func_wrap(
        M,
        "animations",
        |mut caller: Of, object: u32, what: u32, out: u32, most: u32| {
            let (memory, host) = memory(&mut caller)?;
            let index = host.object(object);
            let text = match (index, what) {
                (Some(index), 0) => {
                    let actor = host.characters.get(index);
                    actor.map(|actor| actor.cast.names().join("\u{1}"))
                }
                (Some(index), 2) => {
                    let actor = host.characters.get(index);
                    actor.map(|actor| actor.cast.rig.face.shapes.join("\u{1}"))
                }
                (Some(index), _) => host.characters.current(index, host.time),
                (None, _) => None,
            };
            let text = text.unwrap_or_default();
            if text.len() <= most as usize {
                put(memory, out, text.as_bytes())?;
            }
            Ok(text.len() as u32)
        },
    )?;
    linker.func_wrap(
        M,
        "bone",
        |mut caller: Of, object: u32, name: u32, length: u32, out: u32| {
            let name = read_text(&mut caller, name, length)?;
            let Some((place, turn)) = caller.data().bone(object, &name) else {
                return Ok(0);
            };
            let turn = angles_of(turn);
            write(
                &mut caller,
                out,
                &[place.x, place.y, place.z, turn.x, turn.y, turn.z],
            )?;
            Ok(1)
        },
    )?;
    linker.func_wrap(
        M,
        "attach",
        |mut caller: Of, object: u32, to: u32, name: u32, length: u32, given: u32| {
            let name = read_text(&mut caller, name, length)?;
            let (memory, host) = memory(&mut caller)?;
            let mut at = None;
            if given != 0 {
                let given = memory.get(given as usize..given as usize + 24);
                let numbers = given.ok_or_else(bad_place)?.as_chunks::<4>().0.iter();
                let mut numbers = numbers.map(|part| f32::from_le_bytes(*part));
                let mut next = || numbers.next().unwrap_or_default();
                let place = vec3(next(), next(), next());
                let rotation = vec3(next(), next(), next());
                if !place.is_finite() || !rotation.is_finite() {
                    return Ok(0);
                }
                at = Some((place, turn_of(rotation)));
            }
            Ok(u32::from(host.attach(object, to, &name, at)))
        },
    )?;
    linker.func_wrap(M, "detach", |mut caller: Of, object: u32| {
        let host = caller.data_mut();
        if let Some(index) = host.changeable(object) {
            host.detach(index);
        }
    })?;
    linker.func_wrap(M, "hide", |mut caller: Of, object: u32, hidden: u32| {
        let host = caller.data_mut();
        if let Some(index) = host.changeable(object) {
            host.hide(index, hidden != 0);
        }
    })?;
    // Without an object, something explodes at a place. Otherwise the object does.
    linker.func_wrap(
        M,
        "explode",
        |mut caller: Of, object: u32, x: f32, y: f32, z: f32, radius: f32| {
            let host = caller.data_mut();
            let (at, index) = (vec3(x, y, z), host.changeable(object));
            let Some(physics) = &mut host.physics else {
                return 0;
            };
            if object != NOTHING {
                return u32::from(index.is_some_and(|index| physics.set_off(index)));
            }
            // The scene has no flash and no dust yet.
            let is_first = physics.breaking().is_none();
            physics.explode(at, radius);
            host.changed |= is_first;
            1
        },
    )?;
    linker.func_wrap(M, "standing", |caller: Of, object: u32| {
        let host = caller.data();
        let physics = host.physics.as_ref().zip(host.object(object));
        physics.map_or(0.0, |(physics, index)| physics.standing(index))
    })?;
    linker.func_wrap(M, "is_broken", |caller: Of, object: u32| {
        let host = caller.data();
        let physics = host.physics.as_ref().zip(host.object(object));
        u32::from(physics.is_some_and(|(physics, index)| physics.is_broken(index)))
    })?;
    linker.func_wrap(
        M,
        "particles",
        |mut caller: Of, object: u32, what: u32, amount: f32| {
            let host = caller.data_mut();
            let Some(index) = host.changeable(object) else {
                return 0;
            };
            let now = f64::from(host.time);
            let place = host.transform_of(index, host.physics.as_ref());
            let usual = host.document.objects[index].power;
            // What fills its box has no bursts.
            let kind = host.document.objects[index].shape.particles();
            if what == 0 && kind.is_some_and(Kind::fills) {
                return 0;
            }
            u32::from(host.characters.say_of_particles(index, |said| match what {
                0 => said.burst(now, place),
                1 => said.stop(now, usual),
                2 => said.start(now, usual),
                _ if amount.is_finite() => said.set_amount(now, amount.clamp(0.0, 1000.0), usual),
                _ => {}
            }))
        },
    )?;
    linker.func_wrap(
        M,
        "burst_at",
        |mut caller: Of, object: u32, x: f32, y: f32, z: f32, to_x: f32, to_y: f32, to_z: f32| {
            let host = caller.data_mut();
            let (position, way) = (vec3(x, y, z), vec3(to_x, to_y, to_z));
            let Some(index) = host.changeable(object) else {
                return 0;
            };
            let kind = host.document.objects[index].shape.particles();
            if !position.is_finite() || !way.is_finite() || kind.is_some_and(Kind::fills) {
                return 0;
            }
            let now = f64::from(host.time);
            let own = host.transform_of(index, host.physics.as_ref());
            let (scale, turn, _) = own.to_scale_rotation_translation();
            let turn = way
                .try_normalize()
                .map_or(turn, |way| Quat::from_rotation_arc(Vec3::Y, way));
            let place = Mat4::from_scale_rotation_translation(scale, turn, position);
            u32::from((host.characters).say_of_particles(index, |said| said.burst(now, place)))
        },
    )?;
    linker.func_wrap(
        M,
        "press",
        |mut caller: Of,
         x: f32,
         y: f32,
         z: f32,
         to_x: f32,
         to_y: f32,
         to_z: f32,
         width: f32,
         depth: f32| {
            let host = caller.data_mut();
            let (from, to) = (vec3(x, y, z), vec3(to_x, to_y, to_z));
            let is_good = from.is_finite() && to.is_finite() && width > 0.0 && depth > 0.0;
            // A frame has no use for more.
            if is_good && host.marks.len() < 1000 {
                host.marks.push(Mark::between(from, to, width, depth));
            }
        },
    )?;
    linker.func_wrap(M, "remove", |mut caller: Of, object: u32| {
        let host = caller.data_mut();
        if let Some(index) = host.changeable(object) {
            host.remove(index);
        }
    })?;
    linker.func_wrap(M, "body", |mut caller: Of, object: u32, what: u32| {
        let host = caller.data_mut();
        let Some(index) = host.changeable(object) else {
            return 0;
        };
        u32::from(match what {
            0 => host.collapse(index),
            1 => host.get_up(index),
            2 => (host.physics.as_ref()).is_some_and(|physics| physics.is_lying(index)),
            _ => host.leave_body(index),
        })
    })?;
    linker.func_wrap(M, "copy", |mut caller: Of, object: u32| {
        let host = caller.data_mut();
        match host.changeable(object) {
            Some(index) => host.copy(index),
            None => Ok(NOTHING),
        }
    })?;
    linker.func_wrap(
        M,
        "find",
        |mut caller: Of, place: u32, length: u32, from: u32, what: u32| {
            let name = read_text(&mut caller, place, length)?;
            let host = caller.data();
            let objects = &host.document.objects;
            let is_it = |index: &usize| objects[*index].name == name;
            let found = match what {
                0 => (from as usize..objects.len()).find(|index| {
                    !host.models.contains(index) && is_it(index) && !host.removed.contains(index)
                }),
                _ => host.models.clone().find(is_it),
            };
            Ok(found.map_or(NOTHING, |index| host.number(index)))
        },
    )?;
    linker.func_wrap(
        M,
        "name",
        |mut caller: Of, object: u32, out: u32, most: u32| {
            let (memory, host) = memory(&mut caller)?;
            let name = (host.object(object)).map_or("", |index| &host.document.objects[index].name);
            let length = name.len().min(most as usize);
            put(memory, out, &name.as_bytes()[..length])?;
            Ok(length as u32)
        },
    )?;
    linker.func_wrap(
        M,
        "ray",
        |mut caller: Of, given: u32, without: u32, out: u32| {
            let (memory, host) = memory(&mut caller)?;
            let given = memory.get(given as usize..given as usize + 28);
            let given = given.ok_or_else(bad_place)?;
            let mut numbers = given
                .as_chunks::<4>()
                .0
                .iter()
                .map(|part| f32::from_le_bytes(*part));
            let mut next = || numbers.next().unwrap_or_default();
            let (from, way) = (vec3(next(), next(), next()), vec3(next(), next(), next()));
            let far = next();
            if way == Vec3::ZERO || !from.is_finite() || !way.is_finite() || far.is_nan() {
                return Ok(NOTHING);
            }
            let without = host.object(without);
            let physics = host.physics.as_ref();
            let Some((object, normal, distance)) =
                physics.and_then(|physics| physics.ray(from, way, far, without))
            else {
                return Ok(NOTHING);
            };
            let number = object.map(|index| host.number(index));
            let at = from + way * distance;
            let found = [at.x, at.y, at.z, normal.x, normal.y, normal.z, distance];
            write(&mut caller, out, &found)?;
            // One that a generator placed is no object, so it says nothing about it.
            Ok(number.unwrap_or(NOTHING - 1))
        },
    )?;
    linker.func_wrap(M, "key", |caller: Of, key: u32, pressed: u32| {
        u32::from(caller.data().is_down(key, pressed != 0))
    })?;
    linker.func_wrap(M, "controller", |mut caller: Of, out: u32| {
        let Input {
            sticks: [[x, y], [turn, tilt]],
            triggers: [left, right],
            by_controller,
            look: [look_x, look_y],
            maker,
            ..
        } = caller.data().input;
        let used = f32::from(by_controller);
        let maker = maker as u8 as f32;
        let all = [x, y, turn, tilt, left, right, used, maker, look_x, look_y];
        write(&mut caller, out, &all)
    })?;
    linker.func_wrap(M, "mouse", |mut caller: Of, out: u32| {
        let host = caller.data_mut();
        host.uses_mouse = true;
        let moved = host.input.mouse;
        write(&mut caller, out, &moved)
    })?;
    linker.func_wrap(
        M,
        "follow",
        |mut caller: Of, object: u32, distance: f32, height: f32, side: f32| {
            let host = caller.data_mut();
            let Some(index) = host.object(object) else {
                return;
            };
            if host.following.is_none_or(|known| known.object != index) {
                // Behind it, and a little from above.
                let turn = (host.physics.as_ref()).and_then(|physics| physics.place_now(index));
                let ahead = turn.map_or(Vec3::NEG_Z, |(_, turn)| turn * Vec3::NEG_Z);
                let ahead = ahead.with_y(0.0).normalize_or(Vec3::NEG_Z);
                let down = if distance > 0.0 { 0.25 } else { 0.0 };
                let from = host.camera.position;
                host.camera = Camera::new(from, from + ahead - Vec3::Y * down);
            }
            host.following = Some(Following {
                object: index,
                distance: if distance.is_finite() { distance } else { 0.0 },
                height: if height.is_finite() { height } else { 0.0 },
                side: if side.is_finite() { side } else { 0.0 },
            });
        },
    )?;
    linker.func_wrap(
        M,
        "camera",
        |mut caller: Of, x: f32, y: f32, z: f32, to_x: f32, to_y: f32, to_z: f32| {
            let host = caller.data_mut();
            let (from, to) = (vec3(x, y, z), vec3(to_x, to_y, to_z));
            if from.is_finite() && to.is_finite() && from.distance(to) > 1e-4 {
                host.camera = Camera::new(from, to);
                host.following = None;
                host.placed_camera = true;
            }
        },
    )?;
    linker.func_wrap(
        M,
        "screen",
        |mut caller: Of, what: u32, name: u32, length: u32| {
            let name = read_text(&mut caller, name, length)?;
            let host = caller.data_mut();
            let opens = what == 0;
            if what < 2 && host.screen_orders.len() < 100 {
                host.screens.retain(|open| *open != name);
                if opens {
                    host.screens.push(name.clone());
                }
                host.screen_orders.push((opens, name));
                return Ok(0);
            }
            Ok(u32::from(host.screens.contains(&name)))
        },
    )?;
    linker.func_wrap(M, "look_speed", |mut caller: Of, speed: f32| {
        if speed.is_finite() {
            caller.data_mut().look_speed = speed.clamp(0.0, 10.0);
        }
    })?;
    linker.func_wrap(M, "seen", |mut caller: Of, what: u32, out: u32| {
        let camera = &caller.data().camera;
        let value = match what {
            0 => camera.position,
            1 => camera.forward(),
            _ => camera.sides()[0],
        };
        write(&mut caller, out, &value.to_array())
    })?;
    linker.func_wrap(
        M,
        "say",
        |mut caller: Of, level: u32, place: u32, length: u32| {
            let text = read_text(&mut caller, place, length)?;
            let host = caller.data_mut();
            match level {
                0 => host.say(Level::Info, &text),
                1 => host.say(Level::Error, &text),
                _ => host.shown = text.chars().take(MOST_LETTERS).collect(),
            }
            Ok(())
        },
    )?;
    linker.func_wrap(M, "time", |caller: Of| caller.data().time)?;
    linker.func_wrap(M, "random", |mut caller: Of| caller.data_mut().random())?;
    linker.func_wrap(M, "runs", |mut caller: Of, object: u32| {
        caller.data_mut().runs = (object & PLACE) as usize;
    })?;
    linker.func_wrap(M, "join", |mut caller: Of, object: u32, what: u32| {
        let host = caller.data_mut();
        if let Some(index) = host.object(object) {
            *host.crowd.members.entry(index).or_default() |= what != 0;
            if what != 0
                && let Some(physics) = &mut host.physics
            {
                physics.join_crowd(index);
            }
        }
    })?;
    linker.func_wrap(
        M,
        "apart",
        |mut caller: Of, object: u32, room: f32, out: u32| {
            let push = caller.data_mut().apart(object, room);
            write(&mut caller, out, &push.to_array())
        },
    )?;
    linker.func_wrap(
        M,
        "way",
        |mut caller: Of, object: u32, x: f32, y: f32, z: f32, out: u32| {
            // So that a loop without an end stops as soon as any other.
            let left = caller.get_fuel()?;
            caller.set_fuel(left.saturating_sub(WAY_FUEL))?;
            let host = caller.data_mut();
            let own = host.object(object);
            let physics = host.physics.as_mut().zip(own);
            let route = physics.map_or(Route::None, |(physics, own)| {
                physics.way(own, vec3(x, y, z))
            });
            match route {
                Route::Next(next) => write(&mut caller, out, &next.to_array()).map(|()| 1),
                Route::Looking => Ok(2),
                Route::None => Ok(0_u32),
            }
        },
    )?;
    linker.func_wrap(M, "nearby", |mut caller: Of, object: u32, far: f32| {
        let found = caller.data_mut().find_nearby(object, far);
        // So that a loop without an end stops as soon as any other.
        let left = caller.get_fuel()?;
        caller.set_fuel(left.saturating_sub(100 * u64::from(found)))?;
        Ok::<_, wasmi::Error>(found)
    })?;
    linker.func_wrap(M, "take_nearby", |mut caller: Of, out: u32, count: u32| {
        let (memory, host) = memory(&mut caller)?;
        let found = &host.nearby[..host.nearby.len().min(count as usize)];
        let room = memory.get_mut(out as usize..out as usize + 4 * found.len());
        let room = room.ok_or_else(bad_place)?;
        for (room, index) in room.as_chunks_mut::<4>().0.iter_mut().zip(found) {
            *room = index.to_le_bytes();
        }
        Ok(())
    })?;
    linker.func_wrap(
        M,
        "sound",
        |mut caller: Of, name: u32, length: u32, what: u32, object: u32, place: u32| {
            let name = read_text(&mut caller, name, length)?;
            let (memory, host) = memory(&mut caller)?;
            let at = match what {
                0 => At::Everywhere,
                1 => match host.object(object) {
                    Some(index) => At::Object(index),
                    None => return Ok(NOTHING),
                },
                _ => {
                    let given = memory.get(place as usize..place as usize + 12);
                    let given = given.ok_or_else(bad_place)?.as_chunks::<4>().0;
                    let at =
                        Vec3::from_slice(&[0, 1, 2].map(|axis| f32::from_le_bytes(given[axis])));
                    if !at.is_finite() {
                        return Ok(NOTHING);
                    }
                    At::Place(at)
                }
            };
            Ok::<_, wasmi::Error>(host.play_sound(&name, at))
        },
    )?;
    linker.func_wrap(
        M,
        "change_sound",
        |mut caller: Of, sound: u32, what: u32, value: f32, seconds: f32| {
            caller.data_mut().change_sound(sound, what, value, seconds);
        },
    )?;
    // A number, or a word if it has a length.
    linker.func_wrap(
        M,
        "set_sound",
        |mut caller: Of, sound: u32, name: u32, length: u32, text: u32, long: u32, value: f32| {
            let name = read_text(&mut caller, name, length)?;
            let said = read_text(&mut caller, text, long)?;
            let value = match said.is_empty() {
                true => CueValue::Number(value),
                false => CueValue::Word(word(&said)),
            };
            caller.data_mut().set_sound(sound, &name, value, &said);
            Ok::<_, wasmi::Error>(())
        },
    )?;
    linker.func_wrap(
        M,
        "hit_sound",
        |mut caller: Of, sound: u32, name: u32, length: u32| {
            let name = read_text(&mut caller, name, length)?;
            caller.data_mut().hit_sound(sound, &name);
            Ok::<_, wasmi::Error>(())
        },
    )?;
    linker.func_wrap(M, "beat", |caller: Of, sound: u32| {
        (caller.data().music.get(&sound)).map_or(0.0, |(_, place)| place.beat)
    })?;
    linker.func_wrap(
        M,
        "is_in_section",
        |mut caller: Of, sound: u32, name: u32, length: u32| {
            let name = read_text(&mut caller, name, length)?;
            let is_in = caller.data().is_in_section(sound, &name);
            Ok::<_, wasmi::Error>(u32::from(is_in))
        },
    )?;
    linker.func_wrap(
        M,
        "change_group",
        |mut caller: Of, name: u32, length: u32, volume: f32, seconds: f32| {
            let name = read_text(&mut caller, name, length)?;
            caller.data_mut().change_group(&name, volume, seconds);
            Ok::<_, wasmi::Error>(())
        },
    )?;
    linker.func_wrap(M, "is_sounding", |caller: Of, sound: u32| {
        u32::from(caller.data().sounding.contains(&sound))
    })?;
    linker.func_wrap(M, "quit", |mut caller: Of| {
        caller.data_mut().quits = true;
    })?;
    linker.func_wrap(M, "restart", |mut caller: Of| {
        caller.data_mut().restarts = true;
    })?;
    linker.func_wrap(
        M,
        "go_on",
        |mut caller: Of, name: u32, length: u32, what: u32| {
            let name = read_text(&mut caller, name, length)?;
            caller.data_mut().go_on(&name, what != 0);
            Ok(())
        },
    )?;
    linker.func_wrap(
        M,
        "remember",
        |mut caller: Of, name: u32, length: u32, value: u32, value_length: u32| {
            let name = read_text(&mut caller, name, length)?;
            let value = read_text(&mut caller, value, value_length)?;
            caller.data_mut().remember(name, value)
        },
    )?;
    linker.func_wrap(
        M,
        "keep",
        |mut caller: Of, name: u32, length: u32, value: u32, value_length: u32| {
            let name = read_text(&mut caller, name, length)?;
            let value = read_text(&mut caller, value, value_length)?;
            caller.data_mut().keep(name, value)
        },
    )?;
    linker.func_wrap(
        M,
        "saved",
        |mut caller: Of, what: u32, name: u32, length: u32| {
            let name = read_text(&mut caller, name, length)?;
            Ok(u32::from(caller.data_mut().save(what, &name)?))
        },
    )?;
    // What `text_from` in script_api.rs asks for. Returns how long that is, even if
    // there is no room for it, or `NOTHING`.
    linker.func_wrap(
        M,
        "text",
        |mut caller: Of, what: u32, name: u32, length: u32, out: u32, most: u32| {
            let name = read_text(&mut caller, name, length)?;
            let (memory, host) = memory(&mut caller)?;
            let saves = host.stage.saves.get();
            let text = match what {
                0 => host.stage.scenes.get(host.stage.place).cloned(),
                1 => host.memories.get(&name).cloned(),
                2 => saves.values().get(&name).cloned(),
                3 => {
                    let names = saves.games();
                    let names: Vec<_> = names.iter().map(|game| &*game.name).collect();
                    Some(names.join("\n"))
                }
                4 => saves.game(&name).map(|game| game.scene.clone()),
                5 => saves.game(&name).map(saves::SavedGame::when),
                7 => {
                    let object = name.parse().ok().and_then(|number| host.object(number));
                    object.and_then(|index| host.lasting_key(index))
                }
                // No name of a saved game has such a letter.
                _ => name.split_once('\n').and_then(|(game, name)| {
                    let game = saves.game(game)?;
                    game.values.get(name).cloned()
                }),
            };
            let Some(text) = text else {
                return Ok(NOTHING);
            };
            if text.len() <= most as usize {
                put(memory, out, text.as_bytes())?;
            }
            Ok(text.len() as u32)
        },
    )?;
    Ok(linker)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        cues::Cue,
        document::{Body, Library},
        physics,
        scripts::{API, AttachedScript, Value, tests::built},
        sounds::SoundAsset,
    };

    /// A floor, and other objects with a script each.
    struct Test {
        document: Document,
        physics: Option<Physics>,
        game: Option<Game>,
    }

    impl Test {
        fn new(objects: Vec<Object>, code: &str) -> Self {
            let mut document = Document::default();
            document.objects.truncate(1);
            document.objects.extend(objects);
            let id = document.add_script("test", Some(code));
            document.attach(&[1], id).unwrap();
            Self::of(document)
        }

        fn of(document: Document) -> Self {
            Self::with(document, &Library::new())
        }

        fn with(document: Document, library: &Library) -> Self {
            Self::on(document, library, Stage::default())
        }

        fn on(document: Document, library: &Library, stage: Stage) -> Self {
            let built = built(&document.scripts);
            let camera = Camera::new(vec3(0.0, 2.0, 8.0), Vec3::ZERO);
            let game = Game::new(&document, library, &built, camera, stage).unwrap();
            Self {
                physics: Physics::new(game.document(), library),
                game: Some(game),
                document,
            }
        }

        fn game(&mut self) -> &mut Game {
            self.game.as_mut().unwrap()
        }

        fn play(&mut self, until: f32) -> &mut Self {
            physics::advance(&mut self.physics, &mut self.game, until);
            self
        }

        fn at(&self, index: usize) -> Vec3 {
            let physics = self.physics.as_ref().unwrap();
            physics.place_now(index).unwrap().0
        }

        fn said(&mut self) -> Vec<String> {
            let said = self.game().take_said().into_iter();
            said.map(|(_, text)| text).collect()
        }

        fn press(&mut self, key: KeyCode, is_down: bool) {
            self.game().input.set(Button::Key(key), is_down);
        }
    }

    fn object(name: &str, body: Body, position: Vec3) -> Object {
        Object {
            name: name.into(),
            body,
            position,
            ..Object::new(Shape::Cube)
        }
    }

    /// A script without settings, from what its functions do.
    fn script(start: &str, update: &str, touched: &str) -> String {
        format!(
            "use maximus::*;
script! {{ pub struct Test {{ count: i32 = 0, }} }}
#[allow(unused_variables)]
impl Script for Test {{
    fn start(&mut self, me: Object) {{ {start} }}
    fn update(&mut self, me: Object, dt: f32) {{ {update} }}
    fn touched(&mut self, me: Object, other: Object) {{ {touched} }}
}}"
        )
    }

    #[test]
    fn keys_are_in_the_same_order_as_in_the_code() {
        let list = API.split("pub enum Key {").nth(1).unwrap();
        let list = list.split('}').next().unwrap();
        let lines = list
            .lines()
            .map(|line| line.split("//").next().unwrap().trim());
        let names = lines.flat_map(|line| line.split(',')).map(str::trim);
        let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
        assert_eq!(names, KEYS.map(|(name, _)| name));
    }

    #[test]
    fn scripts_move_things_with_keys() {
        let update = "self.count += 1;
            if key(Key::W) { me.set_position(me.position() + vec3(0.0, 0.0, 3.0) * dt); }
            if key_pressed(Key::Space) { log(format!(\"jump at {}\", self.count)); }
            show(me.name());";
        let one = object("One", Body::Fixed, vec3(0.0, 5.0, 0.0));
        let mut test = Test::new(vec![one], &script("", update, ""));
        assert_eq!(test.play(0.5).at(1).z, 0.0);
        test.press(KeyCode::KeyW, true);
        test.press(KeyCode::Space, true);
        test.play(1.5);
        let z = test.at(1).z;
        assert!((z - 3.0).abs() < 0.11, "{z}");
        // Once, although it is still held.
        assert_eq!(test.said().len(), 1);
        assert_eq!(test.game().shown(), "One");
        test.press(KeyCode::KeyW, false);
        test.play(2.0);
        assert!((test.at(1).z - z).abs() < 0.06);
        // The scene itself stays as it was.
        assert_eq!(test.document.objects[1].position.z, 0.0);
    }

    #[test]
    fn scripts_hear_what_touches_and_take_it_away() {
        let coin = object("Coin", Body::None, vec3(0.0, 1.5, 0.0));
        let ball = object("Ball", Body::Moving, vec3(0.0, 4.0, 0.0));
        let touched = "log(format!(\"{} by {}\", me.name(), other.name())); me.remove();
            log(me.exists());";
        let mut test = Test::new(vec![coin, ball], &script("", "", touched));
        test.play(2.0);
        assert_eq!(test.said(), ["Coin by Ball", "false"]);
        // It fell through, because the coin stops nothing.
        assert!(test.at(2).y < 1.0, "{}", test.at(2));
        assert!(test.game().document().objects[1].hidden);
        assert!(test.game().take_changed());
    }

    #[test]
    fn scripts_make_change_and_find_objects() {
        let start = "let other = Object::find(\"Other\").unwrap();
            other.set_color(vec3(1.0, 0.0, 2.0));
            let copy = other.copy();
            copy.set_position(vec3(4.0, 3.0, 0.0));
            copy.hide();
            log(Object::find_all(\"Other\").len());
            log(Object::find(\"Nobody\").is_none());
            let hit = ray(vec3(0.0, 9.0, 0.0), -Vec3::Y, 50.0, None).unwrap();
            log(hit.object.name());
            log(ray(vec3(0.0, 9.0, 0.0), -Vec3::Y, 50.0, Some(me)).unwrap().object.name());
            me.set_rotation(vec3(0.0, 90.0, 0.0));
            log(me.rotation());";
        let one = object("One", Body::Fixed, vec3(0.0, 5.0, 0.0));
        let other = object("Other", Body::Fixed, vec3(0.0, 1.0, 0.0));
        let mut test = Test::new(vec![one, other], &script(start, "", ""));
        test.play(0.1);
        let said = test.said();
        assert_eq!(said[..4], ["2", "true", "One", "Other"], "{said:?}");
        assert!(said[4].contains("90"), "{said:?}");
        let objects = test.game().document().objects.clone();
        assert_eq!(objects.len(), 4);
        assert_eq!(objects[2].color, [1.0, 0.0, 1.0]);
        assert!(objects[3].hidden && !objects[2].hidden);
        assert_eq!(test.at(3), vec3(4.0, 3.0, 0.0));
    }

    #[test]
    fn scripts_aim_and_change_lamps() {
        let start = "me.look_along(Vec3::X); me.set_cone(500.0, 0.5); me.set_range(7.0);";
        let mut lamp = object("Torch", Body::None, Vec3::Y);
        lamp.shape = Shape::Lamp;
        lamp.set_light_type(crate::document::LightType::Spot);
        let mut test = Test::new(vec![lamp], &script(start, "", ""));
        test.play(0.1);
        assert!(test.game().take_changed());
        let document = test.game().document().clone();
        let lamp = &document.objects[1];
        assert_eq!((lamp.cone_angle, lamp.cone_softness), (170.0, 0.5));
        assert_eq!(lamp.reach, 7.0);
        let scene = Library::new().scene(&document, crate::animation::Moves::Game);
        assert!((scene.lights[0].turn * Vec3::NEG_Z).abs_diff_eq(Vec3::X, 1e-4));
        assert_eq!(scene.lights[0].range, 7.0);
    }

    #[test]
    fn every_moment_has_its_own_lines() {
        let update =
            "self.count += 1; for _ in 0..if self.count == 2 { 30 } else { 1 } { log(1); }";
        let mut test = Test::new(
            vec![object("A", Body::None, Vec3::Y)],
            &script("", update, ""),
        );
        test.play(1.0);
        let said = test.said();
        assert!(said.len() > 70, "{}", said.len());
        assert_eq!(
            said[1 + MOST_LINES],
            format!("{} more lines in the same moment", 30 - MOST_LINES)
        );
    }

    #[test]
    fn copies_go_on_moving_and_generators_stay() {
        let start = "me.copy(); Object::find(\"Gen\").unwrap().remove();";
        let one = Object {
            circling: 90.0,
            circle: [2.0, 0.0],
            ..object("One", Body::Fixed, Vec3::Y * 3.0)
        };
        let gen_ = Object {
            name: "Gen".into(),
            ..Object::new(Shape::Generator)
        };
        let mut test = Test::new(
            vec![one, gen_],
            &script("if Object::find_all(\"One\").len() > 1 { return; }", "", "")
                .replace("{ return; }", &format!("{{ return; }} {start}")),
        );
        test.play(1.0);
        let (one, copy) = (test.at(1), test.at(3));
        assert!(
            one.distance(copy) < 0.05 && one.distance(Vec3::Y * 3.0) > 0.5,
            "{one} {copy}"
        );
        assert!(!test.game().document().objects[2].hidden);
        assert!(test.said()[0].contains("Turn it into objects"));
    }

    #[test]
    fn scripts_press_soft_ground() {
        let start = "press(Vec3::ZERO, Vec3::X * 2.0, 0.5, 1.0); press(Vec3::X * f32::NAN, Vec3::X, 0.5, 1.0);";
        let mut test = Test::new(
            vec![object("A", Body::None, Vec3::Y)],
            &script(start, "", ""),
        );
        test.play(0.1);
        let marks = test.game().take_marks();
        assert_eq!(marks, [Mark::between(Vec3::ZERO, Vec3::X * 2.0, 0.5, 1.0)]);
        assert!(test.game().take_marks().is_empty());
    }

    #[test]
    fn scripts_start_and_stop_particles() {
        let mut sparks = object("A", Body::None, Vec3::Y);
        (sparks.shape, sparks.particles) = (Shape::Sparks, Some(Default::default()));
        let start = "me.burst(); me.burst_at(vec3(0.0, 5.0, 0.0), Vec3::X);";
        let update = "if time() > 0.5 { me.stop_particles(); }\n            if time() > 1.5 { me.start_particles(); me.set_amount(3.0); }";
        let mut test = Test::new(vec![sparks], &script(start, update, ""));
        let mut said = |seconds| {
            test.play(seconds);
            let mut known = None;
            let host = test.game().host_mut();
            assert!(
                host.characters
                    .say_of_particles(1, |said| known = Some(said.clone()))
            );
            known.unwrap()
        };
        let first = said(0.2);
        assert!(first.calls.len() == 2 && first.stops.is_empty());
        assert!(first.calls[0].place.w_axis.y > 0.9 && first.calls[1].place.w_axis.y == 5.0);
        let stop = said(1.0).stops[0];
        assert!(
            (0.45..0.6).contains(&stop.0) && stop.1.is_none(),
            "{stop:?}"
        );
        let again = said(2.0);
        assert!(again.stops[0].1.unwrap() > 1.4 && again.amount == Some(3.0));
    }

    #[test]
    fn the_game_can_start_again() {
        let update = "if time() > 0.5 { restart(); }";
        let mut test = Test::new(
            vec![object("A", Body::None, Vec3::Y)],
            &script("", update, ""),
        );
        test.play(3.0);
        assert!(test.game().restarts() && test.game().time() < 0.6);
        assert!(!test.game().quits());
        // Or end.
        let quits = script("", &update.replace("restart", "quit"), "");
        let mut test = Test::new(vec![object("A", Body::None, Vec3::Y)], &quits);
        test.play(3.0);
        assert!(test.game().quits() && test.game().time() < 0.6);
    }

    #[test]
    fn broken_scripts_stop_the_game_and_not_the_editor() {
        for (update, wanted) in [
            ("loop { self.count += 1; }", "of A"),
            (
                "let list = vec![1]; log(list[self.count as usize + 3]);",
                "test.rs:",
            ),
            (
                "let mut all = Vec::new(); loop { all.push(vec![0_u8; 1 << 20]); }",
                "",
            ),
            (
                "let b = Object::find(\"B\").unwrap(); loop { b.copy(); }",
                "too many",
            ),
        ] {
            let code = script("", update, "");
            let mut test = Test::new(
                ["A", "B"]
                    .map(|name| object(name, Body::None, Vec3::Y))
                    .to_vec(),
                &code,
            );
            test.play(1.0);
            assert!(test.game().has_ended(), "{update}");
            let error = test.game().take_error().unwrap();
            assert!(error.contains(wanted), "{update}: {error}");
            assert!(test.game().has_ended() && test.game().take_error().is_none());
        }
    }

    fn with_player(objects: Vec<Object>) -> (Test, usize) {
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend(objects);
        // The player of an older scene gets today's code instead of a second file.
        document.add_script("player", Some(include_str!("player_script_old.rs")));
        let player = document.add_player(vec3(0.0, 0.5, 0.0)).unwrap();
        assert_eq!(document.scripts.len(), 1);
        (Test::of(document), player)
    }

    #[test]
    fn the_player_walks_jumps_and_stops_at_walls() {
        let wall = Object {
            scale: vec3(8.0, 4.0, 0.5),
            ..object("Wall", Body::Fixed, vec3(0.0, 2.0, -5.0))
        };
        let (mut test, player) = with_player(vec![wall]);
        let floor = test.play(1.0).at(player).y;
        assert!((floor - 0.9).abs() < 0.06, "{floor}");
        // The camera looks along -z.
        test.press(KeyCode::KeyW, true);
        let z = test.play(1.5).at(player).z;
        assert!((-2.0..-1.2).contains(&z), "{z}");
        let place = test.play(4.0).at(player);
        assert!((-4.5..-4.2).contains(&place.z), "{place}");
        assert!((place.y - floor).abs() < 0.05, "{place}");
        test.press(KeyCode::KeyW, false);
        test.press(KeyCode::Space, true);
        let mut highest = 0.0_f32;
        for step in 0..60 {
            highest = highest.max(test.play(4.0 + step as f32 / 60.0).at(player).y);
        }
        assert!((highest - floor - 1.3).abs() < 0.15, "{highest}");
        assert!((test.at(player).y - floor).abs() < 0.05);
        assert_eq!(test.said(), Vec::<String>::new());
    }

    fn pillar(name: &str) -> (Library, Object) {
        let file = crate::model::tests::write_pillar(name);
        let mut library = Library::new();
        let object = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        (library, object)
    }

    /// Someone with arms, legs and a head, and a script that does this.
    fn person(name: &str, start: &str, update: &str, others: Vec<Object>) -> (Library, Document) {
        let file = crate::model::tests::write_person(name);
        let mut library = Library::new();
        let mut person = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        (person.name, person.position) = ("Hero".into(), Vec3::ZERO);
        person.animator.get_or_insert_default().clip = "Idle".into();
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.push(person);
        document.objects.extend(others);
        let id = document.add_script("test", Some(&script(start, update, "")));
        document.attach(&[1], id).unwrap();
        (library, document)
    }

    /// Where a bone of the person is in the scene.
    fn bone_at(test: &mut Test, object: usize, bone: &str) -> Vec3 {
        let physics = test.physics.take();
        let host = test.game().host();
        let own = host.transform_of(object, physics.as_ref());
        let at = host.characters.bone(object, bone, host.time).unwrap();
        test.physics = physics;
        (own * at).w_axis.truncate()
    }

    #[test]
    fn feet_stand_on_slopes_and_steps() {
        // Level ground changes nothing.
        let (library, document) = person("level", "", "me.walk(vec3(0.0, -2.0, 0.0));", Vec::new());
        let mut test = Test::with(document, &library);
        test.play(1.0);
        let level = ["LeftFoot", "RightFoot", "Hips"].map(|bone| bone_at(&mut test, 1, bone).y);
        assert!((level[0] - level[1]).abs() < 1e-3, "{level:?}");
        assert!(
            (level[0] - 0.09).abs() < 0.03 && (level[2] - 1.0).abs() < 0.03,
            "{level:?}"
        );

        // One foot on a step, the other beside it.
        let step = Object {
            scale: vec3(2.0, 0.25, 4.0),
            ..object("Step", Body::Fixed, vec3(1.03, 0.125, 0.0))
        };
        let (library, mut document) =
            person("step", "", "me.walk(vec3(0.0, -2.0, 0.0));", vec![step]);
        document.objects[1].position.y = 0.3;
        let mut test = Test::with(document.clone(), &library);
        test.play(1.5);
        let [left, right, hips] =
            ["LeftFoot", "RightFoot", "Hips"].map(|bone| bone_at(&mut test, 1, bone));
        assert!((left.y - 0.34).abs() < 0.03, "{left}");
        assert!((right.y - 0.09).abs() < 0.03, "{right}");
        // The hips come down so far that the lower leg reaches the ground, and no leg gets longer.
        assert!(hips.y < 1.05, "{hips}");
        let [hip, knee] = ["RightUpLeg", "RightLeg"].map(|bone| bone_at(&mut test, 1, bone));
        assert!((hip.distance(knee) - 0.42).abs() < 1e-3);
        assert!((knee.distance(right) - 0.41).abs() < 1e-3);
        // The knee of the higher foot bends to the front.
        assert!(bone_at(&mut test, 1, "LeftLeg").z > 0.1);

        // Switched off, they stay as the animation has them.
        document.objects[1].animator.as_mut().unwrap().stands = false;
        let mut test = Test::with(document, &library);
        test.play(1.5);
        let [left, right] = ["LeftFoot", "RightFoot"].map(|bone| bone_at(&mut test, 1, bone));
        assert!((left.y - right.y).abs() < 1e-3);
    }

    #[test]
    fn a_walk_carries_its_object_and_stops_at_walls() {
        let wall = Object {
            scale: vec3(4.0, 3.0, 0.5),
            ..object("Wall", Body::Fixed, vec3(0.0, 1.5, 4.0))
        };
        let start = "me.play(\"Walk\", 0.0);";
        let (library, mut document) = person("carried", start, "", vec![wall]);
        document.objects[1].animator.as_mut().unwrap().carries = true;
        let mut test = Test::with(document.clone(), &library);
        test.play(2.0);
        // 1.5 m in each second, and no step further than its feet go.
        assert!((test.at(1).z - 3.0).abs() < 0.05, "{}", test.at(1));
        assert!(test.at(1).y.abs() < 0.05);
        test.play(4.0);
        assert!(test.at(1).z < 3.75, "{}", test.at(1));
        // Turned around, twice as fast and twice as large, it goes the other way.
        document.objects[1].rotation.y = 180.0;
        document.objects[1].scale = Vec3::splat(2.0);
        let text = &mut std::sync::Arc::make_mut(&mut document.scripts[0]).code;
        *text = text.replace(
            start,
            "me.set_animation_speed(2.0); me.play(\"Walk\", 0.0);",
        );
        let mut test = Test::with(document.clone(), &library);
        test.play(1.0);
        assert!((test.at(1).z + 6.0).abs() < 0.15, "{}", test.at(1));
        // A script that walks says how it falls, but the animation where it goes.
        let text = &mut std::sync::Arc::make_mut(&mut document.scripts[0]).code;
        *text = text.replace(
            "fn update(&mut self, me: Object, dt: f32) {",
            "fn update(&mut self, me: Object, dt: f32) { me.walk(vec3(9.0, -2.0, 0.0));",
        );
        assert!(text.contains("vec3(9.0"));
        let mut test = Test::with(document.clone(), &library);
        test.play(1.0);
        assert!(
            test.at(1).x.abs() < 0.05 && test.at(1).z < -5.5,
            "{}",
            test.at(1)
        );
        // Without an animation that goes anywhere, the script decides.
        document.objects[1].animator.as_mut().unwrap().carries = false;
        let mut test = Test::with(document, &library);
        test.play(1.0);
        assert!(test.at(1).x > 8.0);
    }

    #[test]
    fn a_body_collapses_and_gets_up_again() {
        let update = "
            if self.count == 0 && time() > 0.2 {
                self.count = 1;
                log(me.collapse());
                log(me.is_lying());
            }
            if self.count == 1 && time() > 4.0 {
                self.count = 2;
                me.stand_up();
                log(me.is_lying());
            }
            me.walk(vec3(if time() < 0.2 { 2.0 } else { 0.0 }, -2.0, 0.0));";
        let (library, document) = person("falls", "", update, Vec::new());
        let mut test = Test::with(document, &library);
        let bones = [
            "Hips",
            "Spine",
            "Head",
            "LeftForeArm",
            "RightForeArm",
            "LeftLeg",
            "RightLeg",
            "LeftFoot",
            "RightFoot",
        ];
        let mut before: Option<[Vec3; 9]> = None;
        for step in 1..=230 {
            test.play(step as f32 / 60.0);
            let now = bones.map(|bone| bone_at(&mut test, 1, bone));
            for at in now {
                assert!(at.is_finite() && at.y > -0.05, "{step}: {at}");
            }
            if let Some(before) = before {
                let far = |(a, b): (&Vec3, &Vec3)| a.distance(*b);
                let fastest = now.iter().zip(&before).map(far).fold(0.0, f32::max);
                // Nothing jumps.
                assert!(fastest < 0.3, "{step}: {fastest}");
            }
            before = Some(now);
        }
        let lies = before.unwrap();
        assert!(lies.iter().all(|at| at.y < 0.45), "{lies:?}");
        // It is as long as before: nothing came apart.
        let [hips, spine] = [lies[0], lies[1]];
        assert!((hips.distance(spine) - 0.1).abs() < 1e-3);
        // At rest, nothing moves between two pictures.
        let time = test.game().time();
        let actor = test.game().characters().get(1).unwrap().clone();
        assert!(!actor.read(|playing| playing.changed_after(time - 0.2) || playing.moves()));
        test.play(5.5);
        assert!(bone_at(&mut test, 1, "Head").y > 1.4);
        assert_eq!(test.said(), ["true", "true", "false"]);
    }

    #[test]
    fn slow_walkers_go_up_stairs_and_slopes_as_fast_as_they_should() {
        let goes = |others: Vec<Object>, speed: f32| {
            let update = format!("me.walk(vec3(0.0, -2.0, {speed:?}));");
            let (library, document) = person("slow", "", &update, others);
            let mut test = Test::with(document, &library);
            test.play(3.0);
            let up = test.at(1);
            (up.z / (speed * 3.0), up.y)
        };
        // 12 m long, beginning at z = 1, 20 degrees up or down.
        for (turn, speed) in [(-20.0_f32, 1.5), (-20.0, 4.0), (-35.0, 1.0)] {
            let (sin, cos) = turn.to_radians().sin_cos();
            let slope = Object {
                scale: vec3(4.0, 1.0, 12.0),
                rotation: vec3(turn, 0.0, 0.0),
                ..object(
                    "Slope",
                    Body::Fixed,
                    vec3(0.0, -0.5 * cos - 6.0 * sin, 1.0 + 6.0 * cos + 0.5 * sin),
                )
            };
            let (part, high) = goes(vec![slope], speed);
            assert!(
                (part - 1.0).abs() < 0.04 && high > 0.4,
                "{turn} {speed}: {part} {high}"
            );
        }
        for speed in [0.8, 1.5, 4.0] {
            let stair = |step: usize| Object {
                scale: vec3(4.0, 0.2 * (step + 1) as f32, 0.4),
                ..object(
                    "Stair",
                    Body::Fixed,
                    vec3(0.0, 0.1 * (step + 1) as f32, 1.0 + 0.4 * step as f32),
                )
            };
            let (part, high) = goes((0..40).map(stair).collect(), speed);
            assert!(
                part > 0.9 && part < 1.1 && high > 0.5,
                "{speed}: {part} {high}"
            );
        }
    }

    #[test]
    fn walkers_stop_at_loose_boxes_that_cannot_move_away() {
        for (size, speed) in [(0.5, 4.0), (1.0, 4.0), (2.0, 4.0), (3.0, 1.5), (3.0, 0.5)] {
            let middle = 1.0 + size / 2.0;
            let crate_ = Object {
                scale: Vec3::splat(size),
                ..object("Crate", Body::Moving, vec3(0.0, size / 2.0, middle))
            };
            let wall = Object {
                scale: vec3(9.0, 6.0, 1.0),
                ..object("Wall", Body::Fixed, vec3(0.0, 3.0, 1.5 + size))
            };
            let update = format!("me.walk(vec3(0.0, -2.0, {speed:?}));");
            let (library, document) = person("crate", "", &update, vec![crate_, wall]);
            let mut test = Test::with(document, &library);
            test.play(3.0);
            assert!(test.at(1).z < 0.85, "{size} {speed}: {}", test.at(1));
            let moved = test.at(2).distance(vec3(0.0, size / 2.0, middle));
            // It shifts a little, but isn't thrown aside.
            assert!(moved < 0.3, "{size} {speed}: {moved}");
        }
    }

    #[test]
    fn who_lies_stays_there_and_copies_stand() {
        let update = "
            self.count += 1;
            if self.count == 10 { me.collapse(); }
            if self.count == 200 { let twin = me.copy(); twin.set_position(vec3(5.0, 0.0, 0.0)); }
            if self.count > 10 && self.count < 400 { me.turn(vec3(0.0, 3.0, 0.0)); }
            if self.count == 400 { me.stand_up(); me.set_position(vec3(0.0, 4.0, 0.0)); }";
        let update = format!("if me.position().x > 3.0 {{ return; }} {update}");
        let (library, mut document) = person("turned", "", &update, Vec::new());
        document.objects[1].body = Body::Moving;
        let mut test = Test::with(document, &library);
        test.play(5.0);
        let before = bone_at(&mut test, 1, "Head");
        let from = vec3(5.0, 1.0, 3.0);
        let hit = test
            .physics
            .as_ref()
            .unwrap()
            .ray(from, -Vec3::Z, 5.0, None);
        assert_eq!(hit.map(|hit| hit.0), Some(Some(2)));
        test.play(6.0);
        let after = bone_at(&mut test, 1, "Head");
        assert!(after.distance(before) < 1e-3, "{before} {after}");
        // It falls again as before.
        test.play(9.0);
        assert!(!test.physics.as_ref().unwrap().is_lying(1));
        assert!(test.at(1).y < 1.0, "{}", test.at(1));
    }

    #[test]
    fn a_body_that_was_cleared_away_is_forgotten() {
        let update = "if self.count == 0 && time() > 0.2 { self.count = 1; me.die(); }";
        let (library, document) = person("cleared", "", update, Vec::new());
        let mut test = Test::with(document, &library);
        test.play(0.5);
        let host = test.game().running.store.data_mut();
        let body = host.dead[0];
        host.remove(body);
        host.remove(body);
        assert!(host.dead.is_empty());
        assert_eq!(host.gone.iter().filter(|&&gone| gone == body).count(), 1);
    }

    #[test]
    fn who_dies_leaves_a_body_behind() {
        let update = "if self.count == 0 && time() > 0.2 { self.count = 1; me.die(); }";
        let (library, mut document) = person("dies", "", update, Vec::new());
        document.objects.push(Object {
            attached: Some(crate::attached::Attached {
                to: "Hero".into(),
                bone: "RightForeArm".into(),
                position: Vec3::ZERO,
                rotation: Vec3::ZERO,
            }),
            scale: Vec3::splat(0.1),
            ..object("Sword", Body::Fixed, Vec3::ZERO)
        });
        let mut test = Test::with(document.clone(), &library);
        test.play(3.0);
        let host = test.game().host();
        assert!(host.removed.contains(&1));
        let body = host.document.objects.len() - 1;
        assert_eq!(host.document.objects[body].name, "Hero (Body)");
        assert!(host.document.objects[body].scripts.is_empty());
        // It still holds what it had.
        assert_eq!(host.characters.hold(2).map(|hold| hold.owner), Some(body));
        assert!(!host.document.objects[2].hidden);
        assert!(bone_at(&mut test, body, "Head").y < 0.5);
        let physics = test.physics.as_ref().unwrap();
        assert!(physics.is_lying(body) && !physics.is_lying(1));
        // Nobody bumps into it.
        let from = bone_at(&mut test, body, "Spine") + Vec3::Y * 2.0;
        let hit = test
            .physics
            .as_ref()
            .unwrap()
            .ray(from, -Vec3::Y, 5.0, None);
        assert_eq!(hit.unwrap().0, Some(0));

        document.objects[1].animator.as_mut().unwrap().collapses = false;
        let count = document.objects.len();
        let mut test = Test::with(document, &library);
        test.play(1.0);
        assert!(test.game().host().document.objects.len() == count);
    }

    #[test]
    fn scripts_change_faces() {
        let file = crate::model::tests::write_pillar_with_face("faces");
        let mut library = Library::new();
        let mut object = library.import(&file).unwrap().0.remove(0);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        object.name = "Hero".into();
        let animator = object.animator.as_mut().unwrap();
        (animator.clip, animator.blinks) = ("Idle".into(), false);
        animator.face.insert("Bulge".into(), 0.25);
        let start = r#"
            log(me.faces().join(" "));
            log(me.set_face("blink", 0.5, 1.0));
            log(me.set_face("Smile", 1.0, 0.0));"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.push(object);
        let id = document.add_script("test", Some(&script(start, "", "")));
        document.attach(&[1], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(3.0);
        let said = test.said();
        let wrong = "Hero: its face has no \"Smile\", only: Bulge, Blink.";
        for text in ["Bulge Blink", "true", "false", wrong] {
            assert!(
                said.iter().any(|one| one.contains(text)),
                "{text}: {said:?}"
            );
        }
        let host = test.game().host();
        let actor = host.characters.get(1).unwrap();
        let face = |time| actor.read(|playing| playing.face(time, &actor.cast.rig));
        assert_eq!(face(2.0), [0.25, 0.5]);
        assert!(face(0.5)[1] > 0.1 && face(0.5)[1] < 0.4);
    }

    #[test]
    fn scripts_choose_what_a_character_plays() {
        let (library, mut object) = pillar("played");
        object.name = "Hero".into();
        object.position = Vec3::Y * 3.0;
        let start = r#"
            if Object::find_all("Hero").len() > 1 {
                // A copy has the script too.
                self.count = 9;
                return;
            }
            log(me.animations().join(" "));
            log(me.animation());
            log(me.bone("Spine").unwrap().y > 3.9);
            log(me.bone("Tail").is_none());
            me.set_animation_speed(0.5);
            log(me.play("Fly", 0.0));
            me.play("Fly", 0.0);
            log(me.play_once("lean", 0.1));
            log(me.animation());"#;
        let update = r#"
            if self.count == 0 { me.play("Idle", 0.2); }
            if self.count == 0 && time() > 1.1 {
                self.count = 1;
                log(me.animation());
                me.play_and_stay("Lean", 0.0);
                let copy = me.copy();
                log(copy.animation());
            }
            if self.count == 1 && me.animation_ended() {
                self.count = 2;
                // At half the speed.
                log(time() > 3.0 && time() < 3.2);
                log(me.mix(&[("Idle", 0.0), ("Lean", 2.0)], 1.5, 0.2));
                log(me.animation());
            }"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.push(object);
        let id = document.add_script("test", Some(&script(start, update, "")));
        document.attach(&[1], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(4.0);
        let said = test.said();
        let wrong = "Hero: it has no animation \"Fly\", only: Lean, Idle.";
        assert_eq!(
            said,
            [
                "Lean Idle",
                "Idle",
                "true",
                "true",
                wrong,
                "false",
                "true",
                "Lean",
                "Idle",
                "Idle",
                "true",
                "true",
                "Lean"
            ]
        );
    }

    #[test]
    fn a_character_holds_and_lets_go() {
        let (library, mut hero) = pillar("lets-go");
        (hero.name, hero.position) = ("Hero".into(), Vec3::ZERO);
        let sword = Object {
            scale: Vec3::splat(0.2),
            mass: 1.0,
            ..object("Sword", Body::Moving, vec3(0.5, 1.5, 0.0))
        };
        // The script is on something else, so that the copy doesn't run it too.
        let other = object("Other", Body::Fixed, vec3(-9.0, 1.5, 0.0));
        let start = r#"
            let hero = Object::find("Hero").unwrap();
            let me = Object::find("Sword").unwrap();
            log(me.attach(hero, "Tail"));
            log(me.attach(hero, "Spine"));
            log(hero.attach(me, "Spine"));
            log(hero.bone_rotation("Spine").unwrap().length() < 0.1);"#;
        let update = r#"
            let hero = Object::find("Hero").unwrap();
            let me = Object::find("Sword").unwrap();
            if self.count == 0 && time() > 0.5 {
                self.count = 1;
                // It doesn't fall.
                log((me.position() - vec3(0.5, 1.5, 0.0)).length() < 0.01);
                let copy = me.copy();
                copy.set_position(vec3(5.0, 1.5, 0.0));
                hero.play_and_stay("Lean", 0.0);
            }
            if self.count == 1 && time() > 2.0 {
                self.count = 2;
                log(me.position().x < 0.2);
                me.attach_at(hero, "Spine", vec3(0.0, 0.0, 0.0), vec3(0.0, 0.0, 0.0));
            }
            if self.count == 2 && time() > 2.1 {
                self.count = 3;
                log((me.position() - hero.bone("Spine").unwrap()).length() < 0.01);
                me.attach_at(hero, "Spine", vec3(0.0, 0.0, 1.5), vec3(0.0, 0.0, 0.0));
            }
            if self.count == 3 && time() > 2.2 {
                self.count = 4;
                me.detach();
            }"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend([hero, sword, other]);
        let id = document.add_script("test", Some(&script(start, update, "")));
        document.attach(&[3], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(4.0);
        let said = test.said();
        let held = "Sword can't be attached to Hero: it has no bone \"Tail\".";
        let holds =
            "Hero can't be attached to Sword: nothing can be attached to what is attached itself.";
        assert_eq!(
            said,
            [
                held, "false", "true", holds, "false", "true", "true", "true", "true"
            ]
        );
        // Both fell: the copy at once, and the sword when nobody held it any more.
        assert!(test.at(2).y < 0.3, "{}", test.at(2));
        assert!(test.at(4).y < 0.3, "{}", test.at(4));
    }

    #[test]
    fn what_is_held_shares_the_fate_of_who_holds_it() {
        let (library, mut hero) = pillar("fate");
        (hero.name, hero.position) = ("Hero".into(), Vec3::ZERO);
        let sword = object("Sword", Body::Moving, vec3(0.5, 1.5, 0.0));
        let other = object("Other", Body::Fixed, vec3(-9.0, 1.5, 0.0));
        // The twin is gone before its place is used again, and the new one doesn't get the sword.
        let update = r#"
            let sword = Object::find("Sword").unwrap();
            let hero = Object::find("Hero").unwrap();
            self.count += 1;
            if self.count == 1 {
                let twin = hero.copy();
                twin.set_position(vec3(3.0, 0.0, 0.0));
                log(sword.attach_at(twin, "Spine", Vec3::ZERO, Vec3::ZERO));
                twin.remove();
                hero.hide();
            }
            if self.count == 2 {
                let new = hero.copy();
                new.set_position(vec3(50.0, 0.0, 0.0));
            }
            if self.count == 10 {
                log(sword.position().x < 10.0 && sword.is_hidden());
                sword.show();
                sword.attach(hero, "Spine");
            }
            if self.count == 20 {
                log(sword.is_hidden());
                hero.show();
                sword.set_scale(vec3(3.0, 3.0, 3.0));
            }"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend([hero, sword, other]);
        let id = document.add_script("test", Some(&script("", update, "")));
        document.attach(&[3], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(0.25);
        assert!(test.physics.as_ref().unwrap().is_hidden(2));
        test.play(1.0);
        assert!(!test.physics.as_ref().unwrap().is_hidden(2));
        assert_eq!(test.said(), ["true", "true", "false"]);
    }

    #[test]
    fn what_is_held_touches_others_but_not_who_holds_it() {
        let (library, mut hero) = pillar("touches");
        (hero.name, hero.position) = ("Hero".into(), Vec3::ZERO);
        // It is inside both the hero and the crate.
        let sword = Object {
            scale: vec3(2.0, 0.2, 0.2),
            ..object("Sword", Body::Fixed, vec3(0.9, 1.5, 0.0))
        };
        let crate_ = object("Crate", Body::Moving, vec3(1.6, 0.5, 0.0));
        let start = r#"me.attach(Object::find("Hero").unwrap(), "Spine");"#;
        let touched = "if other.name() != \"Ground\" { log(other.name()); }";
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend([hero, sword, crate_]);
        document.objects[3].position.y = 1.5;
        let id = document.add_script("test", Some(&script(start, "", touched)));
        document.attach(&[2], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(2.0);
        assert_eq!(test.said(), ["Crate"]);
        // It stopped nothing: the crate fell through it.
        assert!(test.at(3).y < 0.6, "{}", test.at(3));
    }

    #[test]
    fn a_script_moves_another_object_that_stood_still() {
        let (library, mut door) = pillar("door");
        (door.name, door.animator) = ("Door".into(), None);
        let button = object("Button", Body::None, Vec3::Y);
        let update = "if time() > 0.5 && self.count == 0 {
                self.count = 1;
                log(Object::find(\"Door\").unwrap().play(\"Lean\", 0.0));
            }";
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend([door, button]);
        let id = document.add_script("test", Some(&script("", update, "")));
        document.attach(&[2], id).unwrap();
        let mut test = Test::with(document, &library);
        test.play(0.3);
        let characters = test.game().characters();
        assert!(characters.get(1).is_some() && characters.moved(1).is_none());
        test.game().take_changed();
        test.play(1.0);
        assert!(test.game().characters().moved(1).is_some());
        // It has to be drawn in another way from now on.
        assert!(test.game().take_changed());
        assert_eq!(test.said(), ["true"]);
    }

    #[test]
    fn a_character_that_cannot_stand_still_jumps() {
        let (library, mut object) = pillar("jumps");
        object.position = Vec3::Y * 0.1;
        let mut document = Document::default();
        document.objects.truncate(1);
        let player = document.add_player(vec3(0.0, 0.5, 0.0)).unwrap();
        document.objects[player] = object;
        document.make_player(player).unwrap();
        let text = &mut std::sync::Arc::make_mut(&mut document.scripts[0]).code;
        *text = text.replace(
            "self.animate(me, dt);",
            "self.idle.clear(); self.air = \"Lean\".into(); self.animate(me, dt);",
        );
        assert!(text.contains("self.idle.clear()"));
        let mut test = Test::with(document, &library);
        test.play(1.0);
        test.press(KeyCode::Space, true);
        test.play(1.7);
        let time = test.game().time();
        let characters = test.game().characters();
        assert_eq!(characters.current(player, time).as_deref(), Some("Lean"));
        let bone = |time| characters.bone(player, "Spine", time).unwrap();
        assert!(!bone(time).abs_diff_eq(bone(time - 0.3), 1e-2));
    }

    #[test]
    fn the_player_script_moves_a_character() {
        let (library, mut object) = pillar("walks");
        object.position = Vec3::Y * 0.1;
        let mut document = Document::default();
        document.objects.truncate(1);
        let player = document.add_player(vec3(0.0, 0.5, 0.0)).unwrap();
        document.objects[player] = object;
        document.make_player(player).unwrap();
        assert!(document.is_player(&document.objects[player]) && document.scripts.len() == 1);
        let mut test = Test::with(document, &library);
        test.play(1.0);
        let time = test.game().time();
        let current = test.game().characters().current(player, time);
        assert_eq!(current.as_deref(), Some("Idle"));
        test.press(KeyCode::KeyW, true);
        assert!(test.play(2.0).at(player).z < -1.0);
        assert_eq!(test.said(), Vec::<String>::new());
    }

    #[test]
    fn the_player_goes_up_stairs_and_pushes_boxes() {
        let step = |index: usize| Object {
            scale: vec3(4.0, 0.25 * (index + 1) as f32, 0.5),
            ..object(
                "Step",
                Body::Fixed,
                vec3(0.0, 0.125 * (index + 1) as f32, -2.0 - index as f32 * 0.5),
            )
        };
        let mut objects: Vec<_> = (0..4).map(step).collect();
        objects.push(Object {
            mass: 5.0,
            ..object("Box", Body::Moving, vec3(3.0, 0.5, 0.0))
        });
        let (mut test, player) = with_player(objects);
        test.play(0.5).press(KeyCode::KeyD, true);
        test.play(1.6).press(KeyCode::KeyD, false);
        assert!(test.at(5).x > 3.2, "{}", test.at(5));
        let (mut test, _) = (Test::of(test.document), player);
        test.play(0.5).press(KeyCode::KeyW, true);
        let highest = (30..100).map(|step| test.play(step as f32 / 60.0).at(player).y);
        let highest = highest.fold(0.0, f32::max);
        assert!((1.75..2.1).contains(&highest), "{highest}");
    }

    #[test]
    fn the_camera_follows_and_stays_in_front_of_walls() {
        let wall = Object {
            scale: vec3(8.0, 6.0, 0.5),
            ..object("Wall", Body::Fixed, vec3(0.0, 3.0, 3.0))
        };
        let far = |objects| {
            let (mut test, player) = with_player(objects);
            test.play(1.0);
            assert!(test.game().wants_mouse() && test.game().moves_camera());
            let physics = test.physics.as_ref().unwrap();
            let camera = test.game.as_ref().unwrap().camera(physics, 1.0);
            let head = test.at(player) + Vec3::Y * 0.7;
            (camera.position - head).length()
        };
        assert!((far(vec![]) - 5.0).abs() < 0.05);
        let near = far(vec![wall]);
        assert!((2.0..3.2).contains(&near), "{near}");
    }

    #[test]
    fn the_camera_looks_past_a_shoulder_but_not_into_a_wall() {
        let code = |side: &str| {
            format!(
                "use maximus::*;
script! {{ pub struct Aim {{ }} }}
impl Script for Aim {{
    fn update(&mut self, me: Object, _dt: f32) {{ camera::follow_beside(me, 2.0, 1.0, {side}); }}
}}"
            )
        };
        // How far to the right of the object the camera is, with a wall 0.5 m beside it.
        let aside = |side: &str, wall: bool| {
            let mut document = Document::default();
            document.objects.truncate(1);
            document.objects.push(object("Aim", Body::Fixed, Vec3::Y));
            if wall {
                document.objects.push(Object {
                    scale: vec3(1.0, 6.0, 8.0),
                    ..object("Wall", Body::Fixed, vec3(1.0, 3.0, 0.0))
                });
            }
            let aim = document.add_script("aim", Some(&code(side)));
            document.objects[1].scripts = vec![AttachedScript::new(aim)];
            let mut test = Test::of(document);
            test.play(0.5);
            let physics = test.physics.as_ref().unwrap();
            let camera = test.game.as_ref().unwrap().camera(physics, 0.5);
            let way = camera.position - (test.at(1) + Vec3::Y);
            way.dot(camera.sides()[0])
        };
        assert!((aside("0.8", false) - 0.8).abs() < 0.01);
        assert!((aside("-0.8", true) + 0.8).abs() < 0.01);
        let near = aside("0.8", true);
        assert!((0.05..0.5).contains(&near), "{near}");
        assert_eq!(aside("f32::NAN", false), 0.0);
    }

    #[test]
    fn files_use_each_other_and_survive_the_scene_file() {
        let door = "use maximus::*;
script! { pub struct Door { pub open: bool = false, pub to: Vec3 = Vec3::Y, pub text: String = String::from(\"a\"), } }
impl Script for Door {
    fn update(&mut self, me: Object, _dt: f32) {
        if self.open { log(&self.text); self.open = false; me.set_position(self.to); }
    }
}";
        let button = "use maximus::*;
use crate::door::Door;
script! { pub struct Button { } }
impl Script for Button {
    fn start(&mut self, _me: Object) {
        let door = Object::find(\"Door\").unwrap();
        assert!(door.with(|door: &mut Door| door.open = true).is_some());
        assert!(door.with(|_: &mut Button| ()).is_none());
    }
}";
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.push(object("Door", Body::Fixed, Vec3::Y));
        document
            .objects
            .push(object("Button", Body::Fixed, Vec3::X * 3.0));
        let door = document.add_script("door", Some(door));
        let button = document.add_script("button", Some(button));
        document.attach(&[1], door).unwrap();
        document.attach(&[2], button).unwrap();
        let values = &mut document.objects[1].scripts[0].values;
        values.insert("to".into(), Value::Vector(vec3(1.0, 2.5, 3.0)));
        // Signs that also separate the parts of what is sent.
        values.insert("text".into(), Value::Text("x\u{1}to\u{2}ü \"\\ 5".into()));
        let text = serde_json::to_string(&document).unwrap();
        let read = Document::parse(&text).unwrap();
        assert!(read == document);
        let mut test = Test::of(read);
        test.play(0.1);
        assert_eq!(test.at(1), vec3(1.0, 2.5, 3.0));
        assert_eq!(test.said().len(), 1);
    }

    const WOLF: &str = "use maximus::*;
enemy! { pub struct Wolf { bites: i32 = 0, } }
impl Enemy for Wolf {
    fn body() -> Body { Body::new().speed(4.0).pause(0.5) }
    fn attack(&mut self, me: Object, target: Object) {
        self.bites += 1;
        if self.bites == 1 { log(format!(\"{} bites {}\", me.name(), target.name())); }
        target.hurt(self.body.damage, me);
    }
}";

    /// A floor, someone called Player and a wolf that is 8 m away.
    fn with_wolf(player: &str, more: Vec<Object>) -> (Document, u32) {
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects[0].scale = vec3(100.0, 1.0, 100.0);
        let figure = |name, at| Object {
            scale: vec3(0.6, 1.8, 0.6),
            ..object(name, Body::Moving, at)
        };
        document.objects.push(figure("Player", vec3(0.0, 0.9, 0.0)));
        document.objects.push(figure("Wolf", vec3(0.0, 0.9, -8.0)));
        document.objects.extend(more);
        let script = document.add_script("someone", Some(player));
        document.attach(&[1], script).unwrap();
        let wolf = document.add_script("wolf", Some(WOLF));
        document.attach(&[2], wolf).unwrap();
        (document, wolf)
    }

    /// A player who only does this, at the start of the list of objects, and one object of a kind with
    /// this code, 6 m in front of it. Both stand on the floor.
    fn with_kind(kind: crate::scripts::Start, code: &str, update: &str) -> Document {
        let mut document = Document::default();
        let floor = Object {
            scale: vec3(60.0, 1.0, 60.0),
            ..object("Floor", Body::Fixed, vec3(0.0, -0.5, 0.0))
        };
        document.objects = vec![object("Player", Body::Moving, vec3(0.0, 0.9, 6.0)), floor];
        document.objects[0].scale = vec3(0.6, 1.8, 0.6);
        let player = format!(
            "use maximus::*;
script! {{ pub struct Someone {{ count: i32 = 0, }} }}
impl Script for Someone {{
    fn update(&mut self, me: Object, dt: f32) {{ self.count += 1; {update} }}
    fn hurt(&mut self, _me: Object, damage: f32, by: Object) {{
        log(format!(\"hurt {{damage}} by {{}}\", by.name()));
    }}
}}"
        );
        let script = document.add_script("someone", Some(&player));
        document.attach(&[0], script).unwrap();
        document.add_script("kind", Some(code));
        document.add_kind(kind, Vec3::ZERO).unwrap();
        document
    }

    const AHEAD: &str = "me.walk(vec3(0.0, -1.0, -4.0));";

    #[test]
    fn every_ready_made_object_plays() {
        use crate::scripts::Start;
        for kind in Start::KINDS {
            let document = with_kind(kind, &kind.code("kind"), AHEAD);
            let mut test = Test::of(document);
            test.play(4.0);
            let error = test.game().take_error();
            assert_eq!(error, None, "{kind:?}");
            let shown = test.game().shown().to_owned();
            let objects = &test.game().document().objects;
            let is_gone = objects.get(2).is_some_and(|object| object.hidden);
            match kind {
                Start::Character => assert!(shown.contains("Hello!"), "{shown}"),
                Start::Pickup => assert!(is_gone),
                Start::Trigger | Start::Spawner => assert!(is_gone, "{kind:?} is seen"),
                Start::Door => assert!(test.at(0).z < -3.0, "{}", test.at(0)),
                _ => {}
            }
            if kind == Start::Spawner {
                // The one from the assets, and what came of it.
                let objects = &test.game().document().objects;
                let enemies = objects.iter().filter(|object| object.name == "Enemy");
                assert_eq!(enemies.filter(|object| !object.hidden).count(), 1);
            }
        }
    }

    #[test]
    fn what_is_picked_up_is_counted_and_opens_doors() {
        use crate::scripts::Start;
        let key = "use maximus::*;
pickup! { pub struct Key {} }
impl Pickup for Key {
    fn item() -> Item { Item::new().counts(\"keys\") }
    fn taken(&mut self, _me: Object, by: Object) { log(format!(\"{} has {}\", by.name(), recall::<i32>(\"keys\"))); }
}";
        let gate = "use maximus::*;
door! { pub struct Gate {} }
impl Door for Gate {
    fn leaf() -> Leaf { Leaf::new().needs(\"keys\") }
    fn opened(&mut self, _me: Object) { log(\"opened\"); }
    fn refused(&mut self, _me: Object, who: Object) { log(format!(\"not {}\", who.name())); }
}";
        let mut document = with_kind(Start::Pickup, key, AHEAD);
        let gate = document.add_script("gate", Some(gate));
        let mut door = crate::figures::figure(Start::Door, vec3(0.0, 0.0, -6.0));
        door.scripts.push(AttachedScript::new(gate));
        document.objects.push(door);
        let mut test = Test::of(document.clone());
        test.play(4.0);
        assert_eq!(test.said(), ["Player has 1", "opened"]);
        assert!(test.at(0).z < -8.0, "{}", test.at(0));
        // Without the key, nobody gets through.
        document.objects.remove(2);
        let mut test = Test::of(document);
        test.play(4.0);
        assert_eq!(test.said(), ["not Player"]);
        assert!(test.at(0).z > -6.0, "{}", test.at(0));
    }

    #[test]
    fn a_locked_door_says_so_every_time() {
        use crate::scripts::Start;
        let gate = "use maximus::*;
door! { pub struct Gate {} }
impl Door for Gate {
    fn leaf() -> Leaf { Leaf::new().needs(\"keys\") }
    fn refused(&mut self, _me: Object, _who: Object) { log(\"locked\"); }
}";
        // There, away and there again.
        let walks = "let place = if self.count / 60 == 1 { 20.0 } else { 1.0 };
            me.set_position(vec3(0.0, 0.9, place));";
        let mut test = Test::of(with_kind(Start::Door, gate, walks));
        test.play(3.0);
        assert_eq!(test.said(), ["locked", "locked"]);
    }

    #[test]
    fn a_place_that_works_once_is_over_when_who_was_there_is_gone() {
        use crate::scripts::Start;
        let goal = "use maximus::*;
trigger! { pub struct Goal {} }
impl Trigger for Goal {
    fn zone() -> Zone { Zone::new().once(true) }
    fn entered(&mut self, _me: Object, _who: Object) { log(\"entered\"); }
}";
        // The one inside is taken away. Another one with its name comes later.
        let goes = "if self.count == 1 && me.name() == \"Player\" {
                me.set_position(vec3(0.0, 0.5, 0.0));
            }
            if self.count == 30 && me.name() == \"Player\" { me.remove(); }";
        let mut document = with_kind(Start::Trigger, goal, goes);
        let makes = "self.count += 1;
            if self.count == 90 { spawn(\"Player\", vec3(0.0, 0.5, 0.0)); }";
        let maker = document.add_script("maker", Some(&script("", makes, "")));
        document.attach(&[1], maker).unwrap();
        document.save_reusable(0).unwrap();
        let mut test = Test::of(document);
        test.play(4.0);
        let error = test.game().take_error();
        assert_eq!(error, None);
        assert_eq!(test.said(), ["entered"]);
    }

    #[test]
    fn shots_hit_what_is_in_front_and_not_who_shot() {
        use crate::scripts::Start;
        let shoots = "if self.count == 10 {
                shoot(\"Projectile\", me, me.position(), vec3(0.0, 0.0, -1.0));
                shoot(\"Projectile\", me, me.position(), vec3(0.0, 1.0, 0.0));
            }";
        let target = "use maximus::*;
script! { pub struct Target { shots: i32 = 0, } }
impl Script for Target {
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {
        log(format!(\"{} {damage} {}\", me.name(), by.name()));
    }
}";
        let code = Start::Projectile.code("shot");
        let mut document = with_kind(Start::Projectile, &code, shoots);
        // It is no object of the scene.
        assert_eq!((document.objects.len(), document.reusables.len()), (2, 1));
        let script = document.add_script("target", Some(target));
        document.objects.push(Object {
            scale: vec3(2.0, 2.0, 0.02),
            scripts: vec![AttachedScript::new(script)],
            ..object("Target", Body::Fixed, vec3(0.0, 1.0, -6.0))
        });
        let mut test = Test::of(document);
        test.play(3.0);
        assert_eq!(test.said(), ["Target 20 Player"]);
        let seen = |test: &mut Test| {
            let objects = test.game().document().objects.iter();
            let shots = objects.filter(|object| object.name == "Projectile" && !object.hidden);
            shots.count()
        };
        assert_eq!(seen(&mut test), 1);
        test.play(6.0);
        assert_eq!(seen(&mut test), 0);
    }

    #[test]
    fn a_reusable_object_is_made_again_and_again() {
        let mut document = Document::default();
        let crates = object("Crate", Body::Moving, vec3(0.0, 5.0, 0.0));
        document.objects = vec![crates];
        let noisy = "use maximus::*;
script! { pub struct Noisy { pub word: String = \"?\".to_string(), } }
impl Script for Noisy {
    fn start(&mut self, me: Object) { log(format!(\"{} {}\", self.word, me.name())); }
}";
        let noisy = document.add_script("noisy", Some(noisy));
        let mut given = AttachedScript::new(noisy);
        given
            .values
            .insert("word".into(), Value::Text("new".into()));
        document.objects[0].scripts.push(given);
        document.save_reusable(0).unwrap();
        document.objects[0].name = "First".into();
        let rules = "use maximus::*;
game! { pub struct Rules { all: i32 = 0, } }
impl Game for Rules {
    fn start(&mut self) {
        for side in 0..3 { spawn(\"Crate\", vec3(side as f32 * 3.0, 8.0, 5.0)); }
        // What they are made from is nowhere.
        log(format!(\"{} {:?}\", Object::find_all(\"Crate\").len(), spawn(\"Barrel\", Vec3::ZERO)));
    }
}";
        document.add_script("rules", Some(rules));
        let mut test = Test::of(document);
        test.play(1.0);
        let said = test.said();
        assert!(said.contains(&"3 None".to_string()), "{said:?}");
        assert!(said.iter().any(|line| line.contains("Barrel")), "{said:?}");
        let new = said.iter().filter(|line| *line == "new Crate").count();
        assert_eq!(
            (new, said.contains(&"new First".to_string())),
            (3, true),
            "{said:?}"
        );
        let seen = test
            .game()
            .document()
            .objects
            .iter()
            .filter(|object| !object.hidden);
        assert_eq!(seen.count(), 4);
        // They fall like the first one.
        assert!(
            test.at(2).y < 8.0 && test.at(3).x == 3.0,
            "{} {}",
            test.at(2),
            test.at(3)
        );
    }

    #[test]
    fn scripts_save_games_and_go_on_with_them() {
        let code = "use maximus::*;
game! { pub struct Rules { steps: i32 = 0, } }
impl Game for Rules {
    fn update(&mut self, _dt: f32) {
        self.steps += 1;
        if self.steps > 1 { return; }
        match (scene_name().as_str(), recall::<i32>(\"coins\")) {
            (\"One\", 0) if saved_games().is_empty() => {
                log(format!(\"{} {}\", load_game(\"a\"), save_game(\"\")));
                remember(\"coins\", 3);
                remember(\"place\", vec3(1.0, 2.0, 3.0));
                next_scene();
            }
            (\"Two\", 3) if !knows(\"again\") => {
                log(format!(\"{} {}\", save_game(\"a\"), save_game(\"b b\")));
                keep(\"record\", kept::<i32>(\"record\").max(7));
                remember(\"coins\", 5);
                forget(\"place\");
                log(knows(\"place\"));
                let all = saved_games();
                log(format!(\"{} {} {} {}\", all.len(), all[0].name, all[1].scene, all[1].recall::<i32>(\"coins\")));
                new_game();
            }
            (\"One\", 0) => {
                log(format!(\"new {} {}\", knows(\"coins\"), kept::<i32>(\"record\")));
                delete_game(\"b b\");
                remember(\"lost\", true);
                load_game(\"a\");
            }
            _ => {}
        }
    }
}";
        let code = code.replace(
            "            _ => {}\n",
            "            _ => {}\n        }\n        if kept::<i32>(\"turn\") == 1 {\n            \
             log(format!(\"{} {:?} {}\", recall::<i32>(\"coins\"), recall::<Vec3>(\"place\"), knows(\"lost\")));\n",
        );
        let code = code.replace(
            "load_game(\"a\");\n",
            "keep(\"turn\", 1);\n load_game(\"a\");\n",
        );
        let code = code.replace("if !knows(\"again\")", "if kept::<i32>(\"turn\") == 0");
        let mut document = Document::default();
        document.add_script("rules", Some(&code));
        let mut stage = Stage {
            scenes: ["One", "Two"].map(String::from).into(),
            ..Stage::default()
        };
        let saves = stage.saves.clone();
        let library = Library::new();
        let mut all = Vec::new();
        for _ in 0..10 {
            let mut test = Test::on(document.clone(), &library, stage.clone());
            test.play(0.2);
            all.extend(test.said());
            let Some((place, memories)) = test.game().goes_to() else {
                break;
            };
            (stage.place, stage.memories) = (place, memories);
        }
        let right = [
            "A saved game needs a name.",
            "false false",
            "true true",
            "false",
            "2 b b Two 3",
            "new false 7",
            // Once right after loading, and once in the scene.
            "3 Vec3 { x: 1.0, y: 2.0, z: 3.0 } false",
            "3 Vec3 { x: 1.0, y: 2.0, z: 3.0 } false",
        ];
        assert_eq!(all, right);
        assert_eq!(saves.get().games().len(), 1);

        // A scene can have another name by now.
        stage.scenes = ["One", "Three"].map(String::from).into();
        stage.place = 0;
        stage.memories = Memories::new();
        let mut test = Test::on(document.clone(), &library, stage.clone());
        test.play(0.2);
        let said = test.said().join("\n");
        assert!(said.contains("the scene Two, which is gone"), "{said}");
        assert!(test.game().goes_to().is_none());
        stage.numbers = ["One", "Two"].map(number_of_scene).into();
        let mut test = Test::on(document, &library, stage);
        test.play(0.2);
        assert_eq!(test.game().goes_to().unwrap().0, 1);
    }

    #[test]
    fn objects_remember_what_happened_to_them() {
        let code = "use maximus::*;
script! { pub struct Thing { at: f32 = 0.0, } }
impl Script for Thing {
    fn start(&mut self, me: Object) {
        log(format!(\"{} {}\", me.position().x, me.recall::<i32>(\"hits\")));
        me.set_position(me.position() + Vec3::Y);
    }
    fn update(&mut self, me: Object, dt: f32) {
        self.at += dt;
        if self.at < 0.1 { return; }
        self.at = -99.0;
        me.remember(\"hits\", me.recall::<i32>(\"hits\") + 1);
        if me.position().x == 3.0 { me.remove_for_good(); }
        if me.position().x == 6.0 { me.copy().remove_for_good(); load_scene(\"One\"); }
    }
}";
        let mut document = Document::default();
        document.objects.truncate(1);
        document.add_script("thing", Some(code));
        for x in [0.0, 3.0, 6.0] {
            let mut one = object("Thing", Body::None, Vec3::X * x);
            one.scripts = vec![crate::scripts::AttachedScript {
                script: document.scripts[0].id,
                values: Default::default(),
            }];
            document.objects.push(one);
        }
        let mut stage = Stage {
            scenes: vec!["One".into()],
            ..Stage::default()
        };
        let library = Library::new();
        let mut test = Test::on(document.clone(), &library, stage.clone());
        test.play(0.3);
        assert_eq!(test.said(), ["0 0", "3 0", "6 0"]);
        stage.memories = test.game().goes_to().unwrap().1;
        // The next version of the game has another name for the scene, and more in it.
        stage.scenes = vec!["Cellar".into()];
        stage.numbers = vec![number_of_scene("One")];
        document
            .objects
            .insert(1, object("New", Body::None, Vec3::ZERO));
        let mut test = Test::on(document, &library, stage);
        test.play(0.05);
        assert_eq!(test.said(), ["0 1", "6 1"]);
    }

    #[test]
    fn scripts_go_to_other_scenes_and_remember() {
        let code = "use maximus::*;
game! { pub struct Rules { all: i32 = 0, } }
impl Game for Rules {
    fn start(&mut self) {
        log(format!(\"{} {} {} {:?}\", scene_name(), recall::<i32>(\"coins\"), knows(\"won\"), recall::<String>(\"said\")));
        if scene_name() == \"End\" { return; }
        count(\"coins\", 2);
        remember(\"said\", \"ä b\".to_string());
        if scene_name() == \"One\" { next_scene(); } else { load_scene(\"Nowhere\"); load_scene(\"End\"); }
    }
}";
        let mut document = Document::default();
        document.add_script("rules", Some(code));
        let scenes: Vec<String> = ["One", "Two", "End"].map(String::from).into();
        let mut stage = Stage {
            scenes,
            ..Stage::default()
        };
        let library = Library::new();
        let mut all = Vec::new();
        loop {
            let mut test = Test::on(document.clone(), &library, stage.clone());
            test.play(0.5);
            all.extend(test.said());
            let Some((place, memories)) = test.game().goes_to() else {
                break;
            };
            assert!(test.game().has_ended());
            stage.place = place;
            stage.memories = memories;
        }
        let right = [
            "One 0 false \"\"",
            "Two 2 false \"ä b\"",
            "There is no scene called Nowhere. There is: One, Two, End.",
            "End 4 false \"ä b\"",
        ];
        assert_eq!(all, right);
    }

    #[test]
    fn enemies_see_chase_attack_and_die() {
        let someone = "use maximus::*;
script! { pub struct Someone { hits: i32 = 0, } }
impl Script for Someone {
    fn hurt(&mut self, me: Object, damage: f32, by: Object) {
        self.hits += 1;
        if self.hits == 3 { by.hurt(1000.0, me); by.hurt(1000.0, me); }
        show(format!(\"{} {damage}\", self.hits));
    }
}";
        let rules = "use maximus::*;
game! { pub struct Rules { all: i32 = 0, } }
impl Game for Rules {
    fn start(&mut self) { log(\"start\"); }
    fn died(&mut self, who: Object) { self.all += 1; log(format!(\"{} {}\", who.name(), self.all)); }
}";
        let (mut document, _) = with_wolf(someone, Vec::new());
        document.add_script("rules", Some(rules));
        let mut test = Test::of(document.clone());
        test.play(1.0);
        let z = test.at(2).z;
        assert!(z > -6.0 && z < -2.0, "{z}");
        test.play(5.0);
        assert_eq!(test.said(), ["start", "Wolf bites Player", "Wolf 1"]);
        assert_eq!(test.game().shown(), "3 10");
        assert!(test.game().document().objects[2].hidden);

        // A wall is in the way.
        let wall = Object {
            scale: vec3(6.0, 4.0, 0.5),
            ..object("Wall", Body::Fixed, vec3(0.0, 2.0, -4.0))
        };
        document.objects.push(wall);
        let mut test = Test::of(document.clone());
        test.play(2.0);
        assert!((test.at(2).z + 8.0).abs() < 0.1, "{}", test.at(2));

        // Nor can it look past another one that stands in front of the wall.
        let mut another = document.clone();
        another.objects.push(another.objects[2].clone());
        another.objects[4].position.z = -6.0;
        let mut test = Test::of(another);
        test.play(2.0);
        assert!((test.at(2).z + 8.0).abs() < 0.1, "{}", test.at(2));

        // One that flies stays up, also when it sees nobody.
        let mut flying = document.clone();
        flying.objects[2].position.y = 4.0;
        flying.objects[3].scale.y = 20.0;
        let values = &mut flying.objects[2].scripts[0].values;
        values.insert("flies".into(), Value::Yes(true));
        let mut test = Test::of(flying);
        test.play(2.0);
        assert!((test.at(2).y - 4.0).abs() < 0.01, "{}", test.at(2));

        // One that stands falls when the floor is gone.
        let mut falling = document.clone();
        falling.objects.push(Object {
            scale: vec3(3.0, 0.5, 3.0),
            ..object("Lift", Body::Fixed, vec3(0.0, 2.75, -8.0))
        });
        falling.objects[2].position.y = 3.9;
        falling.objects[3].scale.y = 20.0;
        let lifts = "use maximus::*;
game! { pub struct Lifts { next: Timer = Timer::new(), } }
impl Game for Lifts {
    fn update(&mut self, dt: f32) {
        if self.next.every(1.0, dt) { if let Some(lift) = Object::find(\"Lift\") { lift.remove(); } }
    }
}";
        falling.script_mut(3).unwrap().code = lifts.into();
        let mut test = Test::of(falling);
        assert!(test.play(0.9).at(2).y > 3.8, "{}", test.at(2));
        assert!(test.play(3.0).at(2).y < 1.0, "{}", test.at(2));

        // One that is hidden waits, and its copies don't.
        document.objects.pop();
        document.objects[2].hidden = true;
        let rules = rules.replace("log(\"start\")", "spawn(\"Wolf\", vec3(0.0, 1.0, -6.0))");
        document.script_mut(3).unwrap().code = rules;
        let mut test = Test::of(document);
        test.play(1.0);
        assert!((test.at(2).z + 8.0).abs() < 0.1, "{}", test.at(2));
        assert!(test.at(3).z > -4.0, "{}", test.at(3));
    }

    #[test]
    fn rules_run_without_any_object() {
        let rules = "use maximus::*;
game! { pub struct Rules { next: Timer = Timer::new(), all: i32 = 0, } }
impl Game for Rules {
    fn update(&mut self, dt: f32) {
        if self.next.every(0.5, dt) { self.all += 1; show(self.all); }
    }
}";
        let mut document = Document::default();
        let id = document.add_script("rules", Some(rules));
        assert!(document.has_running_scripts());
        let mut test = Test::of(document.clone());
        assert_eq!(test.play(2.2).game().shown(), "4");
        // On an object they would count twice.
        assert!(document.attach(&[0], id).is_err());
        document.objects[0].scripts.push(AttachedScript {
            script: id,
            values: Default::default(),
        });
        let mut test = Test::of(document);
        assert_eq!(test.play(2.2).game().shown(), "4");
        assert!(test.said()[0].contains("run by themselves"));
    }

    #[test]
    fn objects_find_those_around_them() {
        let start = "if me.name() == \"A\" {
            let names = |far| me.nearby(far).iter().map(|one| one.name()).collect::<Vec<_>>().join(\" \");
            log(names(3.0)); log(names(1e9)); log(names(-1.0)); log(Object::all_with::<Test>().len());
        }";
        let at = |name, x| object(name, Body::Fixed, vec3(x, 5.0, 0.0));
        let mut all = vec![at("A", 0.0), at("C", 2.5), at("B", -1.5), at("D", 90.0)];
        all.push(Object {
            hidden: true,
            ..at("E", 1.0)
        });
        let mut document = Test::new(all, &script(start, "", "")).document;
        document.attach(&[2, 3, 4, 5], 1).unwrap();
        let mut test = Test::of(document);
        test.play(0.1);
        assert_eq!(test.said(), ["B C", "B C D", "", "5"]);
    }

    #[test]
    fn enemies_go_around_walls_and_through_doors_that_open() {
        let someone = "use maximus::*;
script! { pub struct Someone { hits: i32 = 0, } }
impl Script for Someone {
    fn update(&mut self, _me: Object, _dt: f32) {
        if time() > 6.0 { if let Some(gate) = Object::find(\"Gate\") { gate.set_position(vec3(0.0, 9.0, -4.0)); } }
    }
    fn hurt(&mut self, _me: Object, _damage: f32, _by: Object) { self.hits += 1; show(self.hits); }
}";
        let wall = |name, at, size| Object {
            scale: size,
            ..object(name, Body::Fixed, at)
        };
        // It sees the player over the wall, because its eyes are higher.
        let low = wall("Wall", vec3(0.0, 0.4, -4.0), vec3(10.0, 0.8, 0.5));
        let (document, _) = with_wolf(someone, vec![low]);
        let mut test = Test::of(document);
        test.play(1.5);
        assert!(test.at(2).x.abs() > 1.0, "{}", test.at(2));
        test.play(6.0);
        assert!(test.game().shown().parse::<i32>().unwrap_or(0) > 0);

        // Nobody gets through a closed room until its gate goes up.
        let size = vec3(8.0, 0.8, 0.5);
        let room = vec![
            wall("Back", vec3(0.0, 0.4, 4.0), size),
            wall("Left", vec3(-4.0, 0.4, 0.0), vec3(0.5, 0.8, 8.0)),
            wall("Right", vec3(4.0, 0.4, 0.0), vec3(0.5, 0.8, 8.0)),
            wall("Gate", vec3(0.0, 0.4, -4.0), size),
        ];
        let (document, _) = with_wolf(someone, room);
        let mut test = Test::of(document);
        test.play(5.9);
        assert_eq!(test.game().shown(), "");
        assert!(test.at(2).z < -4.0, "{}", test.at(2));
        test.play(10.0);
        assert_eq!(test.game().take_error(), None);
        assert!(test.game().shown().parse::<i32>().unwrap_or(0) > 0);
    }

    #[test]
    fn many_enemies_stay_apart_and_are_quick() {
        let (mut document, wolf) = with_wolf("use maximus::*;", Vec::new());
        document.objects[1].scripts.clear();
        for index in 0..80 {
            let at = vec3(
                (index % 20) as f32 * 0.7 - 7.0,
                0.9,
                -6.0 - (index / 20) as f32 * 0.7,
            );
            let mut wolf = document.objects[2].clone();
            wolf.position = at;
            document.objects.push(wolf);
        }
        document.attach(&(3..83).collect::<Vec<_>>(), wolf).unwrap();
        // It would stop with an error if each of them asked all others.
        let mut test = Test::of(document);
        test.play(1.0);
        assert_eq!(test.game().take_error(), None);
        let places: Vec<_> = (2..83).map(|index| test.at(index)).collect();
        for (index, a) in places.iter().enumerate() {
            for b in &places[..index] {
                assert!(a.distance(*b) > 0.4, "{a} {b}");
            }
        }
    }

    #[test]
    fn scripts_let_things_explode_and_see_what_broke() {
        let code = r#"use maximus::*;
script! { pub struct Bomb { time: f32 = 0.0 } }
impl Script for Bomb {
    fn update(&mut self, _me: Object, dt: f32) {
        let (near, far) = (Object::find("Near").unwrap(), Object::find("Far").unwrap());
        let barrel = Object::find("Barrel").unwrap();
        show(&format!("{} {} {}", near.is_broken(), far.is_broken(), barrel.is_broken()));
        let before = self.time;
        self.time += dt;
        if before < 0.3 && self.time >= 0.3 {
            explosion(vec3(0.0, 0.5, 0.0), 3.0);
            explosion(Vec3::X * f32::NAN, 3.0);
        }
        if before < 0.6 && self.time >= 0.6 && (!barrel.explode() || barrel.explode() || near.explode()) {
            panic!("it explodes once");
        }
    }
}"#;
        let wall = |name: &str, x: f32| Object {
            name: name.into(),
            position: vec3(x, 1.0, -1.0),
            scale: vec3(2.0, 2.0, 0.2),
            breaks: Some(crate::fracture::Breaks::default()),
            ..Object::new(Shape::Cube)
        };
        let barrel = Object {
            name: "Barrel".into(),
            position: vec3(-20.0, 0.5, 0.0),
            explodes: 2.0,
            ..Object::new(Shape::Cube)
        };
        let bomb = Object::new(Shape::Cube);
        let objects = vec![bomb, wall("Near", 0.0), wall("Far", 20.0), barrel];
        let mut test = Test::new(objects, code);
        test.play(0.2);
        assert_eq!(test.game().shown(), "false false false");
        test.play(0.5);
        assert_eq!(test.game().shown(), "true false false");
        test.play(1.0);
        assert_eq!(test.game().take_error(), None);
        assert_eq!(test.game().shown(), "true false true");
    }

    #[test]
    fn explosions_and_rubble_hurt_and_scripts_are_told_what_broke() {
        let code = r#"use maximus::*;
script! { pub struct Who { time: f32 = 0.0, health: f32 = 100.0 } }
impl Script for Who {
    fn update(&mut self, me: Object, dt: f32) {
        if me.name() == "Walker" { me.walk(Vec3::ZERO); }
        let before = self.time;
        self.time += dt;
        if me.name() == "Near" && before < 0.3 && self.time >= 0.3 {
            explosion_by(me, vec3(0.0, 0.5, 0.0), 4.0, 50.0);
        }
        if me.name() == "Barrel" && before < 0.3 && self.time >= 0.3 { me.explode(); }
    }
    fn hurt(&mut self, me: Object, damage: f32, _by: Object) {
        self.health -= damage;
        log(format!("{} {}", me.name(), if damage < 50.0 { "a bit" } else { "much" }));
    }
    fn broke(&mut self, me: Object) { log(format!("{} broke {}", me.name(), me.standing())); }
}"#;
        let named = |name: &str, position: Vec3| Object {
            name: name.into(),
            position,
            ..Object::new(Shape::Cube)
        };
        let breaks = Some(crate::fracture::Breaks::default());
        let near = Object {
            scale: vec3(0.5, 1.0, 0.2),
            breaks,
            ..named("Near", vec3(0.0, 0.5, -0.8))
        };
        let slab = Object {
            body: Body::Moving,
            mass: 400.0,
            scale: vec3(1.5, 0.3, 1.5),
            breaks,
            ..named("Slab", vec3(20.0, 9.0, 0.0))
        };
        let objects = vec![
            near,
            named("Open", vec3(2.0, 0.6, 0.0)),
            named("Wall", vec3(-1.2, 0.5, 0.0)),
            named("Hidden", vec3(-2.6, 0.5, 0.0)),
            slab,
            named("Walker", vec3(20.0, 1.0, 0.0)),
        ];
        let mut document = Document::default();
        document.objects.truncate(1);
        document.objects.extend(objects);
        let id = document.add_script("test", Some(code));
        document.objects.extend([
            Object {
                explodes: 4.0,
                ..named("Barrel", vec3(40.0, 0.5, 0.0))
            },
            named("Beside", vec3(42.0, 0.6, 0.0)),
        ]);
        document.attach(&[1, 2, 4, 6, 7, 8], id).unwrap();
        let mut test = Test::of(document);
        test.play(3.0);
        assert_eq!(test.game().take_error(), None);
        let said: Vec<_> = (test.game().take_said().into_iter())
            .map(|(_, text)| text)
            .collect();
        let has = |text: &str| said.iter().any(|one| one == text);
        assert!(has("Open a bit") && has("Walker much"), "{said:?}");
        assert!(has("Beside a bit") && has("Barrel broke 0"), "{said:?}");
        assert!(
            said.iter().any(|one| one.starts_with("Near broke ")),
            "{said:?}"
        );
        assert!(
            !said.iter().any(|one| one.starts_with("Hidden")),
            "{said:?}"
        );
    }

    #[test]
    fn the_arena_can_be_played() {
        let text = include_str!("../docs/arena.json");
        let mut document = Document::parse(text).unwrap();
        document.check_scripts().unwrap();
        let mut test = Test::of(document);
        test.play(1.0);
        assert_eq!(test.game().shown(), "Wave 1   Points: 0   Health: 100");
        // Two shots for each of the enemies.
        for shot in 1..20 {
            test.press(KeyCode::KeyE, true);
            test.play(1.0 + shot as f32 * 0.5);
            test.press(KeyCode::KeyE, false);
        }
        assert!(
            !test.game().shown().contains("Points: 0"),
            "{}",
            test.game().shown()
        );
        // Then nobody defends the player, who loses at some point.
        test.play(60.0);
        assert_eq!(test.game().take_error(), None);
        assert!(test.game().restarts(), "{}", test.game().shown());
    }

    #[test]
    fn scripts_change_synths_and_music() {
        let code = r#"use maximus::*;
script! {
    pub struct Chase {
        music: Sound = sound(""),
    }
}
impl Script for Chase {
    fn start(&mut self, _me: Object) {
        self.music = sound("Chase").section("fight").section("Calmer");
        self.music.hit("BOOM").hit("Bang");
        sound("Coin").hit("Coin").set("Coin", 1.0);
    }
    fn update(&mut self, _me: Object, _dt: f32) {
        log(format!("{} {} {}", self.music.is_in("Fight"), self.music.is_in("Calm"), self.music.beat()));
    }
}
"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        let mut synth = Cue::first_synth();
        let trigger = crate::synth::SynthKind::Trigger {
            name: "Coin".into(),
        };
        synth.add(CueKind::Synth(trigger), [0.0; 2]);
        let mut music = crate::music::Music::default();
        music.sections[0].name = "Calm".into();
        let fight = music.add_section().unwrap();
        music.sections[1].name = "Fight".into();
        music.add_hit("Boom", 7);
        for (id, name, cue, music) in [
            (7, "Coin", Some(synth), None),
            (8, "Chase", None, Some(music)),
        ] {
            let mut sound = SoundAsset::of_cue(name.into(), Cue::default(), None);
            (sound.id, sound.cue, sound.music) = (id, cue, music);
            document.sounds.push(Arc::new(sound));
        }
        let id = document.add_script("test", Some(code));
        document.attach(&[0], id).unwrap();
        let mut test = Test::of(document);
        test.play(0.1);
        let expected = [
            SoundOrder::Play(1, 8, At::Everywhere),
            SoundOrder::Set(1, word(SECTION), CueValue::Word(word("Fight"))),
            SoundOrder::Hit(1, hit_word("Boom")),
            SoundOrder::Play(2, 7, At::Everywhere),
            SoundOrder::Hit(2, hit_word("Coin")),
        ];
        assert_eq!(test.game().take_sound_orders(), expected);
        let said = test.said();
        for wrong in [
            "no section called Calmer",
            "no short hit called Bang",
            "no parameter called Coin",
        ] {
            assert!(said.iter().any(|text| text.contains(wrong)), "{said:?}");
        }
        assert!(said.iter().any(|text| text == "false false 0"), "{said:?}");
        let place = crate::music_player::Place {
            beat: 8.5,
            section: fight,
            start: 8.0,
            bars: 2,
            next: None,
        };
        test.game().hear(&[(1, true)], vec![(1, 8, place)]);
        test.play(0.2);
        let said = test.said();
        assert!(said.iter().any(|text| text == "true false 8.5"), "{said:?}");
    }

    #[test]
    fn scripts_play_change_and_stop_sounds() {
        let code = r#"use maximus::*;
script! {
    pub struct Horn {
        music: Sound = sound(""),
    }
}
impl Script for Horn {
    fn start(&mut self, me: Object) {
        self.music = sound("Hum").repeat().volume(0.5);
        me.sound("Hum").pitch(2.0);
        sound_at("Hum", vec3(1.0, 2.0, 3.0));
        sound("Hmu").volume(3.0);
        me.start_sound();
        group("Music").volume(0.5);
        group("Musik").volume(0.5);
        let steps = sound("Steps").set("ground", "GRASS").set("Speed", 2.5);
        steps.set("Ground", "Lava").set("Moon", 1.0);
    }
    fn update(&mut self, me: Object, _dt: f32) {
        if time() > 0.5 {
            self.music.fade_out(2.0);
            me.stop_sound();
        }
        show(format!("{} {}", self.music.is_playing(), me.own_sound().is_playing()));
    }
}
"#;
        let mut document = Document::default();
        document.objects.truncate(1);
        let mut horn = Object::new(Shape::Sound);
        let own = horn.sound.as_mut().unwrap();
        (own.starts, own.sound) = (false, Some(7));
        document.objects.push(horn);
        let mut hum = SoundAsset::of_file("Hum".into(), "hum.ogg".into(), None);
        hum.id = 7;
        document.sounds.push(Arc::new(hum));

        let parameter = |name: &str, choices: &[&str]| CueKind::Parameter {
            name: name.into(),
            choices: choices.iter().map(|name| name.to_string()).collect(),
            value: 0.0,
            limits: None,
        };
        let mut cue = Cue::of_sounds(&[7]);
        cue.add(parameter("Ground", &["Stone", "Grass"]), [0.0; 2]);
        cue.add(parameter("Speed", &[]), [0.0; 2]);
        let mut steps = SoundAsset::of_cue("Steps".into(), cue, None);
        steps.id = 8;
        document.sounds.push(Arc::new(steps));
        let id = document.add_script("test", Some(code));
        document.attach(&[1], id).unwrap();
        let mut test = Test::of(document);
        test.play(0.1);
        let own = OWN + 1;
        let orders = test.game().take_sound_orders();
        let expected = [
            SoundOrder::Play(1, 7, At::Everywhere),
            SoundOrder::Repeat(1, true),
            SoundOrder::Fade(1, 0.5, 0.0),
            SoundOrder::Play(2, 7, At::Object(1)),
            SoundOrder::Pitch(2, 2.0),
            SoundOrder::Play(3, 7, At::Place(vec3(1.0, 2.0, 3.0))),
            SoundOrder::Start(own),
            SoundOrder::Group(1, 0.5, 0.0),
            SoundOrder::Play(4, 8, At::Everywhere),
            SoundOrder::Set(4, word("Ground"), CueValue::Word(word("Grass"))),
            SoundOrder::Set(4, word("Speed"), CueValue::Number(2.5)),
        ];
        assert_eq!(orders, expected);
        let said = test.said();
        for wrong in [
            "Ground of the sound Steps can't be Lava",
            "no parameter called Moon",
        ] {
            assert!(said.iter().any(|text| text.contains(wrong)), "{said:?}");
        }
        assert!(
            said.iter().any(|text| text.contains("no sound called Hmu")),
            "{said:?}"
        );
        assert!(
            said.iter()
                .any(|text| text.contains("no group called Musik"))
        );
        assert_eq!(test.game().shown(), "true true");
        test.game().hear(&[(1, false)], Vec::new());
        test.play(0.2);
        assert_eq!(test.game().shown(), "false true");
        test.play(0.6);
        let orders = test.game().take_sound_orders();
        assert!(orders.contains(&SoundOrder::Stop(1, 2.0)));
        assert!(
            orders
                .iter()
                .any(|order| matches!(order, SoundOrder::Stop(sound, _) if *sound == own))
        );
    }

    #[test]
    fn nobody_gets_stuck_on_a_level_floor() {
        // In some places the normal of the floor is rounded to a bit less than 1.
        let mut people = Vec::new();
        for place in 0..56 {
            let (row, lane) = (place / 14, place % 14);
            let x = 9.0 + lane as f32 * 0.13 + row as f32 * 40.0;
            let at = vec3(x, 0.0, -39.0 + lane as f32 * 1.03);
            people.push(crate::figures::person("Walker", [1.0; 3], at));
        }
        let count = people.len();
        people.extend((0..4).map(|row| Object {
            scale: vec3(16.0, 0.4, 16.0),
            ..object(
                "Floor",
                Body::Fixed,
                vec3(16.0 + row as f32 * 40.0, -0.2, -32.0),
            )
        }));
        let update = "me.walk(vec3(0.0, -2.0, 0.0)); me.walk(vec3(6.0, -2.0 - 20.0 * dt, 0.0));";
        let mut document = Document::default();
        document.objects = people.clone();
        let id = document.add_script("test", Some(&script("", update, "")));
        document
            .attach(&(0..count).collect::<Vec<_>>(), id)
            .unwrap();
        let mut test = Test::of(document);
        test.play(2.0);
        for (index, person) in people[..count].iter().enumerate() {
            let way = test.at(index).x - person.position.x;
            assert!(way > 11.8, "{}: {way}", person.position);
        }
    }

    #[test]
    fn what_is_gone_makes_room_for_new_objects() {
        // One each step, far more than there can be at once.
        let update = "self.count += 1;
            if self.count == 1 { me.copy(); let old = me.copy(); old.remove(); remember(\"old\", format!(\"{old:?}\")); return; }
            let new = me.copy();
            if self.count == 2 { log(format!(\"{new:?}\") == recall::<String>(\"old\")); }
            new.remove();
            if self.count == 900 { log(new.exists()); log(Object::find_all(\"One\").len()); }";
        let update = format!("if me.position().x == 0.0 {{ {update} }}");
        let one = object("One", Body::None, vec3(0.0, 5.0, 0.0));
        let start =
            "if Object::find_all(\"One\").len() > 1 { me.set_position(vec3(3.0, 5.0, 0.0)); }";
        let mut test = Test::new(vec![one], &script(start, &update, ""));
        test.play(20.0);
        assert_eq!(test.game().take_error(), None);
        assert_eq!(test.said(), ["false", "false", "2"]);
        // Nor does it come back later.
        let update = "self.count += 1;
            if self.count == 1 { let old = me.copy(); old.remove(); remember(\"old\", format!(\"{old:?}\")); }
            if self.count == 20 { for one in Object::find_all(\"One\") { log(format!(\"{one:?}\") == recall::<String>(\"old\")); } }";
        let one = object("One", Body::None, vec3(0.0, 5.0, 0.0));
        let mut test = Test::new(vec![one], &script("", update, ""));
        test.play(1.0);
        assert_eq!(test.said(), ["false"]);
        assert!(test.game().document().objects.len() < 6);
    }

    /// Walks from light to light and shoots at what is close, instead of the keys.
    const PILOT: &str = "use crate::blaster::Blaster;
use maximus::*;
script! { pub struct Pilot { goal: i32 = 1, fall: f32 = 0.0, wait: f32 = 0.0, stuck: f32 = 0.0, last: Vec3 = Vec3::ZERO, } }
impl Script for Pilot {
    fn update(&mut self, me: Object, dt: f32) {
        let at = me.position();
        self.wait -= dt;
        for other in me.nearby(10.0) {
            let name = other.name();
            let is_enemy = [\"Grunt\", \"Drone\", \"Warden\"].iter().any(|kind| name.contains(kind)) && name != \"Drone Bolt\";
            let way = other.position() - at;
            if self.wait <= 0.0 && is_enemy && ray(at, way, 10.0, Some(me)).is_some_and(|hit| hit.object == other) {
                self.wait = 0.2;
                shoot(\"Bolt\", me, at, way);
            }
        }
        let Some(goal) = Object::find(&format!(\"Guide {}\", self.goal)) else { return };
        let to = (goal.position() - at).with_y(0.0);
        if to.length() < 0.15 { self.goal += 1; }
        // Goes around what is in the way.
        self.stuck = if at.distance(self.last) < 0.02 { self.stuck + dt } else { (self.stuck - dt * 0.5).max(0.0) };
        self.last = at;
        let mut way = to.normalize() * 6.0;
        if self.stuck > 0.3 { way = vec3(-way.z, 0.0, way.x) * if time() % 4.0 < 2.0 { 1.0 } else { -1.0 }; }
        self.fall -= 20.0 * dt;
        if me.walk(way.with_y(self.fall)) { self.fall = -2.0; }
    }
}
";

    /// A game of six levels and an ending, played by somebody who only walks and shoots.
    fn play_outposts(levels: usize) {
        let first = Document::parse(include_str!("../docs/outposts.json")).unwrap();
        // Nothing in it is no number, so opening it changes nothing.
        assert!(first == first.clone());
        let mut scenes = vec![first];
        let others = std::mem::take(&mut scenes[0].others);
        scenes.extend(others);
        let names: Vec<_> = scenes.iter().map(|scene| scene.name.clone()).collect();
        assert_eq!(names.len(), 7);
        let pilot = scenes[0].add_script("pilot", Some(PILOT));
        let first = scenes[0].clone();
        for scene in &mut scenes {
            scene.take_shared(&first);
            scene.check_scripts().unwrap();
            let player = scene.objects.iter_mut().find(|one| one.name == "Player");
            player.unwrap().scripts[1].script = pilot;
            for own in &mut scene
                .objects
                .iter_mut()
                .find(|one| one.name == "Player")
                .unwrap()
                .scripts
            {
                own.values.insert("health".into(), Value::Number(5000.0));
            }
        }
        let (mut place, mut memories) = (0, Memories::default());
        let mut passed = vec![];
        while passed.len() < levels {
            let stage = Stage {
                scenes: names.clone(),
                place,
                memories,
                numbers: Vec::new(),
                saves: Default::default(),
            };
            let mut test = Test::on(scenes[place].clone(), &Library::new(), stage);
            let went_on = (1..240).find_map(|second| {
                test.play(second as f32);
                assert_eq!(test.game().take_error(), None);
                assert!(!test.game().restarts(), "{} after {second} s", names[place]);
                test.game().goes_to().map(|next| (second, next))
            });
            let Some((seconds, next)) = went_on else {
                let index = test
                    .document
                    .objects
                    .iter()
                    .position(|one| one.name == "Player");
                panic!(
                    "stuck in {} at {}: {}",
                    names[place],
                    test.at(index.unwrap()),
                    test.game().shown()
                );
            };
            passed.push((names[place].clone(), seconds));
            (place, memories) = next;
        }
        assert_eq!(place, levels, "{passed:?}");
        if levels < 6 {
            return;
        }
        let stage = Stage {
            scenes: names.clone(),
            place,
            memories,
            numbers: Vec::new(),
            saves: Default::default(),
        };
        let mut test = Test::on(scenes[place].clone(), &Library::new(), stage);
        test.play(0.5);
        let shown = test.game().shown().to_string();
        assert!(shown.starts_with("You made it out!"), "{shown}");
        assert!(
            !shown.contains("Coins: 0") && !shown.contains("Beaten: 0"),
            "{shown}"
        );
        println!("{passed:?} {shown}");
    }

    #[test]
    fn the_first_level_of_a_larger_game_leads_to_the_next() {
        play_outposts(1);
    }

    /// Takes half a minute with --release, and several without.
    #[test]
    #[ignore = "takes long"]
    fn a_game_with_many_levels_can_be_played_to_its_end() {
        play_outposts(6);
    }

    /// A template of the New Project window, with its models.
    fn template(name: &str) -> (Document, Library) {
        let file = format!("assets/templates/{name}.json");
        let mut document = Document::open(std::path::Path::new(&file)).unwrap();
        // Nothing here looks at the surfaces, and reading them takes long.
        document.images.clear();
        let mut library = Library::new();
        let problems = library.load_with_steps(&document, &[]);
        assert_eq!(problems, Vec::<String>::new());
        (document, library)
    }

    fn named(document: &Document, name: &str) -> usize {
        let mut objects = document.objects.iter();
        objects.position(|object| object.name == name).unwrap()
    }

    /// Adds the rules of a test, which can move the player and look at what happens.
    fn with_rules(mut document: Document, update: &str) -> Document {
        let rules = format!(
            "use maximus::*;
game! {{ pub struct Tester {{ step: i32 = 0, left: f32 = 0.0, }} }}
impl Game for Tester {{
    fn update(&mut self, dt: f32) {{
        self.left -= dt;
        let player = Object::find(\"Player\").unwrap();
        {update}
    }}
}}"
        );
        document.add_script("tester", Some(&rules));
        document
    }

    #[test]
    fn a_visitor_walks_through_the_house() {
        let (document, library) = template("architecture");
        let visitor = named(&document, "Visitor");
        let mut test = Test::with(document, &library);
        let start = test.play(1.0).at(visitor);
        assert!((start.y - 0.9).abs() < 0.05, "{start}");
        test.press(KeyCode::KeyW, true);
        let end = test.play(3.0).at(visitor);
        assert_eq!(test.game().take_error(), None);
        assert!(start.distance(end) > 0.5, "{start} {end}");
        assert!((end.y - 0.9).abs() < 0.3, "{end}");
        assert_eq!(test.said(), Vec::<String>::new());
    }

    /// One test, because reading the models takes the longest.
    #[test]
    fn the_third_person_template_can_be_played() {
        let (document, library) = template("third-person");
        reaches_the_end(document.clone(), &library);
        goes_on_at_the_checkpoint(document.clone(), &library);
        rides_the_platform(document.clone(), &library);
        is_seen_and_hurt(document, &library);
    }

    fn reaches_the_end(document: Document, library: &Library) {
        let places = "
        if self.left > 0.0 { return; }
        let places = [
            (vec3(0.0, 1.0, 2.4), 1.0, \"start\"), (vec3(0.0, 1.0, -24.0), 1.0, \"canal\"),
            (vec3(-7.4, 2.8, -40.2), 0.5, \"deck\"), (vec3(-7.4, 2.8, -41.0), 0.5, \"card\"),
            (vec3(0.0, 1.0, -42.4), 2.0, \"door\"), (vec3(0.0, 1.0, -47.0), 1.0, \"end\"),
        ];
        let Some((place, wait, name)) = places.get(self.step as usize) else { return; };
        if self.step > 0 { log(format!(\"{} {}\", places[self.step as usize - 1].2, recall::<i32>(\"key card\"))); }
        player.set_position(*place);
        log(name);
        self.step += 1;
        self.left = *wait;";
        let door = named(&document, "Steel Door");
        let mut test = Test::with(with_rules(document, places), library);
        let shut = test.play(0.5).at(door);
        // The camera starts behind the player, who looks at the level.
        let physics = test.physics.take().unwrap();
        assert!(test.game().camera(&physics, 0.5).forward().z < -0.9);
        test.physics = Some(physics);
        let mut shown = Vec::new();
        let mut open: f32 = 0.0;
        for tick in 1..60 {
            test.play(0.5 + tick as f32 * 0.1);
            assert_eq!(test.game().take_error(), None);
            open = open.max(test.at(door).y - shut.y);
            let now = test.game().shown().to_string();
            if shown.last() != Some(&now) {
                shown.push(now);
            }
        }
        let said = test.said().join(", ");
        assert!(said.contains("card 1"), "{said}");
        assert!(open > 2.0, "{open}");
        let all = shown.join("\n");
        for text in ["is saved", "You have the key card.", "You made it in"] {
            assert!(all.contains(text), "{text}: {all}");
        }
        // After some seconds it starts from the beginning.
        test.play(14.0);
        assert_eq!(test.game().goes_to(), Some((0, Memories::new())));
    }

    fn goes_on_at_the_checkpoint(document: Document, library: &Library) {
        let zone = (document.objects.iter())
            .find(|one| one.name == "Checkpoint" && one.position.z < -5.0)
            .unwrap();
        let (place, player) = (zone.position, named(&document, "Player"));
        let code = format!(
            "
        if self.step > 0 || time() < 1.5 {{ return; }}
        self.step = 1;
        player.set_position(vec3({:?}, 1.0, {:?}));",
            place.x, place.z
        );
        let mut stage = Stage {
            scenes: vec!["Harbor".into()],
            ..Stage::default()
        };
        let mut test = Test::on(with_rules(document.clone(), &code), library, stage.clone());
        test.play(2.5);
        assert_eq!(test.game().take_error(), None);
        assert!(
            test.game().shown().contains("is saved"),
            "{}",
            test.game().shown()
        );
        drop(test);

        // Later, the game is started again.
        let mut test = Test::on(document.clone(), library, stage.clone());
        test.play(0.3);
        let shown = test.game().shown().to_owned();
        assert!(shown.contains("Press L to go on"), "{shown}");
        test.game().input.set(Button::Key(KeyCode::KeyL), true);
        test.play(0.4);
        stage.memories = test.game().goes_to().unwrap().1;
        let mut test = Test::on(document, library, stage);
        test.play(0.3);
        let at = test.at(player);
        assert!(at.with_y(0.0).distance(place.with_y(0.0)) < 1.0, "{at}");
    }

    fn rides_the_platform(document: Document, library: &Library) {
        let (player, platform) = (named(&document, "Player"), named(&document, "Platform"));
        let start =
            "if self.step == 0 { self.step = 1; player.set_position(vec3(0.0, 1.05, -17.4)); }";
        let mut test = Test::with(with_rules(document, start), library);
        let mut farthest: f32 = 0.0;
        for tick in 1..50 {
            test.play(tick as f32 * 0.1);
            let (rides, moves) = (test.at(player), test.at(platform));
            assert!(rides.distance(moves) < 1.5, "{rides} {moves}");
            farthest = farthest.min(rides.z);
        }
        assert!(farthest < -21.0, "{farthest}");
    }

    fn is_seen_and_hurt(document: Document, library: &Library) {
        let (player, guard) = (named(&document, "Player"), named(&document, "Guard"));
        let start =
            "if self.step == 0 { self.step = 1; player.set_position(vec3(-1.0, 1.0, -7.0)); }
            log(format!(\"{}\", recall::<f32>(\"health\") as i32));";
        let mut test = Test::with(with_rules(document.clone(), start), library);
        test.play(5.0);
        assert_eq!(test.game().take_error(), None);
        assert!(test.said().iter().any(|health| health == "80"));
        let apart = test.at(player).distance(test.at(guard));
        assert!(apart < 3.0 || test.at(player).z > 2.0, "{apart}");

        let steam = start.replace("-1.0, 1.0, -7.0", "0.0, 1.0, -31.1");
        let mut test = Test::with(with_rules(document, &steam), library);
        test.play(1.0);
        let low = test
            .said()
            .iter()
            .map(|health| health.parse::<i32>().unwrap())
            .min();
        assert!(low < Some(75), "{low:?}");
    }

    #[test]
    fn the_first_person_template_can_be_played() {
        let (document, library) = template("first-person");
        drones_come_and_are_shot(document.clone(), &library);
        barrels_explode(document, &library);
    }

    fn drones_come_and_are_shot(document: Document, library: &Library) {
        let tester = "
        let Some(drone) = Object::find(\"Drone\") else { return; };
        if self.step == 0 { self.step = 1; log(\"comes\"); }
        if time() > 12.0 && self.left <= 0.0 {
            self.left = 0.2;
            shoot(\"Bullet\", player, drone.position() + vec3(0.0, 3.0, 0.0), vec3(0.0, -1.0, 0.0));
        }";
        let mut test = Test::with(with_rules(document, tester), library);
        test.play(1.0);
        assert!(
            test.game().shown().contains("Ammo 12 / 48"),
            "{}",
            test.game().shown()
        );
        test.press(KeyCode::KeyE, true);
        test.play(1.5);
        test.press(KeyCode::KeyE, false);
        test.play(3.0);
        let shown = test.game().shown().to_string();
        assert!(
            !shown.contains("Ammo 12") && !shown.contains("Ammo 0"),
            "{shown}"
        );
        test.press(KeyCode::KeyR, true);
        test.play(4.5);
        assert!(
            test.game().shown().contains("Ammo 12 / 4"),
            "{}",
            test.game().shown()
        );
        test.play(20.0);
        assert_eq!(test.game().take_error(), None);
        let shown = test.game().shown().to_string();
        assert!(!shown.contains("Points 0"), "{shown}");
        assert_eq!(test.said(), ["comes"]);
    }

    /// Each sets off the one beside it.
    fn barrels_explode(document: Document, library: &Library) {
        let shoots = "if self.step == 0 && time() > 0.5 {
            self.step = 1;
            shoot(\"Bullet\", player, vec3(2.1, 3.0, -5.7), vec3(0.0, -1.0, 0.0));
        }";
        let count = |document: &Document| {
            let objects = document.objects.iter();
            objects
                .filter(|object| object.name == "Barrel" && !object.hidden)
                .count()
        };
        let before = count(&document);
        let mut test = Test::with(with_rules(document, shoots), library);
        test.play(2.0);
        assert_eq!(test.game().take_error(), None);
        assert_eq!(count(test.game().document()), before - 2);
    }
}
