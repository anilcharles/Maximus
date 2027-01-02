//! What feet, balls and crates leave in soft ground.
//!
//! The marks are a list, and the graphics card only has a map of those around the camera. So nothing is
//! forgotten when somebody walks away and comes back, and a pause or another frame rate changes nothing.
//! The map has a depth for every 2 centimeters. tracks.wgsl looks into it along each ray of the camera, so
//! what is pressed in looks deep, while the mesh stays as it is.

use std::{collections::HashMap, sync::Arc};

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Vec2, Vec3};
use wgpu::BufferUsages;

use crate::{
    animation::Moves,
    characters::{Actor, Cast, Characters},
    editor::{Editor, Play},
    game::Game,
    gfx,
    hearing::Around,
    moments::{LANDED, Stance},
    physics::Physics,
};

/// How deep others can sink into something, in meters.
pub const SOFT: std::ops::RangeInclusive<f32> = 0.0..=0.15;
/// How many squares the map has along each side. Must match tracks.wgsl and tracks_press.wgsl.
const SIDE: u32 = 2048;
/// How long a square is, in meters.
const SQUARE: f32 = 0.02;
/// What comes before the map.
const HEADER: u64 = 16;
/// The map follows the camera in steps of so many squares, because all of it is made again then.
const STEP: i32 = 128;
/// How far around its middle the map knows marks, in meters.
const REACH: f32 = SIDE as f32 * SQUARE * 0.5 - 1.0;
/// The oldest quarter is forgotten when there are more.
const MOST: usize = 40_000;
/// A graphics card allows no more at once.
const MOST_PRESSED: usize = 65_535;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Round,
    Shoe,
    Box,
}

/// Must match tracks_press.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
pub struct Mark {
    place: [f32; 2],
    way: [f32; 2],
    half: [f32; 2],
    depth: f32,
    kind: u32,
}

impl Mark {
    /// `way` is where it points, and `half` is half of its length and width. A `depth` of 1 is as deep as
    /// the ground is soft.
    pub fn new(kind: Kind, place: Vec3, way: Vec3, half: Vec2, depth: f32) -> Self {
        let way = Vec2::new(way.x, way.z).normalize_or(Vec2::X);
        Self {
            place: [place.x, place.z],
            way: way.into(),
            half: half.clamp(Vec2::splat(0.01), Vec2::splat(4.0)).into(),
            depth: depth.clamp(0.0, 1.0),
            kind: kind as u32,
        }
    }

    pub fn place(&self) -> Vec2 {
        self.place.into()
    }
}

/// All marks since the game started.
#[derive(Clone, Default, Debug)]
pub struct Marks {
    marks: Vec<Mark>,
    /// Another number means that they aren't the same with some more at the end.
    run: u64,
}

impl Marks {
    pub fn clear(&mut self) {
        if !self.marks.is_empty() {
            self.marks.clear();
            self.run += 1;
        }
    }

    pub fn add(&mut self, mark: Mark) {
        if self.marks.len() >= MOST {
            self.marks.drain(..MOST / 4);
            self.run += 1;
        }
        self.marks.push(mark);
    }

    #[cfg(test)]
    pub fn all(&self) -> &[Mark] {
        &self.marks
    }
}

/// The map on the graphics card.
pub struct Map {
    pub buffer: wgpu::Buffer,
    /// Nothing while no ground is soft.
    made: Option<Made>,
}

struct Made {
    pipeline: wgpu::ComputePipeline,
    middle: Option<IVec2>,
    /// Which marks are in it.
    run: u64,
    count: usize,
}

