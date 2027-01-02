//! Sounds that belong to a moment: those with a key on the timeline, and the steps of characters. This
//! says when they start, and hearing.rs plays them like those of scripts.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use glam::Vec3;

use crate::{
    animation::{Clip, Moves, Property},
    characters::{Actor, Animator, Cast, Characters},
    cues::{Value, word},
    document::{Body, Document, Library, Object},
    hearing::{Around, At, MOMENTS, Order},
    limbs::is_foot,
};

/// How high a foot goes before it can land, and how low it has landed, as parts of the character.
pub const LIFTED: f32 = 0.06;
pub const LANDED: f32 = 0.03;
/// The parameter of a Sound Cue that gets the name of the material under a foot.
const GROUND: &str = "Ground";

/// Which sounds started already.
#[derive(Default)]
pub struct Moments {
    /// The number of the last sound that started, to which `MOMENTS` is added.
    pub last: u32,
    /// Until when the keys were played.
    time: Option<f32>,
    /// When that was, for the viewport, where somebody can go to another time.
    clock: f32,
    /// How the characters of a model stand, by where its `Cast` is kept.
    stances: HashMap<*const Cast, (Arc<Cast>, Option<Stance>)>,
    /// If each foot is up, by the character and the bone.
    lifted: HashMap<(usize, usize), bool>,
    /// What plays in the viewport while the scene is edited.
    shown: Option<(Vec<Shown>, Characters)>,
}

/// A character in the viewport: its place in the document, what it plays and its model.
type Shown = (usize, Animator, Option<PathBuf>, usize);

/// How a character stands on the ground, in the space of its skeleton.
pub struct Stance {
    pub feet: Vec<usize>,
    /// Where its feet are when they are down.
    pub low: f32,
    /// From its lowest to its highest bone.
    pub size: f32,
}

impl Stance {
    /// Nothing if it has no feet, or never lifts them.
    pub fn new(cast: &Cast) -> Option<Self> {
        let rig = &cast.rig;
        let heights = |pose: &[crate::skeleton::Place]| -> Vec<f32> {
            let places = rig.places(pose);
            places.iter().map(|place| place.w_axis.y).collect()
        };
        let feet: Vec<_> = (rig.bones.iter().enumerate())
            .filter(|(_, bone)| is_foot(&bone.name))
            .map(|(index, _)| index)
            .collect();
        let rest = heights(&rig.rest());
        let most = rest.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let least = rest.iter().copied().fold(f32::INFINITY, f32::min);
        let size = most - least;
        if feet.is_empty() || !(size > 1e-6 && size.is_finite()) {
            return None;
        }
        // In some animations it lies or jumps, but in most it stands.
        let lows = cast.clips.iter().map(|clip| {
            let times = (0..24).map(|step| step as f32 / 23.0 * clip.length());
            let low = times.map(|time| {
                let mut pose = rig.rest();
                clip.apply(time, rig, &mut pose);
                let heights = heights(&pose);
                feet.iter()
                    .fold(f32::INFINITY, |low, foot| low.min(heights[*foot]))
            });
            low.fold(f32::INFINITY, f32::min)
        });
        let mut lows: Vec<_> = lows.filter(|low| low.is_finite()).collect();
        lows.sort_by(f32::total_cmp);
        let low = *lows.get(lows.len() / 2)?;
        Some(Self { feet, low, size })
    }
}

/// How often a clip comes to a key after one time and until another.
fn times_at(key: f32, clip: &Clip, from: f32, to: f32) -> usize {
    if !clip.repeats {
        return usize::from(from < key && key <= to);
    }
    let rounds = |time: f32| ((time - key) / clip.length).floor().max(-1.0);
    (rounds(to) - rounds(from)).max(0.0) as usize
}

impl Document {
    /// The sounds with a key after one time and until another: each with its object and its volume.
    fn sounds_between(&self, moves: Moves, from: f32, to: f32) -> Vec<(usize, u32, f32)> {
        let plays = |clip: &&Clip| match moves {
            Moves::Nothing => false,
            Moves::Clip(id) => clip.id == id,
            Moves::Game => clip.in_game,
        };
        let clips: Vec<_> = self.clips.iter().filter(plays).collect();
        let mut found = Vec::new();
        for (index, object) in self.objects.iter().enumerate() {
            let tracks = object.tracks.iter().filter(|_| !object.hidden);
            for track in tracks.filter(|track| track.property == Property::Sound) {
                let Some(clip) = clips.iter().find(|clip| clip.id == track.clip) else {
                    continue;
                };
                let now = track.keys.iter();
                // After a long frame, once is enough.
                let now = now.filter(|key| times_at(key.time, clip, from, to) > 0);
                found.extend(now.map(|key| (index, key.value.x as u32, key.value.y)));
            }
        }
        found
    }
}

