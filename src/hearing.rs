//! Works out what is heard while a scene plays: which sounds, and how they reach the camera through
//! the air, walls and the echo of a place. speakers.rs plays the result.

use std::collections::{HashMap, HashSet};

use glam::{Quat, Vec3};

use crate::{
    animation::Moves,
    camera::Camera,
    document::Document,
    editor::{Editor, Level, Play},
    game::Game,
    physics::Physics,
    sounds::{Attenuation, CLEAR, Echo, dulled},
    speakers::{self, Heard, Placed, Speakers},
    volumes::Volume,
};

/// How long it takes until a sound is quieter behind a wall, in seconds.
const AROUND_A_CORNER: f32 = 0.2;
/// How often each sound looks if a wall is in the way, in seconds.
const LOOKS: f32 = 0.1;
/// How much quieter a sound is that is fully muffled. It gets duller too.
const MUFFLED: f32 = 0.6;
/// The sound that an object has in the inspector, for scripts. Its index is added to this.
pub const OWN: u32 = 1 << 31;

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
}

impl Order {
    fn number(&self) -> u32 {
        match *self {
            Self::Play(number, ..)
            | Self::Start(number)
            | Self::Fade(number, ..)
            | Self::Pitch(number, _)
            | Self::Repeat(number, _)
            | Self::Stop(number, _) => number,
        }
    }
}

/// What scripts said about a sound.
#[derive(Clone, Copy, Debug)]
struct Said {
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
    /// It came to its end. Only the sound of an object is kept then, so that it doesn't start again.
    is_over: bool,
}

/// Everything that has to do with where sounds are.
pub struct Around<'a> {
    pub document: &'a Document,
    pub physics: Option<&'a Physics>,
    pub camera: Camera,
    /// In seconds since the scene started to play.
    pub time: f32,
    /// What the camera follows. It is between the camera and everything, and blocks nothing.
    pub following: Option<usize>,
}

impl Around<'_> {
    /// Where an object is now.
    fn place(&self, index: usize) -> Option<(Vec3, Quat)> {
        let object = self.document.objects.get(index)?;
        let physics = self.physics;
        if let Some(place) = physics.and_then(|physics| physics.shown_at(index, self.time)) {
            let now = physics.and_then(|physics| physics.place_now(index));
            return Some((place, now.map_or(object.turn(), |(_, turn)| turn)));
        }
        let posed = self.document.posed(object, Moves::Game, self.time);
        let (_, turn, place) = posed
            .transform_at(self.time)
            .to_scale_rotation_translation();
        Some((place, turn))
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
    repeats: bool,
    volume: f32,
    pitch: f32,
    paused: bool,
    place: Option<Placed>,
}

/// The sounds of a scene that plays, and the one that the assets play.
#[derive(Default)]
pub struct Hearing {
    speakers: Speakers,
    live: Vec<Live>,
    /// What scripts said about the sounds of objects, and if they play. It stays while the object is
    /// hidden.
    own: HashMap<u32, (Option<bool>, Said)>,
    last: u64,
    time: f32,
    /// The sound that the assets play, and its number.
    preview: Option<(u32, u64)>,
    /// What started or stopped since a script was told.
    news: Vec<(u32, bool)>,
}

impl Hearing {
    /// Forgets the sounds of the scene, before it plays and after.
    pub fn clear(&mut self) {
        self.live.clear();
        self.own.clear();
        self.news.clear();
        self.time = 0.0;
        self.speakers.try_again();
    }

    fn new_number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub fn previews(&self, sound: u32) -> bool {
        self.preview.is_some_and(|(id, _)| id == sound)
    }

    pub fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// How far the sound is that the assets play, in seconds.
    pub fn preview_time(&self) -> Option<f32> {
        self.speakers.position(self.preview?.1)
    }