impl Map {
    pub fn new(device: &wgpu::Device, is_needed: bool) -> Self {
        let size = if is_needed {
            HEADER + u64::from(SIDE * SIDE) * 4
        } else {
            HEADER + 4
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tracks"),
            size,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let made = is_needed.then(|| {
            let source = include_str!("shaders/tracks_press.wgsl");
            let module = gfx::shader(device, "tracks", source);
            Made {
                pipeline: gfx::compute_pipeline(device, "tracks", &module, "press"),
                middle: None,
                run: 0,
                count: 0,
            }
        });
        Self { buffer, made }
    }

    pub fn is_made(&self) -> bool {
        self.made.is_some()
    }

    /// Presses the new marks into it, or all of them if the camera went on.
    pub fn follow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        marks: &Marks,
        camera: Vec3,
    ) {
        let Some(made) = &mut self.made else { return };
        let squares = (Vec2::new(camera.x, camera.z) / SQUARE).as_ivec2();
        let near = |known: &IVec2| (squares - *known).abs().max_element() <= STEP;
        let middle = made.middle.filter(near);
        let middle =
            middle.unwrap_or_else(|| (squares + STEP / 2).div_euclid(IVec2::splat(STEP)) * STEP);
        let is_new = made.middle != Some(middle) || made.run != marks.run;
        if !is_new && made.count == marks.marks.len() {
            return;
        }
        let first = if is_new { 0 } else { made.count };
        (made.middle, made.run) = (Some(middle), marks.run);
        made.count = marks.marks.len();
        let around = middle.as_vec2() * SQUARE;
        let is_near = |mark: &&Mark| {
            let reach = Vec2::from(mark.half).length() + 0.1;
            (mark.place() - around).abs().max_element() + reach < REACH
        };
        let pressed: Vec<_> = marks.marks[first..]
            .iter()
            .filter(is_near)
            .copied()
            .collect();
        let mut encoder = device.create_command_encoder(&Default::default());
        if is_new {
            encoder.clear_buffer(&self.buffer, HEADER, None);
            queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&middle.to_array()));
        }
        for some in pressed.chunks(MOST_PRESSED) {
            let list = gfx::buffer(device, "marks", some, BufferUsages::STORAGE);
            let layout = made.pipeline.get_bind_group_layout(0);
            let resources = [
                (0, list.as_entire_binding()),
                (1, self.buffer.as_entire_binding()),
            ];
            let bindings = gfx::bind(device, &layout, &resources);
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&made.pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(some.len() as u32, 1, 1);
        }
        queue.submit([encoder.finish()]);
    }
}

/// Who made marks lately, for what comes next.
#[derive(Default)]
pub struct Trackers {
    stances: HashMap<*const Cast, (Arc<Cast>, Option<Stance>)>,
    /// Where the last mark is of each foot, by its object and bone, and of everything else, which has no bone.
    last: HashMap<(usize, usize), Vec3>,
}

/// So far a foot has to go until it leaves another mark, in meters. Less would only be seen as one long one.
const FOOT_MOVED: f32 = 0.06;
/// The same for what rolls or slides.
const SLID: f32 = 0.03;
/// Who has no feet takes steps of this length, in meters.
const STRIDE: f32 = 0.7;
const NO_BONE: usize = usize::MAX;

impl Trackers {
    /// What everything that moves presses into soft ground at this moment.
    fn follow(&mut self, around: &Around, characters: Option<&Characters>, marks: &mut Marks) {
        let Some(physics) = around.physics else {
            return;
        };
        let objects = &around.document.objects;
        let softness = |index: usize| objects.get(index).map_or(0.0, |object| object.soft);
        for (index, object) in objects.iter().enumerate() {
            if object.hidden || physics.is_hidden(index) || physics.is_lying(index) {
                continue;
            }
            match characters.and_then(|characters| characters.moved(index)) {
                Some(actor) => self.walk(around, physics, actor, index, &softness, marks),
                None if around.document.is_player(object) => {
                    self.stride(around, physics, index, &softness, marks);
                }
                None => {}
            }
        }
        for contact in physics.contacts() {
            if softness(contact.ground) <= 0.0 || contact.points.is_empty() {
                continue;
            }
            let count = contact.points.len() as f32;
            let middle = contact.points.iter().sum::<Vec3>() / count;
            if !self.has_moved((contact.object, NO_BONE), middle, SLID) {
                continue;
            }
            let way = contact.turn * Vec3::X;
            let way = way.with_y(0.0).normalize_or(Vec3::X);
            let side = Vec3::new(-way.z, 0.0, way.x);
            let reach = |axis: Vec3| {
                let far = contact
                    .points
                    .iter()
                    .map(|point| (*point - middle).dot(axis).abs());
                far.fold(0.0, f32::max)
            };
            let mark = match contact.radius {
                // As wide as the ball is where the surface around it would be.
                Some(radius) => {
                    let deep = softness(contact.ground).min(radius);
                    let wide = (2.0 * radius * deep - deep * deep).sqrt();
                    Mark::new(Kind::Round, middle, way, Vec2::splat(wide), 1.0)
                }
                None => {
                    let half = Vec2::new(reach(way), reach(side)).max(Vec2::splat(0.03));
                    Mark::new(Kind::Box, middle, way, half, 1.0)
                }
            };
            marks.add(mark);
        }
    }

    fn has_moved(&mut self, who: (usize, usize), place: Vec3, far: f32) -> bool {
        let moved = (self.last.get(&who)).is_none_or(|last| last.distance(place) > far);
        if moved {
            self.last.insert(who, place);
        }
        moved
    }