impl Moments {
    /// The sounds that start now.
    pub fn orders(&mut self, around: &Around, characters: &Characters) -> Vec<Order> {
        let mut orders = Vec::new();
        let (document, now) = (around.document, around.time);
        let passed = around.clock - std::mem::replace(&mut self.clock, around.clock);
        let (mut from, mut to) = match self.time {
            Some(before) => (before, now),
            None if around.is_shown => (now - crate::animation::STEP, now),
            None => (-1.0, now),
        };
        if let Moves::Clip(id) = around.moves {
            if to < from {
                // The viewport shows it from its start again.
                let clip = document.clip(id).filter(|clip| clip.repeats);
                to += clip.map_or(0.0, |clip| clip.length);
            }
            // Somebody went there on the ruler.
            if to < from || self.time.is_some() && to - from > passed + 0.1 {
                (from, to) = (now, now);
            }
        }
        self.time = Some(now);
        for (object, sound, volume) in document.sounds_between(around.moves, from, to) {
            self.play(&mut orders, At::Object(object), sound, volume, None);
        }
        for (index, object) in document.objects.iter().enumerate() {
            let steps = object.animator.as_ref().and_then(|animator| animator.steps);
            if let Some(sound) = steps.filter(|_| !object.hidden)
                && let Some(actor) = characters.moved(index)
            {
                self.step(around, actor, index, object, sound, &mut orders);
            }
        }
        orders
    }

    /// Forgets what the viewport showed. The numbers go on, as older sounds may still be heard.
    pub fn rest(&mut self) {
        *self = Self {
            last: self.last,
            ..Self::default()
        };
    }

    /// The same while the scene is edited and the viewport shows how things move.
    pub fn shown_orders(&mut self, around: &Around, library: &Library) -> Vec<Order> {
        let steps = around.document.objects.iter().enumerate();
        let steps = steps.filter_map(|(index, object)| {
            let animator = object.animator.as_ref()?;
            let model = object.model.clone();
            (animator.steps).map(|_| (index, animator.clone(), model, object.piece))
        });
        let steps: Vec<_> = steps.collect();
        let shown = self.shown.take().filter(|(known, _)| *known == steps);
        let (known, characters) =
            shown.unwrap_or_else(|| (steps, Characters::new(around.document, library)));
        let orders = self.orders(around, &characters);
        self.shown = Some((known, characters));
        orders
    }

    fn play(
        &mut self,
        orders: &mut Vec<Order>,
        at: At,
        sound: u32,
        volume: f32,
        ground: Option<&str>,
    ) {
        self.last = (self.last + 1) % MOMENTS;
        let number = MOMENTS + self.last;
        orders.push(Order::Play(number, sound, at));
        // Nothing would end it.
        orders.push(Order::Repeat(number, false));
        if volume != 1.0 {
            orders.push(Order::Fade(number, volume, 0.0));
        }
        if let Some(ground) = ground {
            let ground = Value::Word(word(ground));
            orders.push(Order::Set(number, word(GROUND), ground));
        }
    }

