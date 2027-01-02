//! Faces: shapes that the points of a mesh can go towards, such as a smile, and what does that by itself:
//! blinking, and a mouth that follows a voice. Blender calls them shape keys, and Unreal morph targets.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use glam::Vec3;

use crate::{mesh::Mesh, random::Random, skeleton::SkinVertex, sound_files::SoundFile};

/// A shape of a mesh, by how its points differ from it.
#[derive(Clone, Debug)]
pub struct Shape {
    pub name: String,
    /// Only those that move, in their order.
    pub moves: Vec<Move>,
    /// How strong it is if nothing says otherwise.
    pub usual: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Move {
    /// The place in `Mesh::skin`.
    pub vertex: u32,
    pub position: Vec3,
    pub normal: Vec3,
}

impl Shape {
    /// `position` is how far each point of `mesh` moves, and `normal` how much its direction changes. Without
    /// that, it comes from the triangles.
    pub fn new(
        name: &str,
        mesh: &Mesh,
        position: impl Fn(usize) -> Vec3,
        normal: Option<&dyn Fn(usize) -> Vec3>,
    ) -> Self {
        let ways: Vec<Vec3> = (0..mesh.skin.len())
            .map(|vertex| Some(position(vertex)).filter(|way| way.is_finite()))
            .map(Option::unwrap_or_default)
            .collect();
        let turned = match normal {
            Some(_) => Vec::new(),
            None => turned(mesh, &ways),
        };
        let moves = ways.iter().enumerate().filter_map(|(vertex, &position)| {
            let normal = match normal {
                Some(normal) => normal(vertex),
                None => turned[vertex],
            };
            let normal = if normal.is_finite() {
                normal
            } else {
                Vec3::ZERO
            };
            let is_still = position == Vec3::ZERO && normal.length_squared() < 1e-6;
            (!is_still).then_some(Move {
                vertex: vertex as u32,
                position,
                normal,
            })
        });
        Self {
            name: name.to_owned(),
            moves: moves.collect(),
            usual: 0.0,
        }
    }
}

/// How much the direction of each point changes if the points move like this.
fn turned(mesh: &Mesh, ways: &[Vec3]) -> Vec<Vec3> {
    // Where images end, a place has several points, which look like one.
    let key = |vertex: &SkinVertex| {
        let [a, b, c] = vertex.position;
        let [d, e, f] = vertex.normal;
        [a, b, c, d, e, f].map(f32::to_bits)
    };
    let mut sums: HashMap<[u32; 6], [Vec3; 2]> = HashMap::new();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let at = |moved: bool| {
            let [a, b, c] = triangle.map(|index| {
                let way = if moved {
                    ways[index as usize]
                } else {
                    Vec3::ZERO
                };
                Vec3::from(mesh.skin[index as usize].position) + way
            });
            (b - a).cross(c - a)
        };
        let both = [at(false), at(true)];
        for index in triangle {
            let sum = sums.entry(key(&mesh.skin[*index as usize])).or_default();
            sum[0] += both[0];
            sum[1] += both[1];
        }
    }
    let change = |vertex: &SkinVertex| {
        let [before, after] = sums.get(&key(vertex)).copied().unwrap_or_default();
        after.normalize_or_zero() - before.normalize_or_zero()
    };
    mesh.skin.iter().map(change).collect()
}

/// The points of a mesh where its shapes move them, before its bones do. `strengths` are for the shapes of
/// `face`.
pub fn shaped<'a>(mesh: &'a Mesh, face: &Face, strengths: &[f32]) -> Cow<'a, [SkinVertex]> {
    let mut skin = Cow::Borrowed(&mesh.skin[..]);
    for shape in &mesh.shapes {
        let strength = face.find(&shape.name).map_or(0.0, |at| strengths[at]);
        if strength == 0.0 {
            continue;
        }
        let skin = skin.to_mut();
        for one in &shape.moves {
            let vertex = &mut skin[one.vertex as usize];
            vertex.position = (Vec3::from(vertex.position) + one.position * strength).to_array();
            vertex.normal = (Vec3::from(vertex.normal) + one.normal * strength).to_array();
        }
    }
    skin
}

