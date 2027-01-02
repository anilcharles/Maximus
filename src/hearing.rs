//! Works out what is heard while a scene plays, or while the viewport shows how things move: which
//! sounds, and how they reach the camera through the air, walls and the echo of a place. speakers.rs
//! plays the result.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    sync::OnceLock,
    time::Instant,
};

use glam::{Quat, Vec3};

use crate::{
    animation::Moves,
    breaking_sounds,
    bus::Meter,
    camera::Camera,
    cue_player::{self, Memory, Part, Playback, doppler},
    cues::{Value, Values, word},
    destruction::Breaking,
    document::Document,
    editor::{Editor, Level, Play},
    game::Game,
    made::{AGAIN, BLOCK, Engine as _},
    mixer::{MASTER, Mixer, Off, VOLUME, WhenFull},
    moments::Moments,
    music::{self, SECTION},
    music_player::{MusicEngine, MusicLive, Place},
    physics::Physics,
    sounds::{Attenuation, CLEAR, Curve, Echo, Form, SoundAsset, dulled},
    speakers::{self, Heard, Made, Placed, Solid, Speakers, WHOLE},
    steam_audio::Stand,
    synth::hit_word,
    synth_player::SynthLive,
    volumes::Volume,
};

/// How long it takes until a sound is quieter behind a wall, in seconds.
const AROUND_A_CORNER: f32 = 0.2;
/// How often each sound looks if a wall is in the way, in seconds.
const LOOKS: f32 = 0.1;
/// How much quieter a sound is that is fully muffled. It gets duller too.
const MUFFLED: f32 = 0.6;
/// How much of a sound from one side misses the other ear. That one never hears nothing.
pub const ONE_EAR: f32 = 0.8;
/// The numbers of sounds that start at a moment go from here to `OWN`: see moments.rs.
pub const MOMENTS: u32 = 1 << 30;
/// The sound that an object has in the inspector, for scripts. Its index is added to this.
pub const OWN: u32 = 1 << 31;
/// The sounds of buttons and menus over the game, which are also heard while it waits.
pub const INTERFACE: u32 = OWN - 1;
/// The same for what is heard when something breaks, which no script started.
const NOISES: u32 = MOMENTS + (1 << 29);
const NOISES_APART: u32 = 1 << 20;
/// More of them at once are only noise.
const MOST_NOISES: usize = 20;

/// Where a script lets a sound play.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum At {
    Everywhere,
    Place(Vec3),
    /// It moves along, and stays where the object was last when that is gone.
    Object(usize),
}

/// What a script wants. Each sound has the number that the script knows it by.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Order {
    Play(u32, u32, At),
    /// Starts the sound of an object that is in the inspector.
    Start(u32),
    /// To this volume, in this many seconds.
    Fade(u32, f32, f32),
    Pitch(u32, f32),
    Repeat(u32, bool),
    /// After getting quieter for this many seconds.
    Stop(u32, f32),
    /// Changes a group of the Mixer to this part of its volume, in this many seconds.
    Group(u32, f32, f32),
    /// Changes a parameter of a cue. It is the number of its name: see `cues::word`.
    Set(u32, u64, Value),
    /// Starts a trigger of a synth, or a short hit of music: see `synth::hit_word`.
    Hit(u32, u64),
}

impl Order {
    fn number(&self) -> u32 {
        match *self {
            Self::Play(number, ..)
            | Self::Start(number)
            | Self::Fade(number, ..)
            | Self::Pitch(number, _)
            | Self::Repeat(number, _)
            | Self::Stop(number, _)
            | Self::Set(number, ..)
            | Self::Hit(number, _) => number,
            // No sound has this number.
            Self::Group(..) => 0,
        }
    }
}

/// What scripts said about a sound.
#[derive(Clone, Copy, Debug)]
pub struct Said {
    volume: f32,
    /// Where the volume goes, and how much it changes in a second.
    goal: f32,
    speed: f32,
    pitch: f32,
    repeats: Option<bool>,
    /// It stops at the goal.
    ends: bool,
}

impl Said {
    #[cfg(test)]
    pub fn volume(&self) -> f32 {
        self.volume
    }

    const NOTHING: Self = Self {
        volume: 1.0,
        goal: 1.0,
        speed: 0.0,
        pitch: 1.0,
        repeats: None,
        ends: false,
    };

    fn fade(&mut self, goal: f32, seconds: f32) {
        if seconds <= 0.0 {
            (self.volume, self.goal, self.speed) = (goal, goal, 0.0);
            return;
        }
        let speed = (goal - self.volume).abs() / seconds;
        // A script can say the same in every step, and from a lower volume each time.
        let goes_there = goal == self.goal && self.volume != goal;
        self.speed = if goes_there {
            speed.max(self.speed)
        } else {
            speed
        };
        self.goal = goal;
    }

    fn go_on(&mut self, passed: f32) {
        let way = self.goal - self.volume;
        self.volume += way.clamp(-self.speed * passed, self.speed * passed);
    }
}

/// A sound that plays.
struct Live {
    /// A new one for every start, for `Speakers`.
    number: u64,
    /// What scripts know it by.
    script: u32,
    sound: u32,
    at: At,
    place: (Vec3, Quat),
    said: Said,
    /// If a wall is in the way, and how much that is heard, from 0 to 1.
    is_blocked: bool,
    blocked: f32,
    /// When it looks for walls again.
    looks: f32,
    /// How much of it was heard already, in seconds of its file.
    played: f32,
    /// Its groups have room for it. Until they look, it is new.
    has_room: Option<bool>,
    /// Where it is, if it is music, and what goes on with it while nobody hears it.
    music: Option<Place>,
    silent: Option<Silent>,
    /// It came to its end. Only the sound of an object is kept then, so that it doesn't start again.
    is_over: bool,
    /// For a cue.
    cue: Playback,
    /// How far it was, and how fast it gets closer, in meters and seconds.
    distance: Option<f32>,
    speed: f32,
    /// Of an object that plays it around the camera: its number for scripts, its group of the Mixer and how the
    /// sound reaches the camera.
    given: Option<(u32, Option<u32>, Arc<Attenuation>)>,
    /// How long a sound around the camera still waits, in seconds.
    waits: Option<f32>,
}

/// Everything that has to do with where sounds are.
pub struct Around<'a> {
    pub document: &'a Document,
    pub mixer: &'a Mixer,
    pub physics: Option<&'a Physics>,
    pub camera: Camera,
    /// In seconds since the scene started to play.
    pub time: f32,
    /// In seconds, also while the scene is paused.
    pub clock: f32,
    /// How objects move.
    pub moves: Moves,
    /// The scene is edited, and only what the viewport shows has sounds.
    pub is_shown: bool,
    /// What the camera follows. It is between the camera and everything, and blocks nothing.
    pub following: Option<usize>,
}

impl Around<'_> {
    /// Where an object is now.
    pub fn place(&self, index: usize) -> Option<(Vec3, Quat)> {
        let object = self.document.objects.get(index)?;
        let physics = self.physics;
        if let Some(place) = physics.and_then(|physics| physics.shown_at(index, self.time)) {
            let now = physics.and_then(|physics| physics.place_now(index));
            return Some((place, now.map_or(object.turn(), |(_, turn)| turn)));
        }
        let posed = self.document.posed(object, self.moves, self.time);
        let (_, turn, place) = posed
            .transform_at(self.time)
            .to_scale_rotation_translation();
        Some((place, turn))
    }

    /// How large an object is now.
    pub fn scale(&self, index: usize) -> Vec3 {
        let scale = self.physics.map(|physics| physics.scale(index));
        scale.unwrap_or_else(|| {
            let object = self.document.objects.get(index);
            let posed = object.map(|object| self.document.posed(object, self.moves, self.time));
            posed.map_or(Vec3::ONE, |object| object.scale)
        })
    }

    fn ear(&self) -> Stand {
        let [right, up] = self.camera.sides();
        Stand {
            right: right.to_array(),
            up: up.to_array(),
            ahead: self.camera.forward().to_array(),
            place: self.camera.position.to_array(),
        }
    }

    /// Where a sound starts on its way to the walls. Not inside of what makes it, or in the floor below.
    fn start_of(&self, sound: &Live) -> Vec3 {
        let (ear, place) = (self.camera.position, sound.place.0);
        let place = match (self.physics, sound.at) {
            (Some(physics), At::Object(index)) => physics.outside_of(index, place, ear),
            _ => place,
        };
        place + (ear - place).clamp_length_max(0.2)
    }

    /// If something is between the camera and a sound.
    fn is_blocked(&self, sound: &Live) -> bool {
        let Some(physics) = self.physics else {
            return false;
        };
        let followed = self.following.and_then(|index| self.place(index));
        let from = followed.map_or(self.camera.position, |(place, _)| place);
        let way = sound.place.0 - from;
        // What it stands on or is put onto is not in its way.
        let far = way.length() - 0.3;
        if far <= 0.0 {
            return false;
        }
        let way = way.normalize();
        let hit = physics.ray(from, way, far, self.following);
        // A camera in the head of the player is inside of them, and hears fine.
        let hit = match hit {
            Some((Some(around), _, 0.0)) if self.following.is_none() => {
                physics.ray(from, way, far, Some(around))
            }
            hit => hit,
        };
        let own = match sound.at {
            At::Object(index) => Some(index),
            _ => None,
        };
        hit.is_some_and(|(object, ..)| object.is_none() || object != own)
    }
}

/// A sound for `Speakers`, before its file is known.
#[derive(Clone, Copy, Debug)]
struct Told {
    number: u64,
    sound: u32,
    group: u32,
    from: f32,
    /// Where music goes on.
    music: Option<Place>,
    repeats: bool,
    volume: f32,
    pitch: f32,
    paused: bool,
    place: Option<Placed>,
    cut: [f32; 2],
    /// What scripts call it. Nothing if the assets play it.
    script: Option<u32>,
}

impl Told {
    /// One of the sounds of a cue, for which this is the whole.
    fn with(self, part: &Part, speed: f32) -> Self {
        let change = &part.change;
        Self {
            number: part.number,
            sound: part.sound,
            from: part.from,
            music: None,
            repeats: part.repeats,
            volume: self.volume * change.volume,
            pitch: self.pitch * change.pitch * doppler(speed, change.doppler),
            cut: [change.low, change.high],
            ..self
        }
    }
}

/// What becomes of a sound.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fate {
    Heard,
    /// Quieter, because something is in the way.
    Behind,
    TooFar,
    Muted(u32),
    NotInSolo,
    /// This group has too many.
    NoRoom(u32),
}

impl Fate {
    pub fn is_heard(self) -> bool {
        matches!(self, Self::Heard | Self::Behind)
    }
}

/// A sound that plays, for the list in the Mixer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Playing {
    pub number: u64,
    pub sound: u32,
    pub at: At,
    pub group: u32,
    /// Nothing if it is equally loud everywhere.
    pub distance: Option<f32>,
    pub fate: Fate,
}

/// A sound that could be heard, for choosing those that are.
struct Wish {
    live: usize,
    group: u32,
    priority: f32,
    volume: f32,
    distance: f32,
    number: u64,
    /// It is heard already, so one that is only a little louder doesn't take its place.
    was_heard: bool,
}

/// How long the Mixer shows a sound for which there was no room, in seconds.
const SHOWN: f32 = 1.0;