    /// Plays a step for each foot of a character that lands now.
    fn step(
        &mut self,
        around: &Around,
        actor: &Actor,
        index: usize,
        object: &Object,
        sound: u32,
        orders: &mut Vec<Order>,
    ) {
        let known = self.stances.entry(Arc::as_ptr(&actor.cast));
        let (_, stance) = known.or_insert_with(|| (actor.cast.clone(), Stance::new(&actor.cast)));
        let Some(stance) = stance else {
            return;
        };
        // The ground that feet stand on moves them too, and limbs that fall make no steps.
        let rig = &actor.cast.rig;
        if (around.physics).is_some_and(|physics| physics.is_lying(index)) {
            self.lifted.retain(|(object, _), _| *object != index);
            return;
        }
        let animated = rig.places(&actor.read(|playing| playing.animated(around.time, rig)));
        let mut landed = Vec::new();
        for &foot in &stance.feet {
            let high = (animated[foot].w_axis.y - stance.low) / stance.size;
            let lifted = self.lifted.entry((index, foot)).or_insert(false);
            if high > LIFTED {
                *lifted = true;
            } else if high < LANDED && std::mem::take(lifted) {
                landed.push(foot);
            }
        }
        if landed.is_empty() {
            return;
        }
        let size = stance.size;
        let places = actor.places(around.time);
        for foot in landed {
            let Some((place, turn)) = around.place(index) else {
                continue;
            };
            let scale = around.scale(index);
            let size = size * scale.y.abs();
            let foot = places[foot];
            let foot = place + turn * (foot.w_axis.truncate() * scale);
            let ray = |physics: &crate::physics::Physics| {
                let from = foot + Vec3::Y * 0.3 * size;
                physics.ray(from, Vec3::NEG_Y, 0.55 * size, Some(index))
            };
            let ground = around.physics.map(ray);
            let falls = object.body == Body::Moving || around.document.is_player(object);
            let ground = match ground {
                // It is in the air.
                Some(None) if falls => continue,
                Some(Some((ground, ..))) => ground,
                _ => None,
            };
            let ground = ground.and_then(|index| around.document.objects.get(index));
            let material = ground.and_then(|object| object.material);
            let mut known = around.document.materials.iter();
            let name = known.find(|known| Some(known.id) == material);
            let name = name.map(|known| known.name.as_str());
            self.play(orders, At::Place(foot), sound, 1.0, name);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use glam::{Mat4, Quat, vec3};

    use super::*;
    use crate::{
        animation::{Easing, Key, Track},
        camera::Camera,
        document::Shape,
        materials::Source,
        mixer::Mixer,
        physics::Physics,
        skeleton::{Animation, Bone, BoneTrack, Keys, Place, Rig},
        sounds::{ObjectSound, SoundAsset},
    };

    /// Steps in place twice a second, left and right.
    pub fn walker() -> Arc<Cast> {
        let at = |position| Place {
            position,
            ..Place::NONE
        };
        let bone = |name: &str, parent, position| Bone {
            name: name.into(),
            parent,
            rest: at(position),
        };
        let feet = [("LeftFoot", -0.2), ("RightFoot", 0.2)];
        let mut bones = vec![
            bone("Hips", None, Vec3::Y),
            bone("Head", Some(0), vec3(0.0, 0.8, 0.0)),
        ];
        bones.extend(feet.map(|(name, x)| bone(name, Some(0), vec3(x, -0.9, 0.0))));
        bones.push(bone("LeftFoot_end", Some(2), vec3(0.0, -0.1, 0.0)));
        let rig = Arc::new(Rig {
            bones,
            joints: Vec::new(),
            base: Mat4::IDENTITY,
            bends: true,
            face: Default::default(),
        });
        let track = |(name, x): (&str, f32), lifts: [f32; 5]| BoneTrack {
            bone: name.into(),
            rest: at(vec3(x, -0.9, 0.0)),
            hangs: Quat::IDENTITY,
            positions: Keys {
                times: vec![0.0, 0.25, 0.5, 0.75, 1.0],
                values: lifts.map(|lift| vec3(x, lift - 0.9, 0.0)).to_vec(),
                steps: false,
            },
            rotations: Keys::default(),
            scales: Keys::default(),
        };
        let walk = Arc::new(Animation {
            shapes: Vec::new(),
            name: "Walk".into(),
            length: 1.0,
            tracks: vec![
                track(feet[0], [0.0, 0.3, 0.0, 0.0, 0.0]),
                track(feet[1], [0.0, 0.0, 0.0, 0.3, 0.0]),
            ],
        });
        Arc::new(Cast::new(&rig, &[walk], &[], true))
    }

    /// On a floor with a material, unless it is too high for that.
    fn steps(height: f32, body: Body) -> Vec<Order> {
        let mut document = Document::default();
        let mut floor = Object::new(Shape::Cube);
        floor.position.y = -0.5;
        floor.scale = vec3(9.0, 1.0, 9.0);
        let graph = crate::material_graph::Graph::default();
        let grass = Source::Nodes { graph, draft: None };
        let grass = document.add_material("Grass", grass);
        (floor.body, floor.material) = (Body::Fixed, Some(grass));
        let mut person = Object::new(Shape::Cube);
        person.position.y = height;
        person.body = body;
        // So that there is physics at all.
        floor.sound = Some(ObjectSound {
            sound: Some(7),
            ..ObjectSound::default()
        });
        document.objects = vec![floor, person];
        let mixer = Mixer::default();
        let physics = Physics::new(&document, &Library::new()).unwrap();
        let animator = Animator {
            clip: "Walk".into(),
            ..Animator::default()
        };
        let actor = Actor::new(walker(), &animator, 0.0);
        let (mut moments, mut orders) = (Moments::default(), Vec::new());
        for step in 0..120 {
            let around = Around {
                document: &document,
                mixer: &mixer,
                physics: Some(&physics),
                camera: Camera::new(Vec3::Y, Vec3::ZERO),
                time: step as f32 / 60.0,
                clock: 0.0,
                moves: Moves::Game,
                is_shown: false,
                following: None,
            };
            moments.step(&around, &actor, 1, &document.objects[1], 7, &mut orders);
        }
        orders
    }

    #[test]
    fn a_step_is_heard_when_a_foot_lands() {
        let orders = steps(0.0, Body::None);
        let places: Vec<_> = orders
            .iter()
            .filter_map(|order| match order {
                Order::Play(number, 7, At::Place(place)) if *number >= MOMENTS => Some(place.x),
                _ => None,
            })
            .collect();
        assert_eq!(places, [-0.2, 0.2, -0.2, 0.2]);
        let grass = Value::Word(word("grass"));
        let on_grass = |order: &&Order| matches!(order, Order::Set(_, _, value) if *value == grass);
        assert_eq!(orders.iter().filter(on_grass).count(), 4);
        // Nothing is under it, so it jumps. What can't fall floats, and is heard.
        assert!(steps(3.0, Body::Moving).is_empty());
        assert!(!steps(3.0, Body::None).is_empty());
    }

    #[test]
    fn feet_are_known_by_their_names() {
        for name in ["mixamorig:LeftFoot", "foot_r", "Foot.L", "hoof_front_l"] {
            assert!(is_foot(name), "{name}");
        }
        for name in [
            "ik_foot_l",
            "LeftToeBase",
            "foot_end",
            "Spine",
            "FootRoll.L",
        ] {
            assert!(!is_foot(name), "{name}");
        }
    }

    #[test]
    fn keys_play_once_in_each_round() {
        let mut document = Document::default();
        let clip = document.add_clip();
        document.clips[0].length = 2.0;
        let key = |time, sound: f32| Key {
            time,
            value: vec3(sound, 0.5, 0.0),
            easing: Easing::Hold,
        };
        let mut object = Object::new(Shape::Cube);
        object.tracks.push(Track {
            clip,
            property: Property::Sound,
            keys: vec![key(0.0, 7.0), key(1.5, 8.0)],
        });
        document.objects = vec![object];
        let count = |document: &Document, moves| {
            let mut all = Vec::new();
            let mut before = -1.0;
            for step in 0..=250 {
                let now = step as f32 * 0.02;
                all.extend(document.sounds_between(moves, before, now));
                before = now;
            }
            all.into_iter()
                .map(|(_, sound, _)| sound)
                .collect::<Vec<_>>()
        };
        assert_eq!(count(&document, Moves::Game), [7, 8, 7, 8, 7]);
        assert_eq!(count(&document, Moves::Nothing), [0; 0]);
        document.clips[0].repeats = false;
        assert_eq!(count(&document, Moves::Game), [7, 8]);
        document.clips[0].in_game = false;
        assert_eq!(count(&document, Moves::Game), [0; 0]);
        assert_eq!(count(&document, Moves::Clip(clip)), [7, 8]);
        // A sound that isn't there any more takes its keys along, and one that is used stays.
        let sound: SoundAsset =
            serde_json::from_str(r#"{"id": 7, "name": "Creak", "file": "creak.ogg"}"#).unwrap();
        document.sounds.push(Arc::new(sound));
        document.check_sounds().unwrap();
        assert_eq!(document.objects[0].tracks[0].keys.len(), 1);
        assert_eq!(document.players(7).count(), 1);
    }
}