    fn walk(
        &mut self,
        around: &Around,
        physics: &Physics,
        actor: &Actor,
        index: usize,
        softness: &impl Fn(usize) -> f32,
        marks: &mut Marks,
    ) {
        let known = self.stances.entry(Arc::as_ptr(&actor.cast));
        let (_, stance) = known.or_insert_with(|| (actor.cast.clone(), Stance::new(&actor.cast)));
        let Some(stance) = stance else { return };
        let (low, size, feet) = (stance.low, stance.size, stance.feet.clone());
        let Some((place, turn)) = around.place(index) else {
            return;
        };
        let scale = around.scale(index);
        let rig = &actor.cast.rig;
        // The ground that feet stand on moves them too.
        let animated = rig.places(&actor.read(|playing| playing.animated(around.time, rig)));
        let down = |foot: &usize| (animated[*foot].w_axis.y - low) / size < LANDED;
        let feet: Vec<_> = feet.into_iter().filter(down).collect();
        if feet.is_empty() {
            return;
        }
        let places = actor.places(around.time);
        let tall = size * scale.y.abs();
        for foot in feet {
            let to_world = |bone: usize| place + turn * (places[bone].w_axis.truncate() * scale);
            let ankle = to_world(foot);
            let toes = (rig.bones.iter().enumerate())
                .filter(|(_, bone)| bone.parent == Some(foot))
                .map(|(toe, _)| (to_world(toe) - ankle).with_y(0.0))
                .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
            let toes = toes.filter(|toes| toes.length() > 0.03 * tall);
            let way = toes.unwrap_or(turn * Vec3::Z).normalize_or(Vec3::Z);
            // As long as the feet of most people are for their height.
            let half = Vec2::new(0.085, 0.032) * tall;
            let middle = ankle + way * half.x * 0.55;
            if !self.has_moved((index, foot), middle, FOOT_MOVED) {
                continue;
            }
            let from = ankle + Vec3::Y * 0.3 * tall;
            let found = physics.ray(from, Vec3::NEG_Y, 0.55 * tall, Some(index));
            let ground = found.and_then(|(ground, ..)| ground);
            if ground.is_some_and(|ground| softness(ground) > 0.0) {
                marks.add(Mark::new(Kind::Shoe, middle, way, half, 0.85));
            }
        }
    }

    /// Steps of a player without a body.
    fn stride(
        &mut self,
        around: &Around,
        physics: &Physics,
        index: usize,
        softness: &impl Fn(usize) -> f32,
        marks: &mut Marks,
    ) {
        let Some((place, _)) = around.place(index) else {
            return;
        };
        let last = self.last.get(&(index, NO_BONE)).copied();
        let way = (place - last.unwrap_or(place)).with_y(0.0);
        if !self.has_moved((index, NO_BONE), place, STRIDE) || way == Vec3::ZERO {
            return;
        }
        let way = way.normalize();
        // One foot after the other.
        let side = match self.last.remove(&(index, NO_BONE - 1)) {
            Some(_) => -0.11,
            None => {
                self.last.insert((index, NO_BONE - 1), place);
                0.11
            }
        };
        let middle = place + Vec3::new(-way.z, 0.0, way.x) * side;
        let floor = physics.floor_of(index, true).unwrap_or(place.y - 1.7);
        // Not while it jumps.
        let far = (place.y - floor).max(0.0) + 0.15;
        let found = physics.ray(middle, Vec3::NEG_Y, far, Some(index));
        let ground = found.and_then(|(ground, ..)| ground);
        if ground.is_some_and(|ground| softness(ground) > 0.0) {
            let half = Vec2::new(0.145, 0.055);
            marks.add(Mark::new(Kind::Shoe, middle, way, half, 0.85));
        }
    }
}

impl Marks {
    /// Becomes the same as `other`, which only grows most of the time.
    pub fn follow(&mut self, other: &Self) {
        if self.run != other.run || self.marks.len() > other.marks.len() {
            self.clone_from(other);
        } else {
            (self.marks).extend_from_slice(&other.marks[self.marks.len()..]);
        }
    }
}