/// The points that shapes move, where each of them has them, to find out how far a mesh reaches.
pub fn farthest(mesh: &Mesh) -> impl Iterator<Item = SkinVertex> {
    let moves = mesh.shapes.iter().flat_map(|shape| &shape.moves);
    moves.map(|one| {
        let mut vertex = mesh.skin[one.vertex as usize];
        // Several can go the same way.
        vertex.position = (Vec3::from(vertex.position) + one.position * 2.0).to_array();
        vertex
    })
}

/// The shapes of all parts of a character, and which of them close its eyes and move its mouth.
#[derive(Clone, Default, Debug)]
pub struct Face {
    /// Each name is there once.
    pub shapes: Vec<String>,
    /// How strong each is if nothing says otherwise, as the file has it.
    pub usual: Vec<f32>,
    /// What closes the eyes.
    lids: Vec<usize>,
    open: Option<usize>,
    wide: Vec<usize>,
    round: Vec<usize>,
}

/// A name without what programs write in different ways: `Blink_L`, `eyeBlink.L` and `AK_09_eyeBlinkL`.
fn plain(name: &str) -> String {
    let letters = name.chars().filter(|one| one.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

impl Face {
    pub fn new(meshes: &[&Mesh]) -> Self {
        let mut shapes: Vec<String> = Vec::new();
        let mut usual = Vec::new();
        for shape in meshes.iter().flat_map(|mesh| &mesh.shapes) {
            if !shapes.contains(&shape.name) {
                shapes.push(shape.name.clone());
                usual.push(shape.usual);
            }
        }
        let names: Vec<String> = shapes.iter().map(|name| plain(name)).collect();
        // For the first group that any names end with, the first name for each of its ends. Some models have
        // the same shape several times, in the sets of several programs.
        let ends = |groups: &[&[&str]]| {
            let found = groups.iter().map(|ends| {
                let first = |end: &&str| names.iter().position(|name| name.ends_with(end));
                ends.iter().filter_map(first).collect::<Vec<_>>()
            });
            found.into_iter().find(|all| !all.is_empty())
        };
        let lids = ends(&[
            &["eyeblinkleft", "eyeblinkright"],
            &["eyeblinkl", "eyeblinkr"],
            &["blink"],
            &["blinkboth"],
            &["eyesclosed"],
            &["eyesclose"],
            &["eyeclosed"],
            &["blinkleft", "blinkright"],
            &["blinkl", "blinkr"],
            &["eyeclosedleft", "eyeclosedright"],
            &["eyeclosedl", "eyeclosedr"],
            &["eyecloseleft", "eyecloseright"],
            &["eyeclosel", "eyecloser"],
        ]);
        let open = ends(&[
            &["jawopen"],
            &["mouthopen"],
            &["visemeaa"],
            &["vrcvaa"],
            &["mouthaa"],
            &["fclmtha"],
        ]);
        let open = open.and_then(|all| all.first().copied());
        let open = open.or_else(|| names.iter().position(|name| name == "aa" || name == "a"));
        let wide = ends(&[
            &["mouthstretchleft", "mouthstretchright"],
            &["mouthstretchl", "mouthstretchr"],
            &["visemei"],
            &["vrcvih"],
            &["fclmthi"],
        ]);
        let round = ends(&[&["mouthfunnel"], &["visemeo"], &["vrcvoh"], &["fclmtho"]]);
        Self {
            lids: lids.unwrap_or_default(),
            open,
            wide: wide.unwrap_or_default(),
            round: round.unwrap_or_default(),
            shapes,
            usual,
        }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        let exact = self.shapes.iter().position(|shape| shape == name);
        exact.or_else(|| {
            let name = plain(name);
            self.shapes.iter().position(|shape| plain(shape) == name)
        })
    }

    pub fn can_blink(&self) -> bool {
        !self.lids.is_empty()
    }

    pub fn can_talk(&self) -> bool {
        self.open.is_some()
    }

    /// Closes the eyes by this much, if they are more open.
    pub fn close_eyes(&self, by: f32, strengths: &mut [f32]) {
        for &lid in &self.lids {
            strengths[lid] = strengths[lid].max(by);
        }
    }

    /// Moves the mouth in addition to what else does.
    pub fn speak(&self, mouth: Mouth, strengths: &mut [f32]) {
        let mut add =
            |at: usize, by: f32| strengths[at] = (strengths[at] + by).min(strengths[at].max(1.0));
        if let Some(open) = self.open {
            add(open, mouth.open * 0.6);
        }
        self.wide.iter().for_each(|&at| add(at, mouth.wide * 0.4));
        self.round.iter().for_each(|&at| add(at, mouth.round * 0.5));
    }
}

/// How often somebody blinks, in seconds.
const BLINKS: f32 = 4.0;

/// How far the eyes are closed at a time, from 0 to 1. Each `seed` blinks at other times.
pub fn blink(seed: u64, time: f32) -> f32 {
    const CLOSES: f32 = 0.08;
    const STAYS: f32 = 0.04;
    const OPENS: f32 = 0.16;
    let turn = (time / BLINKS).floor();
    let mut random = Random::new(
        seed.wrapping_mul(0x9e37_79b9)
            .wrapping_add(turn as i64 as u64),
    );
    // The first numbers of neighbors are alike.
    random.unit();
    let start = random.between(0.4, BLINKS - 0.4);
    let since = time - turn * BLINKS - start;
    let part = if since < CLOSES {
        since / CLOSES
    } else {
        1.0 - (since - CLOSES - STAYS) / OPENS
    };
    let part = part.clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// How a mouth is while it speaks, each from 0 to 1.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Mouth {
    pub open: f32,
    /// As for "ee".
    pub wide: f32,
    /// As for "oh".
    pub round: f32,
}

/// What a mouth does for a recorded voice. It follows how loud and how bright the voice is, which takes no
/// knowledge of the language, and can't tell most consonants apart.
#[derive(Debug, Default, PartialEq)]
pub struct Voice(Vec<Mouth>);

/// A voice that is still being read at first.
pub type SharedVoice = Arc<OnceLock<Voice>>;

impl Voice {
    /// How many mouths there are for a second.
    const RATE: f32 = 50.0;

    pub fn read(path: &Path) -> Result<Self, String> {
        let failed = |error: kira::sound::FromFileError| error.to_string();
        let mut file = SoundFile::open(path).map_err(failed)?;
        let mut samples = Vec::new();
        // Nobody says more than this in one go.
        let most = file.rate() as usize * 600;
        while samples.len() < most
            && let Some(frames) = file.next().map_err(failed)?
        {
            samples.extend(frames.iter().map(|frame| (frame.left + frame.right) / 2.0));
        }
        Ok(Self::new(&samples, file.rate()))
    }

    /// Reads it without letting the game wait.
    pub fn start(path: PathBuf) -> SharedVoice {
        let voice = SharedVoice::default();
        let own = voice.clone();
        std::thread::spawn(move || {
            let read = Self::read(&path).unwrap_or_else(|error| {
                log::warn!("no lips for {}: {error}", path.display());
                Self::default()
            });
            own.get_or_init(|| read);
        });
        voice
    }

    pub fn new(samples: &[f32], rate: u32) -> Self {
        let step = (rate as f32 / Self::RATE).max(1.0) as usize;
        // How loud each moment is, and about which pitch has most of it.
        let heard = samples.chunks(step).map(|part| {
            let power = part.iter().map(|one| one * one).sum::<f32>() / part.len() as f32;
            let turns = part
                .windows(2)
                .filter(|two| (two[0] < 0.0) != (two[1] < 0.0));
            let pitch = turns.count() as f32 * rate as f32 / (2.0 * part.len() as f32);
            (power.sqrt(), pitch)
        });
        let heard: Vec<_> = heard.collect();
        let mut loud: Vec<f32> = heard.iter().map(|(loud, _)| *loud).collect();
        loud.sort_by(f32::total_cmp);
        let high = loud.get(loud.len() * 19 / 20).copied().unwrap_or(0.0);
        if high < 1e-4 {
            return Self::default();
        }
        let part = |value: f32, from: f32, to: f32| ((value - from) / (to - from)).clamp(0.0, 1.0);
        let mut last = Mouth::default();
        let mouths = heard.iter().map(|&(loud, pitch)| {
            // A hiss, such as an s, needs no open mouth.
            let open = part(loud / high, 0.06, 1.0).sqrt() * (1.0 - part(pitch, 2500.0, 5000.0));
            let bright = part(pitch, 400.0, 1600.0);
            let wanted = Mouth {
                open,
                wide: open * bright,
                round: open * (1.0 - bright),
            };
            // A jaw has some weight.
            let go = |from: f32, to: f32| from + (to - from) * if to > from { 0.55 } else { 0.3 };
            last = Mouth {
                open: go(last.open, wanted.open),
                wide: go(last.wide, wanted.wide),
                round: go(last.round, wanted.round),
            };
            last
        });
        Self(mouths.collect())
    }

    /// In seconds.
    pub fn length(&self) -> f32 {
        self.0.len() as f32 / Self::RATE
    }

    pub fn at(&self, time: f32) -> Mouth {
        if time < 0.0 {
            return Mouth::default();
        }
        let place = time * Self::RATE;
        let get = |at: usize| self.0.get(at).copied().unwrap_or_default();
        let (a, b, part) = (get(place as usize), get(place as usize + 1), place.fract());
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Mouth {
            open: mix(a.open, b.open),
            wide: mix(a.wide, b.wide),
            round: mix(a.round, b.round),
        }
    }
}

/// How strong a shape can be made. More than 1 exaggerates it, and less than 0 is the opposite.
pub const STRENGTHS: std::ops::RangeInclusive<f32> = -1.0..=2.0;

/// A strength that goes to another one.
#[derive(Clone, Copy, Debug)]
struct Strength {
    shape: usize,
    from: f32,
    to: f32,
    since: f32,
    fade: f32,
}

impl Strength {
    fn at(&self, time: f32) -> f32 {
        let part = if self.fade > 0.0 {
            ((time - self.since) / self.fade).clamp(0.0, 1.0)
        } else if time >= self.since {
            1.0
        } else {
            0.0
        };
        self.from + (self.to - self.from) * part * part * (3.0 - 2.0 * part)
    }
}

/// A voice that a mouth follows, as the sound of it plays.
#[derive(Clone, Debug)]
struct Speech {
    voice: SharedVoice,
    /// How far into the voice it was at the time `since`, in seconds.
    start: f32,
    since: f32,
    speed: f32,
    repeats: bool,
    /// When it stops, and how long it gets quieter before that.
    ends: Option<(f32, f32)>,
}

impl Speech {
    fn place(&self, time: f32) -> f32 {
        self.start + (time - self.since) * self.speed
    }

    fn at(&self, time: f32) -> Mouth {
        let Some(voice) = self.voice.get() else {
            return Mouth::default();
        };
        let mut place = self.place(time);
        if self.repeats && place > 0.0 && voice.length() > 0.0 {
            place %= voice.length();
        }
        let left = self.ends.map_or(1.0, |(from, fade)| {
            1.0 - ((time - from) / fade.max(CLOSES_MOUTH)).clamp(0.0, 1.0)
        });
        let Mouth { open, wide, round } = voice.at(place);
        Mouth {
            open: open * left,
            wide: wide * left,
            round: round * left,
        }
    }

    fn goes_on_after(&self, time: f32) -> bool {
        if let Some((from, fade)) = self.ends {
            return from + fade.max(CLOSES_MOUTH) > time;
        }
        // While it is read, nobody knows how long it is.
        let length = self.voice.get().map(Voice::length);
        self.repeats || length.is_none_or(|length| self.place(time) < length)
    }
}

/// How long a mouth takes to close when its voice stops at once, in seconds.
const CLOSES_MOUTH: f32 = 0.1;

/// What scripts can do with a voice while it plays.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Said {
    Faster(f32),
    Repeats(bool),
    /// In this many seconds.
    Stops(f32),
}

/// What a face does on top of its animations.
#[derive(Clone, Default, Debug)]
pub struct Mimic {
    said: Vec<Strength>,
    /// Who it is, if it blinks.
    blinks: Option<u64>,
    speaks: Option<Speech>,
}

impl Mimic {
    /// From now on, it goes to this strength, which is added to what its animations do.
    pub fn set(&mut self, time: f32, shape: usize, strength: f32, fade: f32) {
        let known = self.said.iter().position(|one| one.shape == shape);
        let from = known.map_or(0.0, |at| self.said[at].at(time));
        let new = Strength {
            shape,
            from,
            to: strength,
            since: time,
            fade,
        };
        match known {
            // A script can say it every moment.
            Some(at) if self.said[at].to == strength => {}
            Some(at) => self.said[at] = new,
            None => self.said.push(new),
        }
    }

    pub fn blink(&mut self, seed: u64) {
        self.blinks = Some(seed);
    }

    pub fn speak(&mut self, time: f32, voice: SharedVoice, speed: f32, repeats: bool) {
        self.speaks = Some(Speech {
            voice,
            start: 0.0,
            since: time,
            speed,
            repeats,
            ends: None,
        });
    }

    /// The voice that it follows plays in another way from now on.
    pub fn change_speech(&mut self, time: f32, said: Said) {
        let Some(speech) = &mut self.speaks else {
            return;
        };
        match said {
            Said::Faster(speed) => {
                (speech.start, speech.since) = (speech.place(time), time);
                speech.speed = speed;
            }
            Said::Repeats(repeats) => speech.repeats = repeats,
            Said::Stops(seconds) => {
                speech.ends.get_or_insert((time, seconds));
            }
        }
    }

    /// Adds to what the animations do.
    pub fn apply(&self, time: f32, face: &Face, is_awake: bool, strengths: &mut [f32]) {
        for said in &self.said {
            strengths[said.shape] += said.at(time);
        }
        if let Some(speech) = &self.speaks {
            face.speak(speech.at(time), strengths);
        }
        if let Some(seed) = self.blinks.filter(|_| is_awake) {
            face.close_eyes(blink(seed, time), strengths);
        }
    }

    pub fn changed_after(&self, time: f32) -> bool {
        self.said.iter().any(|one| one.since + one.fade > time)
            || (self.speaks.as_ref()).is_some_and(|speech| speech.goes_on_after(time))
    }

    pub fn moves(&self) -> bool {
        self.blinks.is_some()
    }
}

/// The shapes of a mesh as skin.wgsl reads them: for each point where its moves start, and then those, each
/// with 5 numbers. `first` is where all this goes in the buffer.
pub fn packed(mesh: &Mesh, face: &Face, first: usize) -> Vec<u32> {
    let mut moves: Vec<(u32, usize, &Move)> = Vec::new();
    for shape in &mesh.shapes {
        let Some(at) = face.find(&shape.name) else {
            continue;
        };
        moves.extend(shape.moves.iter().map(|one| (one.vertex, at, one)));
    }
    moves.sort_by_key(|(vertex, at, _)| (*vertex, *at));
    let start = first + mesh.skin.len() + 1;
    let mut packed = Vec::with_capacity(mesh.skin.len() + 1 + moves.len() * 5);
    let mut next = 0;
    for vertex in 0..=mesh.skin.len() as u32 {
        while moves.get(next).is_some_and(|(own, ..)| *own < vertex) {
            next += 1;
        }
        packed.push((start + next * 5) as u32);
    }
    for (_, at, one) in moves {
        let half = |value: f32| u32::from(half::f16::from_f32(value).to_bits());
        packed.push(at as u32 | half(one.normal.x) << 16);
        packed.push(half(one.normal.y) | half(one.normal.z) << 16);
        packed.extend(one.position.to_array().map(f32::to_bits));
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(names: &[&str]) -> Face {
        let shape = |name: &&str| Shape {
            name: name.to_string(),
            moves: Vec::new(),
            usual: 0.0,
        };
        let mut mesh = Mesh::new([], Vec::new(), None);
        mesh.shapes = names.iter().map(shape).collect();
        Face::new(&[&mesh])
    }

    #[test]
    fn eyes_and_mouths_are_found_by_the_names_that_programs_give_them() {
        for (names, lids) in [
            (
                &["eyeBlinkLeft", "eyeBlinkRight", "jawOpen"][..],
                &[0, 1][..],
            ),
            (&["Blink_L", "Blink", "Blink_R", "MouthOpen"], &[1]),
            (
                &["AK_09_EyeBlinkLeft", "AK_10_EyeBlinkRight", "AK_25_JawOpen"],
                &[0, 1],
            ),
            (&["Eye_Closed.L", "Eye_Closed.R", "A"], &[0, 1]),
            (
                &[
                    "AK_EyeBlinkLeft",
                    "AK_EyeBlinkRight",
                    "SR_Eye_Blink_Left",
                    "Blink",
                    "JawOpen",
                ],
                &[0, 1],
            ),
        ] {
            let face = face(names);
            assert_eq!(face.lids, lids, "{names:?}");
            assert_eq!(face.open, Some(names.len() - 1), "{names:?}");
        }
        let none = face(&["Smile", "Brow_Up"]);
        assert!(!none.can_blink() && !none.can_talk());
        assert_eq!(none.find("browUp"), Some(1));
    }

    #[test]
    fn everybody_blinks_at_other_times() {
        let blinks = |seed| {
            let mut times = Vec::new();
            for step in 0..6000 {
                let time = step as f32 / 100.0;
                if blink(seed, time) == 1.0 && blink(seed, time - 0.01) < 1.0 {
                    times.push(time);
                }
            }
            times
        };
        let (a, b) = (blinks(1), blinks(2));
        assert_eq!([a.len(), b.len()], [15, 15]);
        assert!(
            a.iter()
                .zip(&b)
                .filter(|(a, b)| (*a - *b).abs() < 0.1)
                .count()
                < 5
        );
        assert_eq!(blink(7, 0.0), 0.0);
    }

    #[test]
    fn a_mouth_opens_while_a_voice_is_loud() {
        let rate = 16_000;
        let tone = |from: f32, to: f32, pitch: f32| {
            (0..rate * 2).map(move |at| {
                let time = at as f32 / rate as f32;
                let is_heard = time >= from && time < to;
                (time * pitch * std::f32::consts::TAU).sin() * if is_heard { 0.5 } else { 0.0 }
            })
        };
        let samples = tone(0.5, 1.0, 200.0).zip(tone(1.5, 2.0, 6000.0));
        let samples: Vec<f32> = samples.map(|(a, b)| a + b).collect();
        let voice = Voice::new(&samples, rate);
        assert!((voice.length() - 2.0).abs() < 0.05);
        assert!(voice.at(0.4).open < 0.01 && voice.at(0.8).open > 0.9);
        assert!(voice.at(0.8).round > voice.at(0.8).wide);
        // A hiss.
        assert!(voice.at(1.8).open < 0.1);
        assert_eq!(Voice::new(&[0.0; 1000], rate).at(0.01), Mouth::default());
    }

    #[test]
    fn a_mouth_does_what_its_voice_does() {
        let samples: Vec<f32> = (0..32_000).map(|at| (at as f32 * 0.1).sin()).collect();
        let voice = SharedVoice::default();
        voice.set(Voice::new(&samples, 16_000)).unwrap();
        let face = face(&["jawOpen"]);
        let open = |mimic: &Mimic, time| {
            let mut strengths = [0.0];
            mimic.apply(time, &face, true, &mut strengths);
            strengths[0]
        };
        let mut mimic = Mimic::default();
        mimic.speak(1.0, voice, 1.0, false);
        assert!(open(&mimic, 0.9) == 0.0 && open(&mimic, 2.0) > 0.5 && open(&mimic, 3.2) == 0.0);
        assert!(mimic.changed_after(2.9) && !mimic.changed_after(3.1));
        // Twice as fast, what is left of it takes half as long.
        mimic.change_speech(2.0, Said::Faster(2.0));
        assert!(open(&mimic, 2.4) > 0.5 && open(&mimic, 2.6) == 0.0);
        mimic.change_speech(2.0, Said::Repeats(true));
        assert!(open(&mimic, 9.0) > 0.3 && mimic.changed_after(100.0));
        mimic.change_speech(9.0, Said::Stops(0.0));
        assert!(open(&mimic, 9.2) == 0.0 && !mimic.changed_after(9.2));
    }

    #[test]
    fn what_is_said_fades_in_and_adds_to_the_rest() {
        let face = face(&["Smile", "Blink"]);
        let mut mimic = Mimic::default();
        mimic.set(1.0, 0, 0.8, 0.5);
        let at = |mimic: &Mimic, time| {
            let mut strengths = [0.1, 0.0];
            mimic.apply(time, &face, true, &mut strengths);
            strengths
        };
        assert!((at(&mimic, 1.0)[0] - 0.1).abs() < 1e-5);
        assert!((at(&mimic, 1.25)[0] - 0.5).abs() < 1e-5);
        assert!((at(&mimic, 2.0)[0] - 0.9).abs() < 1e-5);
        assert!(mimic.changed_after(1.2) && !mimic.changed_after(1.6) && !mimic.moves());
        // Without a fade, it is there at once, as what the Inspector says.
        mimic.set(3.0, 0, 0.5, 0.0);
        assert!((at(&mimic, 3.0)[0] - 0.6).abs() < 1e-5);
        mimic.blink(3);
        assert!((0..400).any(|step| at(&mimic, step as f32 / 100.0)[1] == 1.0));
    }
}