/// Chooses which sounds are heard. Returns the group that has no room for each of the others.
fn make_room(mixer: &Mixer, mut wishes: Vec<Wish>) -> HashMap<usize, u32> {
    let mut full = HashMap::new();
    // From the inside, because those that a group leaves out take no room in the one around it.
    for (group, _) in mixer.order().into_iter().rev() {
        let (mut own, others): (Vec<_>, Vec<_>) =
            (wishes.into_iter()).partition(|wish| mixer.is_in(wish.group, group.id));
        wishes = others;
        let most = group.at_once as usize;
        if own.len() > most {
            let order = |a: &Wish, b: &Wish| {
                let stays = |wish: &Wish| if wish.was_heard { 1.25 } else { 1.0 };
                let new = a.number.cmp(&b.number);
                let order = match group.when_full {
                    WhenFull::QuietestStops => {
                        (b.volume * stays(b)).total_cmp(&(a.volume * stays(a)))
                    }
                    WhenFull::FarthestStops => {
                        (a.distance / stays(a)).total_cmp(&(b.distance / stays(b)))
                    }
                    WhenFull::OldestStops => new.reverse(),
                    WhenFull::NewDontStart => b.was_heard.cmp(&a.was_heard),
                };
                let priority = b.priority.total_cmp(&a.priority);
                priority.then(order).then(new)
            };
            own.sort_by(order);
            full.extend(own.drain(most..).map(|wish| (wish.live, group.id)));
        }
        wishes.extend(own);
    }
    full
}

/// If a cue has a Loop or something like that without an end, or if it is music that repeats, and so on.
fn never_ends(document: &Document, sound: u32) -> bool {
    let has_file = document.sound(sound).is_none_or(|asset| asset.has_file());
    !has_file && cue_player::length(document, sound, &mut |_| 0.0).is_none()
}

/// Seconds since the first time that somebody asked.
fn clock() -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f32()
}

/// A sound that plays without a scene.
struct Preview {
    sound: u32,
    number: u64,
    cue: Playback,
    /// How long it plays, in seconds, and since when that is right.
    time: f32,
    at: Instant,
}

/// The sounds of a scene that plays, and the one that the assets play.
#[derive(Default)]
pub struct Hearing {
    speakers: Speakers,
    live: Vec<Live>,
    /// What scripts said about the sounds of objects, and if they play. It stays while the object is
    /// hidden.
    own: HashMap<u32, (Option<bool>, Said)>,
    /// The objects that broke, and were heard.
    broken: HashSet<usize>,
    /// The last thing that was heard breaking.
    last_noise: u32,
    last: u64,
    time: f32,
    /// The same as in `Around`.
    clock: f32,
    /// What scripts said about the volume of groups.
    groups: HashMap<u32, Said>,
    /// The same when this scene started, for starting it again.
    brought: HashMap<u32, Said>,
    /// All sounds of the scene, for the Mixer.
    playing: Vec<Playing>,
    /// Those that had no room, and until when the list has them.
    left_out: Vec<(f32, Playing)>,
    /// What scripts said to the parameters of cues, by the number of the sound.
    values: HashMap<u32, Values>,
    /// Which sounds with a key and steps started.
    moments: Moments,
    /// What cues chose last.
    memory: Memory,
    /// The sounds of each cue that are heard.
    parts: HashMap<u64, Vec<u64>>,
    /// The sounds are those of a scene that is edited.
    is_shown: bool,
    /// The viewport showed how things move a frame ago, and when it stopped doing so.
    showed: bool,
    stopped: Option<f32>,
    /// The sound that the assets play.
    preview: Option<Preview>,
    /// The parameters and the distance that it plays with, for cues.
    pub try_values: Values,
    pub try_distance: f32,
    /// What was hit in it.
    tried: Vec<u64>,
    /// What started or stopped since a script was told.
    news: Vec<(u32, bool)>,
    /// Where the music is that plays, for scripts: what they call it, and which sound it is.
    beats: Vec<(u32, u32, Place)>,
}

impl Hearing {
    /// Forgets the sounds of the scene, before it plays and after.
    pub fn clear(&mut self) {
        self.live.clear();
        self.own.clear();
        self.broken.clear();
        self.last_noise = 0;
        self.news.clear();
        self.groups.clear();
        self.brought.clear();
        self.playing.clear();
        self.left_out.clear();
        self.values.clear();
        self.memory.clear();
        self.moments = Moments::default();
        self.parts.clear();
        self.time = 0.0;
        self.speakers.try_again();
    }

    /// What scripts said about groups, for when the game goes on in another scene.
    /// `orders` are those that it didn't hear yet.
    pub fn take_groups(&mut self, orders: Vec<Order>) -> HashMap<u32, Said> {
        for order in orders {
            self.follow_group(order);
        }
        std::mem::take(&mut self.groups)
    }

    /// False if it is for something else.
    fn follow_group(&mut self, order: Order) -> bool {
        let Order::Group(group, volume, seconds) = order else {
            return false;
        };
        let said = self.groups.entry(group).or_insert(Said::NOTHING);
        said.fade(volume, seconds);
        true
    }

    pub fn keep_groups(&mut self, groups: HashMap<u32, Said>) {
        self.brought.clone_from(&groups);
        self.groups = groups;
    }

    /// For a scene that starts again. What earlier scenes said about groups stays.
    pub fn restart(&mut self) {
        let brought = std::mem::take(&mut self.brought);
        self.clear();
        self.keep_groups(brought);
    }

    /// All sounds of the scene that plays, also those that aren't heard.
    pub fn playing(&self) -> &[Playing] {
        &self.playing
    }

    pub fn meter(&self, group: u32) -> Meter {
        self.speakers.meter(group)
    }

    /// How loud a sound is, in decibels.
    pub fn loud(&self, playing: &Playing) -> f32 {
        let own = [playing.number];
        let parts = self.parts.get(&playing.number);
        let parts = parts.map_or(own.as_slice(), Vec::as_slice).iter();
        let loud = parts.filter_map(|number| self.speakers.loud(*number, playing.group));
        let loud = loud.max_by(f32::total_cmp);
        loud.filter(|_| playing.fate.is_heard()).unwrap_or(-90.0)
    }

    /// If the meters still move.
    pub fn is_loud(&self) -> bool {
        let meter = self.meter(MASTER);
        meter.left.max(meter.right) > VOLUME[0]
    }

    fn new_number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub fn previews(&self, sound: u32) -> bool {
        (self.preview.as_ref()).is_some_and(|preview| preview.sound == sound)
    }

    /// For another scene.
    pub fn forget_preview(&mut self) {
        self.preview = None;
        self.try_values.clear();
    }

    /// If sounds are still heard that the viewport started.
    pub fn rings(&self) -> bool {
        self.is_shown && !self.live.is_empty()
    }

    pub fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// How far the sound is that the assets play, in seconds.
    pub fn preview_time(&self) -> Option<f32> {
        let preview = self.preview.as_ref()?;
        match preview.cue.seen.is_empty() {
            true => self.speakers.position(preview.number),
            false => Some(preview.time),
        }
    }

    /// The nodes that are heard of the cue that the assets play, each with its cue.
    pub fn seen_nodes(&self) -> Option<&HashSet<(u32, u32)>> {
        Some(&self.preview.as_ref()?.cue.seen)
    }

    /// The synth that the assets play.
    pub fn seen_synth(&self) -> Option<&SynthLive> {
        self.speakers.synth(self.preview.as_ref()?.number)
    }

    /// The music that the assets play.
    pub fn seen_music(&self) -> Option<&MusicLive> {
        self.speakers.music_live(self.preview.as_ref()?.number)
    }

    /// How many frames the speakers play in a second.
    pub fn rate(&self) -> f32 {
        self.speakers.rate()
    }

    /// Does what a script does with `hit`, to what the assets play.
    pub fn try_hit(&mut self, name: &str) {
        let name = hit_word(name);
        music::hit(&mut self.try_values, name);
        self.tried.push(name);
    }

    /// Lets the music that the assets play go to a section.
    pub fn try_section(&mut self, name: &str) {
        music::go_to(&mut self.try_values, word(name));
        self.tried.extend([word(SECTION), music::asked()]);
    }

    /// Plays a sound as it is in its file, or stops it.
    pub fn preview(&mut self, sound: Option<u32>) {
        self.speakers.try_again();
        // What was hit before belongs to the one before.
        for name in std::mem::take(&mut self.tried) {
            self.try_values.remove(&name);
        }
        let number = self.new_number();
        self.preview = sound.map(|sound| Preview {
            sound,
            number,
            cue: Playback::default(),
            time: 0.0,
            at: Instant::now(),
        });
    }

    fn follow_order(&mut self, document: &Document, order: Order) {
        let script = order.number();
        let is_own = script >= OWN;
        if self.follow_group(order) {
            return;
        }
        match order {
            Order::Set(_, name, value) => {
                let values = self.values.entry(script).or_default();
                match value {
                    Value::Word(section) if name == word(SECTION) => music::go_to(values, section),
                    _ => drop(values.insert(name, value)),
                }
                return;
            }
            Order::Hit(_, name) => {
                music::hit(self.values.entry(script).or_default(), name);
                return;
            }
            _ => {}
        }
        if let Order::Play(script, sound, at) = order {
            if (MOMENTS..OWN).contains(&script) {
                self.end_endless(document, sound);
            }
            let number = self.new_number();
            self.live
                .push(Live::new(number, script, sound, at, Said::NOTHING));
            return;
        }
        let change = |said: &mut Said| match order {
            Order::Fade(_, volume, seconds) => said.fade(volume, seconds),
            Order::Pitch(_, pitch) => said.pitch = pitch,
            Order::Repeat(_, repeats) => said.repeats = Some(repeats),
            Order::Stop(_, seconds) => {
                said.fade(0.0, seconds);
                said.ends = true;
            }
            Order::Play(..)
            | Order::Start(_)
            | Order::Group(..)
            | Order::Set(..)
            | Order::Hit(..) => {}
        };
        if is_own {
            let (plays, said) = self.own.entry(script).or_insert((None, Said::NOTHING));
            match order {
                Order::Start(_) => {
                    let object = document.objects.get((script - OWN) as usize);
                    let starts = object.and_then(|object| object.sound.as_ref());
                    if let Some(own) = starts {
                        // What was hit before belongs to the one before.
                        if let (Some(values), Some(sound)) =
                            (self.values.get_mut(&script), own.sound)
                        {
                            for name in document.hits_of(sound) {
                                values.remove(&hit_word(&name));
                            }
                        }
                        *plays = Some(true);
                        // From the start, also if it plays already.
                        self.live.retain(|live| live.script != script);
                    }
                }
                Order::Stop(..) => {
                    *plays = Some(false);
                    // One that started in the same moment is never heard.
                    if !self.live.iter().any(|live| live.script == script) {
                        self.news.push((script, false));
                    }
                }
                _ => change(said),
            }
        }
        for live in &mut self.live {
            if live.script == script {
                change(&mut live.said);
            }
        }
    }

    /// What waits for something to start it, starts when its object breaks or explodes.
    fn hear_breaking(&mut self, around: &Around) {
        let Some(physics) = around
            .physics
            .filter(|physics| physics.breaking().is_some())
        else {
            return;
        };
        for noise in physics.breaking().into_iter().flat_map(Breaking::noises) {
            if noise.number <= self.last_noise {
                continue;
            }
            self.last_noise = noise.number;
            let is_noise = |live: &&Live| live.script >= NOISES && live.script < OWN;
            if self.live.iter().filter(is_noise).count() >= MOST_NOISES {
                continue;
            }
            let (script, sound) = (
                NOISES + noise.number % NOISES_APART,
                noise.kind.sound(noise.number),
            );
            let said = Said {
                volume: noise.loud,
                goal: noise.loud,
                pitch: noise.pitch,
                ..Said::NOTHING
            };
            let number = self.new_number();
            let mut live = Live::new(number, script, sound, At::Place(noise.at), said);
            live.given = breaking_sounds::attenuation(sound).map(|far| (script, None, far.clone()));
            self.live.push(live);
        }
        for (index, object) in around.document.objects.iter().enumerate() {
            let waits = object.sound.as_ref().is_some_and(|own| !own.starts);
            if waits && physics.is_broken(index) {
                if self.broken.insert(index) {
                    let (plays, _) =
                        (self.own.entry(OWN + index as u32)).or_insert((None, Said::NOTHING));
                    *plays = Some(true);
                }
            } else {
                // A copy can be at the same place in the list later.
                self.broken.remove(&index);
            }
        }
    }