impl Editor {
    /// Lets everything that moves leave its marks. Call for every frame.
    pub fn leave_tracks(&mut self) {
        match self.play {
            Play::Stopped => {
                self.marks.clear();
                self.trackers = Trackers::default();
            }
            Play::Paused => {}
            Play::Playing => {
                if !self.document.objects.iter().any(|object| object.soft > 0.0) {
                    return;
                }
                let around = Around {
                    document: &self.document,
                    mixer: &self.document.mixer,
                    physics: self.physics.as_ref(),
                    camera: self.camera,
                    time: self.time,
                    moves: Moves::Game,
                    is_shown: false,
                    clock: 0.0,
                    following: None,
                };
                let characters = self.game.as_ref().map(Game::characters);
                self.trackers.follow(&around, characters, &mut self.marks);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;
    use crate::{
        characters::Animator,
        document::{Body, Document, Library, Object, Shape},
        moments::tests::walker,
    };

    fn floor(soft: f32) -> Object {
        let mut floor = Object::new(Shape::Cube);
        floor.position.y = -0.5;
        floor.scale = vec3(40.0, 1.0, 40.0);
        (floor.body, floor.soft) = (Body::Fixed, soft);
        floor
    }

    fn thing(shape: Shape, position: Vec3) -> Object {
        Object {
            body: Body::Moving,
            position,
            ..Object::new(shape)
        }
    }

    fn around<'a>(document: &'a Document, physics: &'a Physics, time: f32) -> Around<'a> {
        Around {
            document,
            mixer: &document.mixer,
            physics: Some(physics),
            camera: crate::camera::Camera::new(Vec3::Y, Vec3::ZERO),
            time,
            clock: 0.0,
            moves: Moves::Game,
            is_shown: false,
            following: None,
        }
    }

    /// What is pressed into the floor in the seconds after things fall on it.
    fn fall(soft: f32, things: Vec<Object>, rate: f32) -> Marks {
        let mut document = Document::default();
        document.objects = vec![floor(soft)];
        document.objects.extend(things);
        let mut physics = Physics::new(&document, &Library::new()).unwrap();
        let (mut trackers, mut marks) = (Trackers::default(), Marks::default());
        for frame in 0..(3.0 * rate) as u32 {
            let time = frame as f32 / rate;
            physics.advance(time);
            let around = around(&document, &physics, time);
            trackers.follow(&around, None, &mut marks);
        }
        marks
    }

    #[test]
    fn what_falls_leaves_its_outline_only_in_soft_ground() {
        let ball = || thing(Shape::Sphere, vec3(2.0, 1.5, 1.0));
        let cube = || thing(Shape::Cube, vec3(-2.0, 1.5, 0.0));
        assert!(fall(0.0, vec![ball(), cube()], 60.0).all().is_empty());
        let marks = fall(0.1, vec![ball()], 60.0);
        let first = marks.all().first().unwrap();
        assert_eq!(first.kind, Kind::Round as u32);
        assert!(first.place().distance(Vec2::new(2.0, 1.0)) < 0.05);
        // A ball with a radius of 1 m that is 10 cm deep.
        assert!((first.half[0] - 0.436).abs() < 0.01, "{first:?}");
        let marks = fall(0.1, vec![cube()], 60.0);
        let last = marks.all().last().unwrap();
        assert_eq!(last.kind, Kind::Box as u32);
        assert!(
            Vec2::from(last.half).distance(Vec2::splat(0.5)) < 0.05,
            "{last:?}"
        );
        // What lies still leaves no more.
        assert!(marks.all().len() < 12, "{}", marks.all().len());
    }

    #[test]
    fn a_walk_leaves_one_print_for_each_step() {
        let mut document = Document::default();
        let person = Object::new(Shape::Cube);
        document.objects = vec![floor(0.05), person];
        let physics = Physics::new(&document, &Library::new()).unwrap();
        let animator = Animator {
            clip: "Walk".into(),
            ..Animator::default()
        };
        let actor = Actor::new(walker(), &animator, 0.0);
        let (mut trackers, mut marks) = (Trackers::default(), Marks::default());
        for frame in 0..120 {
            let around = around(&document, &physics, frame as f32 / 60.0);
            let soft = |index: usize| document.objects[index].soft;
            trackers.walk(&around, &physics, &actor, 1, &soft, &mut marks);
        }
        // It walks in place, so each foot comes down where it was.
        let sides: Vec<_> = marks.all().iter().map(|mark| mark.place[0]).collect();
        assert_eq!(sides, [-0.2, 0.2]);
        assert!(
            marks
                .all()
                .iter()
                .all(|mark| mark.kind == Kind::Shoe as u32)
        );
    }

    #[test]
    fn a_copy_of_the_marks_keeps_up() {
        let mark = |x: f32| Mark::new(Kind::Round, vec3(x, 0.0, 0.0), Vec3::X, Vec2::ONE, 1.0);
        let (mut own, mut copy) = (Marks::default(), Marks::default());
        for index in 0..MOST + 10 {
            own.add(mark(index as f32));
            if index % 997 == 0 {
                copy.follow(&own);
            }
        }
        copy.follow(&own);
        assert_eq!(copy.all(), own.all());
        assert!(own.all().len() <= MOST);
        assert_eq!(own.all().last(), Some(&mark((MOST + 9) as f32)));
        own.clear();
        own.add(mark(1.0));
        copy.follow(&own);
        assert_eq!(copy.all(), own.all());
    }
}