    /// Plays a sound as it is in its file, or stops it.
    pub fn preview(&mut self, sound: Option<u32>) {
        self.speakers.try_again();
        let number = self.new_number();
        self.preview = sound.map(|sound| (sound, number));
    }

    fn follow_order(&mut self, document: &Document, order: Order) {
        let script = order.number();
        let is_own = script >= OWN;
        if let Order::Play(script, sound, at) = order {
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
            Order::Play(..) | Order::Start(_) => {}
        };
        if is_own {
            let (plays, said) = self.own.entry(script).or_insert((None, Said::NOTHING));
            match order {
                Order::Start(_) => {
                    let object = document.objects.get((script - OWN) as usize);
                    let starts = object.and_then(|object| object.sound.as_ref());
                    if starts.is_some() {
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

    /// What is heard now, and the echo of the place.
    fn listen(&mut self, around: &Around, orders: Vec<Order>, paused: bool) -> (Vec<Told>, Echo) {
        let document = around.document;
        for order in orders {
            self.follow_order(document, order);
        }
        self.follow_objects(document);
        let passed = (around.time - self.time).max(0.0);
        self.time = around.time;
        // Also while it doesn't play, for when it starts.
        for (_, said) in self.own.values_mut() {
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
            live.said.go_on(passed);
            let stays = !live.said.ends || live.said.volume > 0.0;
            let is_there = document.sound(live.sound).is_some();
            if !stays || !is_there {
                news.push((live.script, false));
            }
            stays && is_there
        });
        let usual = Attenuation::default();
        let told = self.live.iter_mut().filter_map(|live| {
            let asset = document.sound(live.sound)?;
            let object = match live.at {
                At::Object(index) => document.objects.get(index),
                _ => None,
            };
            let own = object.and_then(|object| object.sound.as_ref());
            let own = own.filter(|_| live.script >= OWN);
            let attenuation = match (own, live.at) {
                (Some(own), _) => document.attenuation_of(own),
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
            let mut volume = asset.volume * live.said.volume * own.map_or(1.0, |own| own.volume);
            let placed = attenuation.map(|attenuation| {
                live.look_for_walls(around, attenuation.walls, passed);
                let outside = muffled_by(&volumes, ear, live.place.0);
                let muffled = 1.0 - (1.0 - live.blocked * attenuation.walls) * (1.0 - outside);
                let reaching = attenuation.at(live.place, ear);
                volume *= reaching.volume * (1.0 - MUFFLED * muffled);
                is_far = reaching.volume <= 0.0;
                let way = (live.place.0 - ear).normalize_or_zero();
                Placed {
                    // One ear never hears nothing.
                    side: way.dot(around.camera.sides()[0]) * reaching.sided * 0.8,
                    clear_to: reaching.clear_to.min(dulled(muffled)).min(CLEAR),
                    echo: attenuation.echo,
                }
            });
            let repeats = live.said.repeats.unwrap_or(asset.repeats);
            // It starts again when the camera comes near. Until then, others have its place.
            if is_far && repeats {
                return None;
            }
            Some(Told {
                number: live.number,
                sound: live.sound,
                repeats,
                volume,
                pitch: asset.pitch * live.said.pitch * own.map_or(1.0, |own| own.pitch),
                paused: paused && !asset.plays_in_pause,
                place: placed,
            })
        });
        (told.collect(), echo)
    }

    /// Goes on to the next frame. Returns what went wrong.
    fn go_on(
        &mut self,
        around: Option<Around>,
        orders: Vec<Order>,
        paused: bool,
        document: &Document,
    ) -> Vec<String> {
        let (mut told, echo) = match around {
            Some(around) => self.listen(&around, orders, paused),
            None => (Vec::new(), Echo::NONE),
        };
        if let Some((id, number)) = self.preview {
            match document
                .sound(id)
                .filter(|_| !self.speakers.is_over(number))
            {
                Some(asset) => told.push(Told {
                    number,
                    sound: id,
                    repeats: asset.repeats,
                    volume: asset.volume,
                    pitch: asset.pitch,
                    paused: false,
                    place: None,
                }),
                None => self.preview = None,
            }
        }
        let heard = told.iter().filter_map(|told| {
            let asset = document.sound(told.sound)?;
            Some(Heard {
                number: told.number,
                file: &asset.file,
                streams: asset.streams,
                repeats: told.repeats,
                volume: told.volume,
                pitch: told.pitch.clamp(0.01, 16.0),
                paused: told.paused,
                place: told.place,
            })
        });
        // If there is no room for all that start now, the loudest get it.
        let mut heard: Vec<_> = heard.collect();
        heard.sort_by(|a, b| b.volume.total_cmp(&a.volume));
        let problems = self.speakers.update(&heard, echo);
        for live in &mut self.live {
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
            is_over: false,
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
            Order::Fade(..) | Order::Pitch(..) => {}
        }
    }

    fn start(&mut self, document: &Document, number: u32, sound: u32, pitch: f32, now: f32) {
        self.ends.remove(&number);
        let Some(asset) = document.sound(sound) else {
            return;
        };
        let length = *self.lengths.entry(sound).or_insert_with(|| {
            let file = speakers::open(&asset.file);
            file.map_or(0.0, |file| file.duration().as_secs_f32())
        });
        let length = length / (asset.pitch * pitch);
        self.playing.insert(number, length);
        if !asset.repeats {
            self.ends.insert(number, now + length);
        }
    }

    /// Those that are over, for `Game::hear`.
    pub fn over(&mut self, now: f32) -> Vec<(u32, bool)> {
        let over = self.ends.extract_if(|_, end| *end <= now);
        over.map(|(number, _)| (number, false)).collect()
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
        let around = plays.then(|| Around {
            document,
            physics: self.physics.as_ref(),
            camera: self.camera,
            time: self.time,
            following: self.game.as_ref().and_then(Game::following),
        });
        let paused = self.play == Play::Paused;
        let orders = orders.unwrap_or_default();
        let problems = self.hearing.go_on(around, orders, paused, document);
        let news = std::mem::take(&mut self.hearing.news);
        if let Some(game) = &mut self.game {
            game.hear(&news);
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
        orders: Vec<Order>,
        paused: bool,
    }

    impl Test {
        /// An empty scene, a sound that lasts ten meters and a camera that looks along -z.
        fn new(objects: Vec<Object>) -> Self {
            let mut document = Document::default();
            document.objects = objects;
            document.sounds.push(Arc::new(SoundAsset {
                id: 7,
                name: "Hum".into(),
                file: "hum.ogg".into(),
                volume: 1.0,
                pitch: 1.0,
                repeats: false,
                streams: false,
                plays_in_pause: false,
                attenuation: None,
                folder: None,
            }));
            Self {
                physics: Physics::new(&document, &Library::new()),
                document,
                hearing: Hearing::default(),
                camera: Camera::new(Vec3::Y, Vec3::new(0.0, 1.0, -1.0)),
                time: 0.0,
                orders: Vec::new(),
                paused: false,
            }
        }

        /// What is heard after some time.
        fn after(&mut self, seconds: f32) -> (Vec<Told>, Echo) {
            let steps = (seconds * 50.0).round().max(1.0);
            let mut heard = None;
            for _ in 0..steps as usize {
                self.time += seconds / steps;
                let around = Around {
                    document: &self.document,
                    physics: self.physics.as_ref(),
                    camera: self.camera,
                    time: self.time,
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
    fn a_pause_stops_all_but_what_goes_on() {
        let mut test = Test::new(vec![sound(AHEAD)]);
        test.paused = true;
        assert!(test.one(0.1).paused);
        Arc::make_mut(&mut test.document.sounds[0]).plays_in_pause = true;
        assert!(!test.one(0.1).paused);
    }
}