    /// Starts and stops the sounds that objects have in the inspector.
    fn follow_objects(&mut self, document: &Document) {
        let known = self.live.iter().enumerate();
        let known = known.filter(|(_, live)| live.script >= OWN);
        let known: HashMap<u32, usize> = known.map(|(place, live)| (live.script, place)).collect();
        let mut gone = HashSet::new();
        let mut new = Vec::new();
        for (index, object) in document.objects.iter().enumerate() {
            let Some(own) = &object.sound else { continue };
            let script = OWN + index as u32;
            let said = self.own.get(&script);
            let plays = said.and_then(|(plays, _)| *plays).unwrap_or(own.starts);
            match (known.get(&script), own.sound) {
                (Some(&place), _) => {
                    // One that stops gets quieter first.
                    if object.hidden || !plays && !self.live[place].said.ends {
                        gone.insert(script);
                    }
                }
                (None, Some(sound)) if plays && !object.hidden => {
                    new.push((script, sound, said.map_or(Said::NOTHING, |(_, said)| *said)));
                }
                (None, _) => {}
            }
        }
        self.live.retain(|live| !gone.contains(&live.script));
        self.news
            .extend(gone.into_iter().map(|script| (script, false)));
        for (script, sound, said) in new {
            let number = self.new_number();
            let at = At::Object((script - OWN) as usize);
            self.live.push(Live::new(number, script, sound, at, said));
            self.news.push((script, true));
        }
    }

    /// Ends a sound that never ends by itself when a step, a key or something around the camera starts it again.
    /// Else there would be more and more of it.
    fn end_endless(&mut self, document: &Document, sound: u32) {
        if never_ends(document, sound) {
            let live = self.live.iter_mut();
            for live in live.filter(|live| live.sound == sound && live.is_of_moment()) {
                live.end();
            }
        }
    }

    /// Ends what the viewport started, some time after it stopped.
    fn fade_away(&mut self, document: &Document) {
        /// Long enough for a door that falls shut, in seconds.
        const RINGS: f32 = 3.0;
        let stopped = *self.stopped.get_or_insert_with(clock);
        self.live.retain(|live| !never_ends(document, live.sound));
        if clock() - stopped > RINGS {
            self.live.iter_mut().for_each(Live::end);
        }
    }

    /// Starts the sounds that play around the camera when it is their time.
    fn play_around(&mut self, around: &Around, passed: f32) {
        let document = around.document;
        let ear = around.camera.position;
        let mut new = Vec::new();
        for live in self.live.iter_mut().filter(|live| live.script >= OWN) {
            let At::Object(index) = live.at else { continue };
            let own = document.objects.get(index);
            let Some(own) = own.and_then(|object| object.sound.as_ref()) else {
                continue;
            };
            let Some(ambience) = own.around else { continue };
            let mut between = |[low, high]: [f32; 2]| {
                self.last += 1;
                low + (high - low) * cue_player::chance(self.last)
            };
            let waits = live.waits.get_or_insert_with(|| {
                // Not all at the same moment when the scene starts.
                between([0.0, ambience.wait[1]])
            });
            *waits -= passed;
            if *waits > 0.0 {
                continue;
            }
            *waits = between(ambience.wait);
            let reaches = document.attenuation_of(own).map_or(1.0, |attenuation| {
                let place = around.place(index).unwrap_or(live.place);
                attenuation.at(place, ear).volume
            });
            if reaches <= 0.0 {
                continue;
            }
            let (sin, cos) = between([0.0, std::f32::consts::TAU]).sin_cos();
            let far = between(ambience.distance);
            let place = ear + Vec3::new(cos * far, between([0.0, ambience.above]), sin * far);
            // It gets quieter on the way to the farthest place, and isn't silent there.
            let from = document.attenuation_of(own).unwrap_or(&own.attenuation);
            let farthest = ambience.distance[0].max(ambience.distance[1]);
            let reach = Attenuation {
                form: Form::Sphere,
                size: [1.0; 3],
                falloff: (2.0 * (farthest + ambience.above)).max(1.0),
                curve: Curve::Linear,
                ..from.clone()
            };
            let given = (live.script, own.group, Arc::new(reach));
            let mut said = live.said;
            said.fade(live.said.volume * own.volume * reaches, 0.0);
            said.pitch *= own.pitch;
            said.repeats = Some(false);
            new.push((live.sound, At::Place(place), said, given));
        }
        // An endless one ends with the sound of its object.
        let plays: Vec<_> = self.live.iter().map(|live| live.script).collect();
        for live in &mut self.live {
            let given = live.given.as_ref();
            if given.is_some_and(|given| !plays.contains(&given.0))
                && never_ends(document, live.sound)
            {
                live.end();
            }
        }
        for (sound, at, said, given) in new {
            self.end_endless(document, sound);
            let number = self.new_number();
            // Scripts know nothing of it.
            let mut live = Live::new(number, 0, sound, at, said);
            live.given = Some(given);
            self.live.push(live);
        }
    }

    /// What is heard now, and the echo of the place.
    fn listen(&mut self, around: &Around, orders: Vec<Order>, paused: bool) -> (Vec<Told>, Echo) {
        let document = around.document;
        for order in orders {
            self.follow_order(document, order);
        }
        if !around.is_shown {
            self.hear_breaking(around);
            self.follow_objects(document);
        }
        // The viewport can go back to the start of a clip.
        let passed = match around.is_shown {
            true => (around.clock - self.clock).clamp(0.0, 0.25),
            false => (around.time - self.time).max(0.0),
        };
        self.time = around.time;
        // What goes on in a pause has no other time.
        let in_pause = match paused {
            true => (around.clock - self.clock).clamp(0.0, 1.5),
            false => passed,
        };
        self.clock = around.clock;
        let goes_on = |asset: &crate::sounds::SoundAsset, script: u32| {
            asset.plays_in_pause || script == INTERFACE
        };
        let passed_for =
            |asset: &crate::sounds::SoundAsset, script: u32| match goes_on(asset, script) {
                true => in_pause,
                false => passed,
            };
        // Also while it doesn't play, for when it starts.
        for (_, said) in self.own.values_mut() {
            said.go_on(passed);
        }
        for said in self.groups.values_mut() {
            said.go_on(passed);
        }
        let volumes = document.volumes();
        let ear = around.camera.position;
        let mut echo = Echo::NONE;
        for volume in &volumes {
            let weight = volume.weight_at(ear);
            if let (Some(other), true) = (&volume.settings.echo, weight > 0.0) {
                echo = echo.mixed(other, weight);
            }
        }
        let news = &mut self.news;
        self.live.retain_mut(|live| {
            live.said.go_on(
                document
                    .sound(live.sound)
                    .map_or(passed, |asset| passed_for(asset, live.script)),
            );
            let stays = !live.said.ends || live.said.volume > 0.0;
            let is_there = document.sound(live.sound).is_some();
            if !stays || !is_there {
                news.push((live.script, false));
            }
            stays && is_there
        });
        self.play_around(around, passed);
        let usual = Attenuation::default();
        // The time of a clip starts again and again.
        let now = match around.is_shown {
            true => around.clock,
            false => around.time,
        };
        let mixer = around.mixer;
        let mut wishes = Vec::new();
        let mut told: Vec<(Told, Playing)> = Vec::new();
        // How loud each is without the distance, for the parts of a cue.
        let mut plain = Vec::new();
        let mut places = Vec::new();
        for (index, live) in self.live.iter_mut().enumerate() {
            if live.is_over {
                continue;
            }
            let Some(asset) = document.sound(live.sound) else {
                continue;
            };
            let object = match live.at {
                At::Object(index) => document.objects.get(index),
                _ => None,
            };
            let own = object.and_then(|object| object.sound.as_ref());
            let own = own.filter(|_| live.script >= OWN);
            if own.is_some_and(|own| own.around.is_some()) {
                continue;
            }
            let given = live.given.as_ref().map(|given| given.2.clone());
            let attenuation = match (own, live.at) {
                (Some(own), _) => document.attenuation_of(own),
                _ if given.is_some() => given.as_deref(),
                (None, At::Everywhere) => None,
                (None, _) => {
                    let shared = asset.attenuation.and_then(|id| document.attenuation(id));
                    Some(shared.map_or(&usual, |shared| &shared.settings))
                }
            };
            if let At::Object(index) = live.at
                && object.is_some_and(|object| !object.hidden)
                && let Some(place) = around.place(index)
            {
                live.place = place;
            }
            let mut is_far = false;
            let mut doppler_of = 1.0;
            let mut volume = asset.volume * live.said.volume * own.map_or(1.0, |own| own.volume);
            plain.push(volume);
            // At its loudest part, for when its group is full.
            let mut most = volume;
            let placed = attenuation.map(|attenuation| {
                live.look_for_walls(around, attenuation.walls, passed);
                let outside = muffled_by(&volumes, ear, live.place.0);
                let (reaches, mut placed) = live.placed(attenuation, outside, &around.camera);
                if placed.reflected > 0.0 {
                    placed.place = around.start_of(live);
                }
                let mut loudest = reaches;
                volume *= reaches;
                // Another one in a cue can reach farther.
                let mut farthest = attenuation.at(live.place, ear).volume;
                if asset.cue.is_some() {
                    for other in document.attenuations_within(live.sound) {
                        farthest = farthest.max(other.at(live.place, ear).volume);
                        loudest = loudest.max(live.placed(other, outside, &around.camera).0);
                    }
                }
                is_far = farthest <= 0.0;
                most *= loudest;
                live.follow_speed(live.place.0.distance(ear), passed);
                doppler_of = doppler(live.speed, attenuation.doppler);
                placed
            });
            // A cue without an end goes on later, too.
            let repeats =
                live.said.repeats.unwrap_or(asset.repeats) || never_ends(document, live.sound);
            let group = mixer.known(document.group_of(
                live.sound,
                match own {
                    Some(own) => own.group,
                    None => live.given.as_ref().and_then(|given| given.1),
                },
            ));
            let fate = match mixer.is_off(group) {
                Some(Off::Muted(group)) => Fate::Muted(group),
                Some(Off::NotInSolo) => Fate::NotInSolo,
                None if is_far => Fate::TooFar,
                None if live.is_blocked && attenuation.is_some_and(|own| own.walls > 0.0) => {
                    Fate::Behind
                }
                None => Fate::Heard,
            };
            let distance = live.place.0.distance(ear);
            if fate.is_heard() {
                wishes.push(Wish {
                    live: index,
                    group,
                    priority: asset.priority,
                    volume: most,
                    distance: if placed.is_some() { distance } else { 0.0 },
                    number: live.number,
                    was_heard: live.has_room == Some(true),
                });
            } else {
                // It goes on without being heard, so that it is at the right place afterwards.
                volume = 0.0;
            }
            let told_now = Told {
                number: live.number,
                sound: live.sound,
                group,
                from: live.played,
                music: live.music,
                repeats,
                volume,
                pitch: asset.pitch
                    * live.said.pitch
                    * own.map_or(1.0, |own| own.pitch)
                    * doppler_of,
                paused: paused && !goes_on(asset, live.script),
                place: placed,
                cut: WHOLE,
                script: Some(live.told_as()),
            };
            let playing = Playing {
                number: live.number,
                sound: live.sound,
                at: live.at,
                group,
                distance: placed.map(|_| distance),
                fate,
            };
            told.push((told_now, playing));
            places.push(index);
        }
        let full = make_room(mixer, wishes);
        self.playing.clear();
        self.parts.clear();
        let mut heard = Vec::new();
        for (((told, mut playing), index), plain) in told.into_iter().zip(places).zip(plain) {
            let live = &mut self.live[index];
            let full = full.get(&index);
            if let Some(&group) = full {
                playing.fate = Fate::NoRoom(group);
            }
            if full.is_some() && !told.repeats {
                // It would be in the middle when there is room again.
                live.is_over = true;
                self.news.push((live.script, false));
                self.left_out.push((now + SHOWN, playing));
                continue;
            }
            live.has_room = Some(playing.fate.is_heard());
            self.playing.push(playing);
            let asset = document.sound(told.sound);
            // Others have its place until then, and it goes on from where it would be.
            if told.repeats && (full.is_some() || playing.fate == Fate::TooFar) {
                let passed =
                    asset.map_or(passed, |asset| passed_for(asset, live.script)) * told.pitch;
                live.played += passed;
                if let Some(asset) = asset
                    && let Some(music) = &asset.music
                {
                    let nothing = Values::new();
                    let values = self.values.get(&live.told_as()).unwrap_or(&nothing);
                    let known = live.silent.take();
                    let known = known.filter(|silent| Arc::ptr_eq(&silent.asset, asset));
                    let mut silent =
                        known.unwrap_or_else(|| Silent::new(asset, music, values, live.music));
                    live.music = Some(silent.go_on(music, values, passed));
                    let place = live.music.map(|place| (live.told_as(), told.sound, place));
                    self.beats.extend(place);
                    if !silent.engine.is_over() {
                        live.silent = Some(silent);
                    } else if live.said.repeats.unwrap_or(asset.repeats) {
                        // From the start, as if somebody heard it.
                        (live.music, live.played) = (None, AGAIN);
                    } else {
                        live.is_over = true;
                        self.news.push((live.script, false));
                    }
                }
                continue;
            }
            live.silent = None;
            let Some(asset) = asset.filter(|asset| asset.is_cue()) else {
                heard.push(told);
                continue;
            };
            let speakers = &self.speakers;
            let nothing = Values::new();
            let mut needs = cue_player::Around {
                room: 0,
                runs: 0,
                again: false,
                document,
                passed: if told.paused {
                    0.0
                } else {
                    passed_for(asset, live.script)
                },
                distance: playing.distance.unwrap_or(0.0),
                values: self.values.get(&live.told_as()).unwrap_or(&nothing),
                is_over: &|number| speakers.is_over(number),
                position: &|number| speakers.position(number),
                memory: &mut self.memory,
                last: &mut self.last,
            };
            let mut parts = Vec::new();
            let repeats = live.said.repeats.unwrap_or(asset.repeats);
            let plays = (live.cue).go_on(told.sound, repeats, &mut needs, &mut parts);
            if !plays {
                live.is_over = true;
                self.news.push((live.script, false));
                continue;
            }
            let outside = muffled_by(&volumes, ear, live.place.0);
            for part in &parts {
                let other = part
                    .change
                    .attenuation
                    .and_then(|id| document.attenuation(id));
                // One that is equally loud everywhere has no place for another attenuation.
                let other = other.filter(|_| told.place.is_some());
                let mut new = told.with(part, live.speed);
                if let Some(other) = other {
                    let (reaches, mut placed) =
                        live.placed(&other.settings, outside, &around.camera);
                    if placed.reflected > 0.0 {
                        placed.place = around.start_of(live);
                    }
                    let is_silent = !playing.fate.is_heard();
                    let volume = if is_silent { 0.0 } else { plain * reaches };
                    (new.volume, new.place) = (volume * part.change.volume, Some(placed));
                }
                heard.push(new);
            }
            let numbers = parts.iter().map(|part| part.number).collect();
            self.parts.insert(live.number, numbers);
        }
        self.left_out.retain(|(until, _)| *until > now);
        let left_out = self.left_out.iter().map(|(_, playing)| *playing);
        self.playing.extend(left_out);
        let live: HashSet<u32> = self.live.iter().map(|live| live.script).collect();
        (self.values).retain(|script, _| *script >= OWN || live.contains(script));
        (heard, echo)
    }

    /// Goes on to the next frame. Returns what went wrong.
    fn go_on(
        &mut self,
        around: Option<Around>,
        orders: Vec<Order>,
        paused: bool,
        document: &Document,
        mixer: &Arc<Mixer>,
    ) -> Vec<String> {
        self.beats.clear();
        let (mut told, echo) = match &around {
            Some(around) => self.listen(around, orders, paused),
            None => {
                self.playing.clear();
                self.left_out.clear();
                self.parts.clear();
                (Vec::new(), Echo::NONE)
            }
        };
        let more = self.groups.iter().map(|(id, said)| (*id, said.volume));
        self.speakers.mix(mixer, more.collect());
        if let Some(mut preview) = self.preview.take() {
            let (id, number) = (preview.sound, preview.number);
            let asset = document.sound(id);
            if let Some(asset) = asset.filter(|_| !self.speakers.is_over(number)) {
                let new = Told {
                    number,
                    sound: id,
                    // As it is in its file, so also in no group.
                    group: MASTER,
                    from: 0.0,
                    music: None,
                    repeats: asset.repeats,
                    volume: asset.volume,
                    pitch: asset.pitch,
                    paused: false,
                    place: None,
                    cut: WHOLE,
                    script: None,
                };
                let now = Instant::now();
                let passed = now.duration_since(preview.at).as_secs_f32();
                (preview.at, preview.time) = (now, preview.time + passed);
                let plays = if asset.is_cue() {
                    let speakers = &self.speakers;
                    let mut needs = cue_player::Around {
                        room: 0,
                        runs: 0,
                        again: false,
                        document,
                        passed,
                        distance: self.try_distance,
                        values: &self.try_values,
                        is_over: &|number| speakers.is_over(number),
                        position: &|number| speakers.position(number),
                        memory: &mut self.memory,
                        last: &mut self.last,
                    };
                    let mut parts = Vec::new();
                    let plays = (preview.cue).go_on(id, asset.repeats, &mut needs, &mut parts);
                    told.extend(parts.iter().map(|part| new.with(part, 0.0)));
                    plays
                } else {
                    told.push(new);
                    true
                };
                self.preview = plays.then_some(preview);
            }
        }
        let nothing = Values::new();
        let heard = told.iter().filter_map(|told| {
            let asset = document.sound(told.sound)?;
            let values = match told.script {
                Some(script) => self.values.get(&script).unwrap_or(&nothing),
                None => &self.try_values,
            };
            Some(Heard {
                number: told.number,
                file: &asset.file,
                made: asset.is_computed().then_some(Made {
                    asset,
                    document,
                    values,
                }),
                streams: asset.streams,
                group: told.group,
                from: told.from,
                music: told.music,
                repeats: told.repeats,
                volume: told.volume,
                pitch: told.pitch.clamp(0.01, 16.0),
                paused: told.paused,
                place: told.place,
                cut: told.cut,
            })
        });
        // If there is no room for all that start now, the loudest get it.
        let mut heard: Vec<_> = heard.collect();
        heard.sort_by(|a, b| b.volume.total_cmp(&a.volume));
        let plays = around.as_ref().filter(|around| !around.is_shown);
        let solid = plays.filter(|_| document.has_reflections());
        let solid = solid.and_then(|around| {
            around.physics.map(|physics| Solid {
                physics,
                without: around.following,
            })
        });
        let ear = around.map_or(Stand::at(Vec3::ZERO), |around| around.ear());
        self.speakers.surround(&heard, ear, solid);
        let problems = self.speakers.update(&heard, echo);
        for told in &told {
            if let (Some(script), Some(place)) = (told.script, self.speakers.music(told.number)) {
                self.beats.push((script, told.sound, place));
            }
        }
        for live in &mut self.live {
            if let Some(played) = self.speakers.position(live.number) {
                live.played = played;
            }
            if let Some(place) = self.speakers.music(live.number) {
                live.music = Some(place);
            }
            if !live.is_over && self.speakers.is_over(live.number) {
                live.is_over = true;
                self.news.push((live.script, false));
            }
        }
        self.live.retain(|live| !live.is_over || live.script >= OWN);
        problems
    }
}

impl Live {
    fn new(number: u64, script: u32, sound: u32, at: At, said: Said) -> Self {
        let place = match at {
            At::Place(place) => place,
            _ => Vec3::ZERO,
        };
        Self {
            number,
            script,
            sound,
            at,
            place: (place, Quat::IDENTITY),
            said,
            is_blocked: false,
            blocked: 0.0,
            looks: f32::NEG_INFINITY,
            played: 0.0,
            music: None,
            silent: None,
            has_room: None,
            is_over: false,
            cue: Playback::default(),
            distance: None,
            speed: 0.0,
            given: None,
            waits: None,
        }
    }

    /// The number that scripts say something about its parameters with.
    fn told_as(&self) -> u32 {
        self.given.as_ref().map_or(self.script, |given| given.0)
    }

    /// Lets it fade away, unless it does already.
    fn end(&mut self) {
        if !self.said.ends {
            self.said.fade(0.0, 0.5);
            self.said.ends = true;
        }
    }

    /// If it started at a moment, so that nothing ends it but itself.
    fn is_of_moment(&self) -> bool {
        self.script == 0 || (MOMENTS..OWN).contains(&self.script)
    }

    /// How much of it reaches the camera, and how.
    fn placed(&self, attenuation: &Attenuation, outside: f32, camera: &Camera) -> (f32, Placed) {
        let muffled = 1.0 - (1.0 - self.blocked * attenuation.walls) * (1.0 - outside);
        let reaching = attenuation.at(self.place, camera.position);
        let way = (self.place.0 - camera.position).normalize_or_zero();
        let sides = camera.sides();
        let reach = reaching.volume * (1.0 - MUFFLED * muffled);
        let placed = Placed {
            place: self.place.0,
            way: Vec3::new(
                way.dot(sides[0]),
                way.dot(sides[1]),
                -way.dot(camera.forward()),
            ),
            sided: reaching.sided,
            reach,
            binaural: attenuation.binaural,
            reflected: attenuation.reflections,
            side: way.dot(sides[0]) * reaching.sided * ONE_EAR,
            clear_to: reaching.clear_to.min(dulled(muffled)).min(CLEAR),
            echo: attenuation.echo,
        };
        (reach, placed)
    }

    /// Notices how fast it gets closer.
    fn follow_speed(&mut self, distance: f32, passed: f32) {
        /// What jumps to another place is not that fast, in meters per second.
        const JUMPS: f32 = 300.0;
        if passed <= 0.0 {
            return;
        }
        let before = self.distance.replace(distance).unwrap_or(distance);
        let speed = (before - distance) / passed;
        if speed.abs() < JUMPS {
            // Physics moves in steps, which would be heard.
            self.speed += (speed - self.speed) * (1.0 - (-passed / 0.08).exp());
        }
    }

    fn look_for_walls(&mut self, around: &Around, walls: f32, passed: f32) {
        let is_new = self.looks == f32::NEG_INFINITY;
        if walls > 0.0 && around.time >= self.looks {
            self.is_blocked = around.is_blocked(self);
            self.looks = around.time + LOOKS;
        }
        let goal = f32::from(u8::from(self.is_blocked));
        let step = if is_new {
            1.0
        } else {
            passed / AROUND_A_CORNER
        };
        self.blocked += (goal - self.blocked).clamp(-step, step);
    }
}

/// Knows when sounds would be over, for a game that is played without anyone hearing it.
#[derive(Default)]
pub struct Unheard {
    /// When each ends, by its number. Those that repeat don't.
    ends: HashMap<u32, f32>,
    /// How long each takes.
    playing: HashMap<u32, f32>,
    /// How long the files are.
    lengths: HashMap<u32, f32>,
    /// Music goes on without its files.
    music: HashMap<u32, Unplayed>,
}

/// Music that nobody hears.
struct Silent {
    asset: Arc<SoundAsset>,
    live: Arc<MusicLive>,
    engine: Box<MusicEngine>,
    /// What was too short for the last step, in its frames.
    rest: f32,
}

impl Silent {
    /// `place` is where it goes on, if it was heard before.
    fn new(
        asset: &Arc<SoundAsset>,
        music: &music::Music,
        values: &Values,
        place: Option<Place>,
    ) -> Self {
        let (live, engine) = MusicEngine::new(music, values, &HashMap::new(), 0.0, place);
        Self {
            asset: asset.clone(),
            live,
            engine,
            rest: 0.0,
        }
    }

    /// Goes on for so many seconds, and says where it is then.
    fn go_on(&mut self, music: &music::Music, values: &Values, seconds: f32) -> Place {
        self.live.tell(music, values);
        let frames = seconds * SILENT_RATE + self.rest;
        let mut left = frames as usize;
        self.rest = frames.fract();
        let mut silence = [kira::Frame::ZERO; BLOCK];
        while left > 0 {
            let count = left.min(BLOCK);
            self.engine.render(&mut silence[..count], SILENT_RATE);
            left -= count;
        }
        self.live.place()
    }
}

/// Enough to be at the right tenth of a thousandth of a second.
const SILENT_RATE: f32 = 10_000.0;

/// The same in a game that nobody hears.
struct Unplayed {
    sound: u32,
    values: Values,
    silent: Silent,
    /// Until when it went on.
    time: f32,
    /// What a script says, times what it has without that.
    pitch: f32,
    own_pitch: f32,
    has_started: bool,
}

impl Unplayed {
    fn new(document: &Document, sound: u32, pitch: f32, time: f32) -> Option<Self> {
        let asset = document.sound(sound)?;
        let values = Values::new();
        Some(Self {
            sound,
            silent: Silent::new(asset, asset.music.as_ref()?, &values, None),
            values,
            time,
            pitch: pitch * asset.pitch,
            own_pitch: pitch * asset.pitch,
            has_started: false,
        })
    }

    /// What was said before its first moment says where it starts.
    fn start_again(&mut self, document: &Document) {
        if let Some(asset) = document.sound(self.sound)
            && let Some(music) = &asset.music
            && !self.has_started
        {
            self.silent = Silent::new(asset, music, &self.values, None);
        }
    }
}

impl Unheard {
    /// What the sounds of objects do that start with the scene.
    pub fn new(document: &Document) -> Self {
        let mut new = Self::default();
        for (index, object) in document.objects.iter().enumerate() {
            let starts = object.sound.as_ref().is_some_and(|own| own.starts);
            if starts && !object.hidden {
                new.follow(document, Order::Start(OWN + index as u32), 0.0);
            }
        }
        new
    }

    pub fn follow(&mut self, document: &Document, order: Order, now: f32) {
        let number = order.number();
        match order {
            Order::Play(_, sound, _) => self.start(document, number, sound, 1.0, now),
            Order::Start(_) => {
                let object = document.objects.get(number.wrapping_sub(OWN) as usize);
                let own = object.and_then(|object| object.sound.as_ref());
                if let Some((own, sound)) = own.and_then(|own| Some((own, own.sound?))) {
                    self.start(document, number, sound, own.pitch, now);
                }
            }
            Order::Stop(_, seconds) => {
                // Said again, or near its end, it is not over any later.
                let end = self.ends.entry(number).or_insert(f32::INFINITY);
                *end = end.min(now + seconds);
            }
            Order::Repeat(_, true) => {
                self.ends.remove(&number);
            }
            Order::Repeat(_, false) => {
                if let Some(length) = self.playing.get(&number) {
                    self.ends.entry(number).or_insert(now + length);
                }
            }
            Order::Set(_, name, value) => {
                if let Some(music) = self.music.get_mut(&number) {
                    match value {
                        Value::Word(section) if name == word(SECTION) => {
                            music::go_to(&mut music.values, section);
                            music.start_again(document);
                        }
                        _ => drop(music.values.insert(name, value)),
                    }
                }
            }
            Order::Hit(_, name) => {
                if let Some(music) = self.music.get_mut(&number) {
                    music::hit(&mut music.values, name);
                }
            }
            Order::Pitch(_, pitch) => {
                if let Some(music) = self.music.get_mut(&number) {
                    music.pitch = pitch * music.own_pitch;
                }
            }
            Order::Fade(..) | Order::Group(..) => {}
        }
    }

    fn start(&mut self, document: &Document, number: u32, sound: u32, pitch: f32, now: f32) {
        self.ends.remove(&number);
        let Some(asset) = document.sound(sound) else {
            return;
        };
        let lengths = &mut self.lengths;
        let mut of_file = |sound: u32| {
            *lengths.entry(sound).or_insert_with(|| {
                let asset = document.sound(sound);
                let file = asset.and_then(|asset| speakers::open(&asset.file).ok());
                file.map_or(0.0, |file| file.duration().as_secs_f32())
            })
        };
        // How long it takes once, also if it repeats.
        let once = match asset.has_file() {
            true => Some(of_file(sound) / asset.pitch),
            false => cue_player::length(document, sound, &mut of_file),
        };
        self.music.remove(&number);
        // It can also be in a cue.
        let mut inside = document.sounds_within(sound).into_iter();
        let own = inside.find_map(|sound| Unplayed::new(document, sound, pitch, now));
        self.music.extend(own.map(|own| (number, own)));
        let length = once.unwrap_or(f32::INFINITY) / pitch;
        self.playing.insert(number, length);
        if !asset.repeats {
            self.ends.insert(number, now + length);
        }
    }

    /// Those that are over, for `Game::hear`.
    pub fn over(&mut self, now: f32) -> Vec<(u32, bool)> {
        let over = self.ends.extract_if(|_, end| *end <= now);
        let over: Vec<_> = over.map(|(number, _)| (number, false)).collect();
        for (number, _) in &over {
            self.music.remove(number);
        }
        over
    }

    /// Where the music is.
    pub fn beats(&mut self, document: &Document, now: f32) -> Vec<(u32, u32, Place)> {
        let all = self.music.iter_mut().filter_map(|(number, music)| {
            let own = document.sound(music.sound)?.music.as_ref()?;
            let passed = (now - music.time).max(0.0);
            (music.time, music.has_started) = (now, true);
            if music.silent.engine.is_over() && !self.ends.contains_key(number) {
                // It repeats.
                let asset = document.sound(music.sound)?;
                music.silent = Silent::new(asset, own, &music.values, None);
            }
            let place = (music.silent).go_on(own, &music.values, passed * music.pitch);
            Some((*number, music.sound, place))
        });
        all.collect()
    }
}

/// How much quieter and duller the rooms around the camera make a sound that is outside of them.
fn muffled_by(volumes: &[Volume], ear: Vec3, place: Vec3) -> f32 {
    let parts = volumes.iter().filter_map(|volume| {
        let outside = volume.settings.outside?;
        (!volume.holds(place)).then(|| outside * volume.weight_at(ear))
    });
    parts.fold(0.0, f32::max)
}

impl Editor {
    /// Lets sounds follow what happens. Call for every frame, after the game went on.
    pub fn hear(&mut self) {
        if self.example.is_some() || self.show_start {
            self.hearing.preview = None;
        }
        let plays = self.play != Play::Stopped && self.example.is_none();
        let orders = self.game.as_mut().map(Game::take_sound_orders);
        let document = self.game.as_ref().map_or(&self.document, Game::document);
        let shows = !plays
            && self.play == Play::Stopped
            && self.example.is_none()
            && (self.timeline.playing && self.previewed_clip().is_some()
                || self.is_previewing_characters());
        // The frame that comes to the end of a clip has its last sounds.
        let showed = std::mem::replace(&mut self.hearing.showed, shows);
        let clip = self.previewed_clip().and_then(|id| self.document.clip(id));
        let is_over = clip.is_some_and(|clip| self.timeline.time >= clip.length);
        let shows = shows || showed && !plays && is_over;
        // What was started there can still come to its end.
        let rings = !plays && self.hearing.rings();
        match rings && !shows {
            true => self.hearing.fade_away(&self.document),
            false => self.hearing.stopped = None,
        }
        self.hearing.is_shown = !plays;
        let (time, moves) = match plays {
            true => (self.time, Moves::Game),
            false => (self.shown_time(), self.moves()),
        };
        let mut moments = std::mem::take(&mut self.hearing.moments);
        let around = (plays || shows || rings).then(|| Around {
            document,
            mixer: &self.document.mixer,
            physics: self.physics.as_ref(),
            camera: self.camera,
            time,
            moves,
            is_shown: !plays,
            clock: clock(),
            following: self.game.as_ref().and_then(Game::following),
        });
        let paused = self.play == Play::Paused || plays && self.overlay.pauses();
        let mut orders = orders.unwrap_or_default();
        orders.extend(self.overlay.take_sounds());
        if let Some(around) = around.as_ref().filter(|_| plays || shows) {
            orders.extend(match &self.game {
                Some(game) => moments.orders(around, game.characters()),
                None => moments.shown_orders(around, &self.library),
            });
        } else {
            moments.rest();
        }
        self.hearing.moments = moments;
        let problems = (self.hearing).go_on(around, orders, paused, document, &self.document.mixer);
        let news = std::mem::take(&mut self.hearing.news);
        if let Some(game) = &mut self.game {
            game.hear(&news, std::mem::take(&mut self.hearing.beats));
        }
        for problem in problems {
            self.say(Level::Warning, problem);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        cues::{Cue, CueInput, CueKind, OUTPUT, word},
        document::{Body, Library, Object, Shape},
        sounds::{ObjectSound, SoundAsset},
    };

    const AHEAD: Vec3 = Vec3::new(0.0, 1.0, -10.0);

    struct Test {
        document: Document,
        physics: Option<Physics>,
        hearing: Hearing,
        camera: Camera,
        time: f32,
        clock: f32,
        /// As in a pause.
        stands_still: bool,
        orders: Vec<Order>,
        paused: bool,
    }

    impl Test {
        /// An empty scene, a sound that lasts ten meters and a camera that looks along -z.
        fn new(objects: Vec<Object>) -> Self {
            let mut document = Document::default();
            document.objects = objects;
            let mut hum = SoundAsset::of_file("Hum".into(), "hum.ogg".into(), None);
            hum.id = 7;
            document.sounds.push(Arc::new(hum));

            Self {
                physics: Physics::new(&document, &Library::new()),
                document,
                hearing: Hearing::default(),
                camera: Camera::new(Vec3::Y, Vec3::new(0.0, 1.0, -1.0)),
                time: 0.0,
                clock: 0.0,
                stands_still: false,
                orders: Vec::new(),
                paused: false,
            }
        }

        /// What is heard after some time.
        fn after(&mut self, seconds: f32) -> (Vec<Told>, Echo) {
            let steps = (seconds * 50.0).round().max(1.0);
            let mut heard = None;
            for _ in 0..steps as usize {
                self.clock += seconds / steps;
                if !self.stands_still {
                    self.time += seconds / steps;
                }
                let around = Around {
                    document: &self.document,
                    mixer: &self.document.mixer,
                    physics: self.physics.as_ref(),
                    camera: self.camera,
                    time: self.time,
                    clock: self.clock,
                    moves: Moves::Game,
                    is_shown: false,
                    following: None,
                };
                let orders = std::mem::take(&mut self.orders);
                heard = Some(self.hearing.listen(&around, orders, self.paused));
            }
            heard.unwrap()
        }

        fn one(&mut self, seconds: f32) -> Told {
            let (told, _) = self.after(seconds);
            assert_eq!(told.len(), 1, "{told:?}");
            told[0]
        }
    }

    fn sound(place: Vec3) -> Object {
        let mut object = Object::new(Shape::Sound);
        object.position = place;
        object.sound = Some(ObjectSound {
            sound: Some(7),
            attenuation: Attenuation {
                falloff: 18.0,
                ..Attenuation::default()
            },
            ..ObjectSound::default()
        });
        object
    }

    fn wall(z: f32) -> Object {
        let mut wall = Object::new(Shape::Cube);
        wall.position = Vec3::new(0.0, 1.0, z);
        wall.scale = Vec3::new(8.0, 8.0, 0.2);
        wall.body = Body::Fixed;
        wall
    }

    #[test]
    fn a_sound_gets_quieter_with_the_distance_and_comes_from_its_side() {
        let mut test = Test::new(vec![sound(AHEAD)]);
        let heard = test.one(0.1);
        assert!((heard.volume - 0.5).abs() < 0.01, "{heard:?}");
        let place = heard.place.unwrap();
        assert!(place.side.abs() < 0.01 && place.clear_to < CLEAR);
        test.document.objects[0].position = Vec3::new(10.0, 1.0, 0.0);
        test.physics = Physics::new(&test.document, &Library::new());
        let place = test.one(0.1).place.unwrap();
        assert!(place.side > 0.7, "{place:?}");
        test.document.objects[0].sound.as_mut().unwrap().everywhere = true;
        let heard = test.one(0.1);
        assert!(heard.volume == 1.0 && heard.place.is_none());
        test.document.objects[0].hidden = true;
        assert!(test.after(0.1).0.is_empty());
    }

    #[test]
    fn a_wall_makes_it_quieter_and_duller_little_by_little() {
        let mut open = Test::new(vec![sound(AHEAD)]);
        let open = open.one(0.1);
        let mut test = Test::new(vec![sound(AHEAD), wall(-5.0)]);
        // What is behind a wall from the start is so at once.
        let behind = test.one(0.02);
        assert!(behind.volume < 0.7 * open.volume, "{behind:?}");
        let clear = |heard: &Told| heard.place.unwrap().clear_to;
        assert!(clear(&behind) < 0.3 * clear(&open));
        // A camera that comes around the corner hears it over a moment.
        test.camera = Camera::new(Vec3::new(9.0, 1.0, -10.0), AHEAD);
        let soon = test.one(0.14).volume;
        let later = test.one(1.0).volume;
        assert!(soon > behind.volume && soon < later, "{soon} {later}");
        assert!((later - 1.0 + 8.0 / 18.0).abs() < 0.01, "{later}");
        // One that goes through walls doesn't care.
        let mut test = Test::new(vec![sound(AHEAD), wall(-5.0)]);
        let own = test.document.objects[0].sound.as_mut().unwrap();
        own.attenuation.walls = 0.0;
        assert_eq!(test.one(0.1).volume, open.volume);
    }

    #[test]
    fn what_breaks_is_heard_then_if_its_sound_does_not_start_by_itself() {
        let mut glass = wall(-10.0);
        glass.sound = sound(AHEAD).sound;
        glass.sound.as_mut().unwrap().starts = false;
        glass.breaks = Some(crate::fracture::Breaks::default());
        let mut test = Test::new(vec![glass]);
        assert!(test.after(0.1).0.is_empty());
        let physics = test.physics.as_mut().unwrap();
        physics.explode(AHEAD, 3.0);
        physics.advance(0.1);
        // Besides the explosion and the concrete, which are always heard.
        let sounds: Vec<u32> = test.after(0.1).0.iter().map(|told| told.sound).collect();
        assert!(sounds.contains(&7) && sounds.len() == 3, "{sounds:?}");
    }

    #[test]
    fn a_thing_is_not_in_its_own_way() {
        let mut radio = wall(-10.0);
        radio.sound = sound(AHEAD).sound;
        let mut test = Test::new(vec![radio]);
        let heard = test.one(0.1);
        assert!((heard.volume - 0.5).abs() < 0.01, "{heard:?}");
    }

    #[test]
    fn a_volume_echoes_and_keeps_out_what_is_outside() {
        let mut room = Object::new(Shape::Volume);
        room.position = Vec3::Y;
        room.scale = Vec3::splat(6.0);
        let settings = room.volume.as_mut().unwrap();
        settings.echo = Some(Echo::PLACES[3].1);
        settings.outside = Some(1.0);
        let mut test = Test::new(vec![sound(AHEAD), room, sound(Vec3::new(0.0, 1.0, -2.0))]);
        let (told, echo) = test.after(0.1);
        assert!((echo.amount - Echo::PLACES[3].1.amount).abs() < 1e-3);
        assert!((told[0].volume - 0.5 * (1.0 - MUFFLED)).abs() < 0.01);
        assert!(told[1].volume > 0.9);
        test.camera = Camera::new(Vec3::new(0.0, 1.0, 50.0), AHEAD);
        let (_, echo) = test.after(0.1);
        assert_eq!(echo.amount, 0.0);
    }

    #[test]
    fn scripts_start_fade_and_stop() {
        let mut quiet = sound(AHEAD);
        quiet.sound.as_mut().unwrap().starts = false;
        let mut test = Test::new(vec![quiet]);
        assert!(test.after(0.1).0.is_empty());
        test.orders = vec![Order::Start(OWN), Order::Pitch(OWN, 2.0)];
        let first = test.one(0.1);
        assert_eq!(first.pitch, 2.0);
        // Starting it again is a new sound.
        test.orders = vec![Order::Start(OWN)];
        let second = test.one(0.1);
        assert!(second.number != first.number);
        test.orders = vec![Order::Stop(OWN, 0.0)];
        assert!(test.after(0.1).0.is_empty());

        test.orders = vec![Order::Play(1, 7, At::Everywhere), Order::Fade(1, 0.5, 1.0)];
        let heard = test.one(0.5);
        assert!((heard.volume - 0.75).abs() < 0.03, "{heard:?}");
        assert!((test.one(1.0).volume - 0.5).abs() < 1e-3);
        test.orders = vec![Order::Stop(1, 1.0)];
        assert!((test.one(0.5).volume - 0.25).abs() < 0.03);
        assert!(test.after(1.0).0.is_empty());
        assert!(test.hearing.news.contains(&(1, false)));
    }

    #[test]
    fn what_a_script_plays_at_an_object_moves_along_and_outlives_it() {
        let mut box_ahead = wall(-10.0);
        box_ahead.body = Body::None;
        let mut test = Test::new(vec![box_ahead]);
        test.orders = vec![Order::Play(1, 7, At::Object(0))];
        let near = test.one(0.1);
        test.document.objects[0].position.z = -20.0;
        let far = test.one(0.1);
        assert!(far.volume < near.volume);
        test.document.objects[0].hidden = true;
        let after = test.one(0.1);
        assert_eq!((after.volume, after.number), (far.volume, near.number));
    }

    #[test]
    fn a_fade_that_is_asked_for_in_every_step_ends() {
        let mut test = Test::new(Vec::new());
        test.orders = vec![Order::Play(1, 7, At::Everywhere)];
        test.one(0.1);
        for _ in 0..30 {
            test.orders = vec![Order::Stop(1, 1.0)];
            test.after(0.05);
        }
        assert!(test.after(0.05).0.is_empty());
    }

    #[test]
    fn a_slow_fade_stays_slow_after_the_volume_was_set() {
        for before in [0.0, 0.1] {
            let mut test = Test::new(Vec::new());
            test.orders = vec![
                Order::Play(1, 7, At::Everywhere),
                Order::Fade(1, 0.5, before),
            ];
            assert!((test.one(0.5).volume - 0.5).abs() < 1e-3);
            test.orders = vec![Order::Stop(1, 2.0)];
            let half = test.one(1.0).volume;
            assert!((half - 0.25).abs() < 0.02, "{half}");
        }
    }

    #[test]
    fn a_camera_inside_of_something_hears_what_is_outside() {
        let mut head = wall(0.0);
        head.scale = Vec3::ONE;
        let mut test = Test::new(vec![sound(AHEAD), head]);
        assert!((test.one(0.1).volume - 0.5).abs() < 0.01);
    }

    #[test]
    fn what_repeats_out_of_reach_takes_no_place() {
        let mut test = Test::new(vec![sound(Vec3::new(0.0, 1.0, -50.0))]);
        assert_eq!(test.one(0.1).volume, 0.0);
        Arc::make_mut(&mut test.document.sounds[0]).repeats = true;
        assert!(test.after(0.1).0.is_empty());
        test.camera = Camera::new(Vec3::new(0.0, 1.0, -40.0), AHEAD);
        assert!(test.one(0.1).volume > 0.0);
    }

    #[test]
    fn a_game_that_nobody_hears_knows_when_sounds_end() {
        let file = crate::speakers::tests::write_tone("unheard.wav", 0.5);
        let mut test = Test::new(Vec::new());
        Arc::make_mut(&mut test.document.sounds[0]).file = file.clone();
        let mut unheard = Unheard::new(&test.document);
        for order in [
            Order::Play(1, 7, At::Everywhere),
            Order::Play(2, 7, At::Everywhere),
            Order::Repeat(2, true),
        ] {
            unheard.follow(&test.document, order, 1.0);
        }
        assert!(unheard.over(1.4).is_empty());
        assert_eq!(unheard.over(1.6), [(1, false)]);
        // Said in every step.
        for step in 0..5 {
            let now = 2.0 + step as f32 * 0.1;
            unheard.follow(&test.document, Order::Stop(2, 1.0), now);
        }
        assert_eq!(unheard.over(3.0), [(2, false)]);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn music_keeps_its_beat_without_speakers() {
        let mut music = music::Music::default();
        let calm = music.sections[0].id;
        let fight = music.add_section().unwrap();
        music.sections[1].name = "Fight".into();
        let mut test = Test::new(Vec::new());
        let mut asset = (*test.document.sounds[0]).clone();
        (asset.id, asset.name, asset.music) = (8, "Chase".into(), Some(music));
        asset.file = Default::default();
        test.document.sounds.push(Arc::new(asset));
        let mut unheard = Unheard::new(&test.document);
        let place = |unheard: &mut Unheard, now: f32| {
            unheard.over(now);
            unheard.beats(&test.document, now)[0].2
        };
        unheard.follow(&test.document, Order::Play(1, 8, At::Everywhere), 1.0);
        // Two beats in a second.
        let now = place(&mut unheard, 3.25);
        assert!(
            now.section == calm && (now.beat - 4.5).abs() < 0.1,
            "{now:?}"
        );
        let go = Order::Set(1, word(SECTION), Value::Word(word("fight")));
        unheard.follow(&test.document, go, 3.25);
        assert_eq!(place(&mut unheard, 4.9).section, calm);
        let now = place(&mut unheard, 5.1);
        assert!(now.section == fight && now.start == 8.0, "{now:?}");
        // What is said at the start says where it starts, as it does with speakers.
        unheard.follow(&test.document, Order::Play(1, 8, At::Everywhere), 6.0);
        unheard.follow(&test.document, go, 6.0);
        let now = place(&mut unheard, 6.1);
        assert!(now.section == fight && now.start == 0.0, "{now:?}");
        // Twice as fast, as a script wants it.
        unheard.follow(&test.document, Order::Pitch(1, 2.0), 6.1);
        let then = place(&mut unheard, 7.1);
        assert!((then.beat - now.beat - 4.0).abs() < 0.01, "{then:?}");
        // Also in a cue.
        let mut cue = SoundAsset::of_cue("Cue".into(), Cue::of_sounds(&[8]), None);
        cue.id = 9;
        test.document.sounds.push(Arc::new(cue));
        unheard.follow(&test.document, Order::Play(1, 9, At::Everywhere), 8.0);
        unheard.follow(&test.document, go, 8.0);
        let (_, sound, now) = unheard.beats(&test.document, 8.5)[0];
        assert_eq!((sound, now.section), (8, fight));
    }

    #[test]
    fn music_out_of_reach_goes_on() {
        let mut music = music::Music::default();
        music.sections[0].bars = 1;
        let second = music.add_section().unwrap();
        music.sections[0].then = music::Then::Goes(second);
        let third = music.add_section().unwrap();
        music.sections[2].name = "Third".into();
        let mut test = Test::new(vec![sound(AHEAD)]);
        let own = Arc::make_mut(&mut test.document.sounds[0]);
        (own.file, own.music) = (Default::default(), Some(music));
        test.document.objects[0].position = Vec3::new(0.0, 1.0, -200.0);
        test.physics = Physics::new(&test.document, &Library::new());
        // Nobody hears it, and it goes from the first section to the next.
        assert!(test.after(3.0).0.is_empty());
        let (_, _, place) = *test.hearing.beats.last().unwrap();
        assert!(
            place.section == second && (place.beat - 6.0).abs() < 0.1,
            "{place:?}"
        );
        let go = Order::Set(OWN, word(SECTION), Value::Word(word("third")));
        test.orders = vec![go];
        test.after(1.5);
        // It starts there when somebody comes closer.
        test.camera.position = Vec3::new(0.0, 1.0, -199.0);
        let told = test.one(0.02);
        let place = told.music.unwrap();
        assert!(place.section == third && place.start == 8.0, "{place:?}");

        // One that ends and repeats starts again out there.
        let own = Arc::make_mut(&mut test.document.sounds[0]);
        let music = own.music.as_mut().unwrap();
        music.sections[2].then = music::Then::Ends;
        (own.repeats, own.plays_in_pause) = (true, true);
        let length = own.music.as_ref().unwrap().sections[2].bars as f32 * 2.0;
        test.camera.position = Vec3::Y;
        test.orders = vec![Order::Start(OWN), go];
        test.after(length + 1.0);
        test.camera.position = Vec3::new(0.0, 1.0, -199.0);
        let place = test.one(0.02).music.unwrap();
        assert!((place.beat - 2.0).abs() < 0.2, "{place:?}");
        // And it goes on in a pause.
        test.camera.position = Vec3::Y;
        (test.paused, test.stands_still) = (true, true);
        test.after(1.0);
        test.camera.position = Vec3::new(0.0, 1.0, -199.0);
        let place = test.one(0.02).music.unwrap();
        assert!((place.beat - 4.0).abs() < 0.2, "{place:?}");
    }

    #[test]
    fn a_new_start_forgets_what_was_hit() {
        let mut synth = Cue::first_synth();
        let trigger = crate::synth::SynthKind::Trigger {
            name: "Bang".into(),
        };
        synth.add(CueKind::Synth(trigger), [0.0; 2]);
        let mut test = with_cue(synth);
        let hit = Order::Hit(OWN, hit_word("Bang"));
        test.orders = vec![hit, Order::Set(OWN, word("Speed"), Value::Number(2.0))];
        test.after(0.1);
        assert_eq!(test.hearing.values[&OWN].len(), 2);
        test.orders = vec![Order::Start(OWN)];
        test.after(0.1);
        // What was set stays.
        assert_eq!(test.hearing.values[&OWN].len(), 1);
        // A hit right after the start is for the new one.
        test.orders = vec![Order::Start(OWN), hit];
        test.after(0.1);
        assert_eq!(test.hearing.values[&OWN].len(), 2);
    }

    #[test]
    fn a_synth_is_one_sound_of_its_object() {
        let mut test = with_cue(Cue::first_synth());
        let plain = Test::new(vec![sound(AHEAD)]).one(0.1);
        // It goes on by itself, so it starts with the scene and never ends.
        let told = test.one(3.0);
        assert_eq!((told.sound, told.place), (8, plain.place));
        assert_eq!(told.volume, plain.volume);
        test.orders = vec![Order::Stop(OWN, 0.0)];
        assert!(test.after(0.2).0.is_empty());
    }

    #[test]
    fn a_pause_stops_all_but_what_goes_on() {
        let mut test = Test::new(vec![sound(AHEAD)]);
        test.paused = true;
        assert!(test.one(0.1).paused);
        Arc::make_mut(&mut test.document.sounds[0]).plays_in_pause = true;
        assert!(!test.one(0.1).paused);
    }

    #[test]
    fn buttons_are_heard_in_a_pause() {
        let mut test = Test::new(vec![sound(AHEAD)]);
        test.paused = true;
        let click = test.document.sounds[0].id;
        test.orders = vec![Order::Play(INTERFACE, click, At::Everywhere)];
        let (told, _) = test.after(0.1);
        let waits: Vec<_> = told.iter().map(|told| told.paused).collect();
        assert_eq!(waits, [false, true]);
    }

    /// Sounds in the same group, each further away, where the group has room for two.
    fn crowd() -> Test {
        let objects = [-2.0, -4.0, -6.0].map(|z| sound(Vec3::new(0.0, 1.0, z)));
        let mut test = Test::new(objects.to_vec());
        for own in &mut test.document.objects {
            own.sound.as_mut().unwrap().group = Some(4);
        }
        Arc::make_mut(&mut test.document.sounds[0]).repeats = true;
        test.group().at_once = 2;
        test
    }

    impl Test {
        fn group(&mut self) -> &mut crate::mixer::Group {
            let mixer = Arc::make_mut(&mut self.document.mixer);
            if mixer.groups.len() == 1 {
                *mixer = Mixer::starter();
            }
            mixer.group_mut(4).unwrap()
        }

        /// The places of the objects that are heard.
        fn heard(&mut self, seconds: f32) -> Vec<usize> {
            self.after(seconds);
            let playing = self.hearing.playing().iter();
            let heard = playing.filter(|known| known.fate.is_heard());
            let objects = heard.map(|known| match known.at {
                At::Object(index) => index,
                _ => usize::MAX,
            });
            let mut objects: Vec<_> = objects.collect();
            objects.sort_unstable();
            objects
        }
    }

    #[test]
    fn a_full_group_leaves_out_the_right_ones() {
        let mut test = crowd();
        assert_eq!(test.heard(0.1), [0, 1]);
        let fates: Vec<_> = (test.hearing.playing().iter())
            .map(|known| known.fate)
            .collect();
        assert!(fates.contains(&Fate::NoRoom(4)), "{fates:?}");
        // From the other side, the others are louder.
        test.camera = Camera::new(Vec3::new(0.0, 1.0, -9.0), AHEAD);
        assert_eq!(test.heard(0.1), [1, 2]);
        test.group().when_full = WhenFull::OldestStops;
        assert_eq!(test.heard(0.1), [1, 2]);
        test.group().when_full = WhenFull::NewDontStart;
        test.camera = Camera::new(Vec3::Y, AHEAD);
        assert_eq!(test.heard(0.1), [1, 2], "those that play stay");
        // All are in the one around it too, which has its own limit.
        test.group().at_once = 9;
        assert_eq!(test.heard(0.1), [0, 1, 2]);
        Arc::make_mut(&mut test.document.mixer).groups[0].at_once = 1;
        assert_eq!(test.heard(0.1).len(), 1);
    }

    #[test]
    fn what_is_more_important_stays() {
        let mut test = crowd();
        let mut call = (*test.document.sounds[0]).clone();
        (call.id, call.priority) = (8, 9.0);
        test.document.sounds.push(Arc::new(call));
        test.document.objects[2].sound.as_mut().unwrap().sound = Some(8);
        assert_eq!(test.heard(0.1), [0, 2]);
    }

    #[test]
    fn what_is_left_out_goes_on_or_is_over() {
        let mut test = crowd();
        test.heard(1.0);
        test.group().at_once = 3;
        let (told, _) = test.after(0.1);
        let last = told.iter().find(|told| told.number == 3).unwrap();
        assert!((last.from - 1.0).abs() < 0.1, "{last:?}");
        // Music goes on in a pause, also while there is no room for it.
        let mut test = crowd();
        Arc::make_mut(&mut test.document.sounds[0]).plays_in_pause = true;
        test.heard(0.1);
        (test.paused, test.stands_still) = (true, true);
        test.heard(1.0);
        test.group().at_once = 3;
        let (told, _) = test.after(0.1);
        let last = told.iter().find(|told| told.number == 3).unwrap();
        assert!((last.from - 1.1).abs() < 0.1, "{last:?}");
        // One that doesn't repeat can't come back in its middle.
        let mut test = crowd();
        Arc::make_mut(&mut test.document.sounds[0]).repeats = false;
        assert_eq!(test.heard(0.1), [0, 1]);
        assert_eq!(test.hearing.playing().len(), 3, "the list still has it");
        test.group().at_once = 3;
        assert_eq!(test.heard(1.5), [0, 1]);
        assert_eq!(test.hearing.playing().len(), 2);
    }

    #[test]
    fn muted_sounds_go_on_without_taking_a_place() {
        let mut test = crowd();
        test.group().at_once = 3;
        test.document.objects[0].sound.as_mut().unwrap().group = Some(1);
        test.group().muted = true;
        assert_eq!(test.heard(0.1), [0]);
        let (told, _) = test.after(0.1);
        assert_eq!(told.len(), 3);
        assert_eq!(told.iter().filter(|told| told.volume == 0.0).count(), 2);
        test.group().muted = false;
        test.group().solo = true;
        assert_eq!(test.heard(0.1), [1, 2]);
        let first = test.hearing.playing()[0];
        assert_eq!(first.fate, Fate::NotInSolo);
    }

    #[test]
    fn scripts_fade_groups() {
        let mut test = crowd();
        test.orders = vec![Order::Group(4, 0.0, 1.0)];
        test.after(0.5);
        let now = test.hearing.groups[&4].volume;
        assert!((now - 0.5).abs() < 0.05, "{now}");
        let kept = test.hearing.take_groups(Vec::new());
        test.hearing.clear();
        test.hearing.keep_groups(kept);
        test.after(1.0);
        assert_eq!(test.hearing.groups[&4].volume, 0.0);
        // Again from where this scene started.
        test.hearing.restart();
        assert!((test.hearing.groups[&4].volume - 0.5).abs() < 0.05);
        test.hearing.clear();
        assert!(test.hearing.groups.is_empty());
    }

    /// A file that lasts ten meters, and a cue on the object.
    fn with_cue(cue: Cue) -> Test {
        let mut test = Test::new(vec![sound(AHEAD)]);
        let mut asset = (*test.document.sounds[0]).clone();
        (asset.id, asset.name, asset.cue) = (8, "Cue".into(), Some(cue));
        asset.file = Default::default();
        test.document.sounds.push(Arc::new(asset));
        test.document.objects[0].sound.as_mut().unwrap().sound = Some(8);
        test.document.check_sounds().unwrap();
        test
    }

    /// The hum goes through one node.
    fn hum_through(kind: CueKind) -> Cue {
        let mut cue = Cue::of_sounds(&[7]);
        let hum = cue.nodes[1].id;
        let node = cue.add(kind, [0.0; 2]).unwrap();
        cue.connect(node, 0, Some(hum)).unwrap();
        cue.connect(OUTPUT, 0, Some(node)).unwrap();
        cue
    }

    #[test]
    fn a_cue_comes_from_its_object_and_hears_its_script() {
        let mut cue = hum_through(CueKind::Switch);
        let ground = CueKind::Parameter {
            name: "Ground".into(),
            choices: vec!["Stone".into(), "Grass".into()],
            value: 0.0,
            limits: None,
        };
        let ground = cue.add(ground, [0.0; 2]).unwrap();
        let (hum, switch) = (cue.nodes[1].id, cue.nodes[2].id);
        cue.connect_by(switch, Some(ground)).unwrap();
        cue.connect(switch, 0, None).unwrap();
        cue.node_mut(switch).unwrap().inputs.push(CueInput {
            from: Some(hum),
            value: 1.0,
        });
        cue.node_mut(switch).unwrap().inputs.remove(1);
        let mut test = with_cue(cue);
        // Nothing is on stone.
        assert!(test.after(0.1).0.is_empty());
        let plain = Test::new(vec![sound(AHEAD)]).one(0.1);
        test.orders = vec![
            Order::Set(OWN, word("Ground"), Value::Word(word("Grass"))),
            Order::Start(OWN),
        ];
        let told = test.one(0.1);
        assert_eq!((told.sound, told.place), (7, plain.place));
        assert_eq!(told.volume, plain.volume);
        assert_eq!(test.hearing.playing()[0].sound, 8);
        // A script gives it less volume, and another sound has its own ground.
        test.orders = vec![
            Order::Fade(OWN, 0.5, 0.0),
            Order::Play(5, 8, At::Everywhere),
        ];
        assert!((test.one(0.1).volume - plain.volume * 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_part_of_a_cue_has_its_own_attenuation() {
        let far = CueKind::Attenuation {
            attenuation: Some(3),
        };
        let mut test = with_cue(Cue::default());
        let settings = Attenuation {
            falloff: 1000.0,
            ..Attenuation::default()
        };
        let shared = crate::sounds::AttenuationAsset {
            id: 3,
            name: "Far".into(),
            settings,
            folder: None,
        };
        test.document.attenuations.push(Arc::new(shared));
        Arc::make_mut(&mut test.document.sounds[1]).cue = Some(hum_through(far));
        test.document.objects[0].position = Vec3::new(0.0, 1.0, -200.0);
        test.physics = Physics::new(&test.document, &Library::new());
        let told = test.one(0.1);
        assert!(told.volume > 0.7, "{}", told.volume);
        assert_eq!(test.hearing.playing()[0].distance, Some(200.0));
        assert_eq!(test.hearing.playing()[0].fate, Fate::Heard);
        // Also in a cue that is in another.
        let mut outer = (*test.document.sounds[1]).clone();
        (outer.id, outer.cue) = (9, Some(Cue::of_sounds(&[8])));
        test.document.sounds.push(Arc::new(outer));
        test.orders = vec![Order::Play(5, 9, At::Object(0))];
        let (told, _) = test.after(0.1);
        assert_eq!(told.len(), 2);
        assert!(told.iter().all(|told| told.volume > 0.7), "{told:?}");
    }

    #[test]
    fn a_cue_that_plays_in_a_pause_goes_on() {
        let delay = CueKind::Delay { from: 0.5, to: 0.5 };
        let mut test = with_cue(hum_through(delay));
        test.after(0.1);
        (test.paused, test.stands_still) = (true, true);
        assert!(test.after(1.0).0.is_empty());
        Arc::make_mut(&mut test.document.sounds[1]).plays_in_pause = true;
        assert_eq!(test.after(1.0).0.len(), 1);
    }

    #[test]
    fn what_comes_closer_is_higher_with_doppler() {
        let mut test = with_cue(hum_through(CueKind::Doppler { amount: 1.0 }));
        test.document.objects[0].position.z = -12.0;
        assert!((test.one(0.5).pitch - 1.0).abs() < 1e-3);
        // At 20 meters in a second.
        let mut pitch = 1.0;
        for _ in 0..20 {
            test.camera.position.z -= 0.4;
            pitch = test.one(0.02).pitch;
        }
        assert!(pitch > 1.04 && pitch < 1.07, "{pitch}");
        for _ in 0..25 {
            test.camera.position.z += 0.4;
            pitch = test.one(0.02).pitch;
        }
        assert!(pitch < 0.97 && pitch > 0.9, "{pitch}");
        // One that is somewhere else at once has no such speed.
        test.camera.position.z = -9.0;
        let before = pitch;
        assert!((test.one(0.02).pitch - before).abs() < 0.02);
    }

    #[test]
    fn an_attenuation_can_have_doppler_without_a_cue() {
        let mut test = Test::new(vec![sound(AHEAD)]);
        let own = test.document.objects[0].sound.as_mut().unwrap();
        own.attenuation.doppler = 1.0;
        let mut pitch = test.one(0.1).pitch;
        assert_eq!(pitch, 1.0);
        for _ in 0..15 {
            test.camera.position.z -= 0.4;
            pitch = test.one(0.02).pitch;
        }
        assert!(pitch > 1.04 && pitch < 1.07, "{pitch}");
    }

    #[test]
    fn birds_sing_around_the_camera() {
        let mut test = Test::new(vec![sound(Vec3::ZERO)]);
        let own = test.document.objects[0].sound.as_mut().unwrap();
        own.attenuation.size = [20.0; 3];
        own.around = Some(crate::sounds::Ambience {
            wait: [0.5, 1.0],
            distance: [3.0, 6.0],
            above: 2.0,
        });
        test.camera.position = Vec3::new(5.0, 1.0, 5.0);
        // Nobody says when a file ends here, so all of them stay.
        let (told, _) = test.after(10.0);
        assert!((9..=21).contains(&told.len()), "{}", told.len());
        for live in test.hearing.live.iter().filter(|live| live.script == 0) {
            let way = live.place.0 - test.camera.position;
            let far = way.with_y(0.0).length();
            assert!((2.99..=6.01).contains(&far) && (0.0..=2.0).contains(&way.y));
        }
        assert!(told.iter().any(|told| told.place.unwrap().side > 0.2));
        assert!(told.iter().any(|told| told.place.unwrap().side < -0.2));
        // None start where it isn't heard.
        let count = test.hearing.live.len();
        test.camera.position.x = 500.0;
        test.after(5.0);
        assert_eq!(test.hearing.live.len(), count);
    }

    #[test]
    fn far_birds_are_heard_and_know_what_scripts_say() {
        let mut cue = Cue::of_sounds(&[7]);
        let size = CueKind::Parameter {
            name: "Size".into(),
            choices: Vec::new(),
            value: 0.0,
            limits: None,
        };
        let size = cue.add(size, [0.0; 2]);
        let blend = cue.add(CueKind::Blend, [0.0; 2]).unwrap();
        cue.connect_by(blend, size).unwrap();
        let hum = cue.nodes[1].id;
        cue.connect(blend, 1, Some(hum)).unwrap();
        cue.connect(OUTPUT, 0, Some(blend)).unwrap();
        let mut test = with_cue(cue);
        let own = test.document.objects[0].sound.as_mut().unwrap();
        own.attenuation.size = [20.0; 3];
        own.around = Some(crate::sounds::Ambience {
            wait: [0.5, 1.0],
            distance: [60.0, 90.0],
            above: 0.0,
        });
        test.orders = vec![Order::Set(OWN, word("Size"), Value::Number(20.0))];
        let (told, _) = test.after(5.0);
        assert!(!told.is_empty() && told.iter().all(|told| told.volume > 0.4));
        assert!(test.hearing.live.iter().all(|live| live.told_as() == OWN));
    }

    #[test]
    fn endless_sounds_of_moments_do_not_pile_up() {
        let mut test = with_cue(hum_through(CueKind::Loop { times: 0 }));
        test.document.objects.clear();
        for number in 0..4 {
            let at = At::Place(AHEAD);
            test.orders = vec![
                Order::Play(MOMENTS + number, 8, at),
                Order::Play(MOMENTS + 100 + number, 7, at),
            ];
            test.after(0.1);
        }
        let count = |test: &Test, sound| {
            let live = test.hearing.live.iter();
            live.filter(|live| live.sound == sound && !live.said.ends)
                .count()
        };
        assert_eq!((count(&test, 8), count(&test, 7)), (1, 4));
        // The viewport stops, and only what ends by itself may go on.
        test.hearing.fade_away(&test.document);
        assert_eq!((count(&test, 8), count(&test, 7)), (0, 4));
    }

    #[test]
    fn an_endless_sound_around_the_camera_ends_with_its_object() {
        let mut test = with_cue(hum_through(CueKind::Loop { times: 0 }));
        let own = test.document.objects[0].sound.as_mut().unwrap();
        own.around = Some(crate::sounds::Ambience {
            wait: [0.5, 0.5],
            distance: [2.0, 5.0],
            above: 0.0,
        });
        test.after(3.0);
        let count = |test: &Test| {
            let live = test.hearing.live.iter();
            live.filter(|live| live.given.is_some() && !live.said.ends)
                .count()
        };
        assert_eq!(count(&test), 1);
        test.orders = vec![Order::Stop(OWN, 0.0)];
        test.after(1.0);
        test.after(1.0);
        assert_eq!(count(&test), 0);
    }

    #[test]
    fn a_preview_plays_the_last_key_and_not_those_that_are_jumped_over() {
        use crate::{
            animation::{Easing, Key, Property, Track},
            editor::{Below, Command},
            timeline::Action,
        };
        let mut editor = Editor::new(None, None);
        editor.document.sounds = Test::new(Vec::new()).document.sounds;
        let clip = editor.document.add_clip();
        (
            editor.document.clips[0].length,
            editor.document.clips[0].repeats,
        ) = (1.0, false);
        let keys = [0.5, 1.0].map(|time| Key {
            time,
            value: Vec3::new(7.0, 1.0, 0.0),
            easing: Easing::Hold,
        });
        editor.document.objects[1].tracks.push(Track {
            clip,
            property: Property::Sound,
            keys: keys.to_vec(),
        });
        editor.open_below(Below::Animation);
        editor.go_to_time(0.95);
        editor.run_now(Command::Animate(Action::Preview));
        for _ in 0..3 {
            editor.advance(0.03);
            editor.hear();
        }
        assert!(!editor.timeline.playing);
        assert_eq!(editor.hearing.moments.last, 1);
        // Characters move, so sounds are heard, and somebody uses the ruler.
        editor.document.clips[0].repeats = true;
        editor.preview_characters(true);
        for time in [0.8, 0.7, 0.2, 0.9] {
            editor.go_to_time(time);
            editor.hear();
        }
        assert_eq!(editor.hearing.moments.last, 1);
    }
}
