//! Smoke, fire, sparks, dust, rain and snow, on the graphics card.
//!
//! Where a particle is follows from formulas and the time alone, so nothing is moved on from one picture to
//! the next, and any time can be shown at once. (Smoke and fire that flow are different: see fluids.rs.) Only what they hit can't be known from that. So the whole
//! way of a particle is followed with rays once, when it is new (particle_solve.wgsl), and the few places
//! where it bounces or stops are kept in `paths`. Each has the number of the particle with it: one that is
//! missing there, for whatever reason, is looked for again.
//!
//! In each picture, the processor only says which numbers are there now (`Plan`). particle_place.wgsl finds
//! where they are, particle_sort.wgsl puts them in order, and particles.wgsl draws them.

use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    sync::Arc,
};

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Quat, Vec2, Vec3, Vec4};
use wgpu::{BufferUsages as Usage, TextureView};

use crate::{
    fluids::{Fluids, Subject},
    gfx::{self, view},
    particle_settings::{Before, Kind, OnHit, ParticleSettings, Said, SharedSaid, Timing},
    profiler::Profiler,
    rays::World,
    renderer::HDR_FORMAT,
    scene::{Motion, Object, Scene},
    scene_data::{SceneData, rows},
};

/// The most pieces of particles of one emitter, and of all of them. More emitters than that share what
/// there is.
pub const MOST_OF_ONE: usize = 100_000;
pub const MOST: usize = 1 << 18;
/// Of how many pieces the line behind a particle is.
const TRAIL_PIECES: u32 = 8;
/// The most bursts of one emitter that are seen at once.
const MOST_BURSTS: i64 = 64;
/// How many lamps light particles.
const LAMPS: usize = 64;
/// How many changes of an amount stay known at least.
const MOST_AMOUNTS: usize = 4096;
/// The size of the noise for whirls and smoke, in texels.
const NOISE: u32 = 64;
/// Must match `Item` in particle_look.wgsl and `SLICES` in particle_sort.wgsl.
const ITEM_SIZE: u64 = 96;
const SLICES: u64 = 65536;
/// Must match `Path` in particle_paths.wgsl.
const PATH_SIZE: u64 = 208;
const NO_PATH: u32 = u32::MAX;
const GROUP: u32 = 64;

const GRAVITY: f32 = 9.81;

/// A box that particles come out of, or that they fill.
#[derive(Clone)]
pub struct Emitter {
    pub kind: Kind,
    /// `sway` is how much the wind takes them along.
    pub source: Object,
    /// 1 is usual.
    pub amount: f32,
    /// How far they get, in meters.
    pub reach: f32,
    pub settings: ParticleSettings,
    /// What everything random about it comes from. It stays the same while other objects come and go.
    pub seed: u32,
    pub said: SharedSaid,
}

/// Must match `Emitter` in particle_paths.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
struct EmitterData {
    kind: u32,
    material: u32,
    seed: u32,
    on_hit: u32,
    hits: u32,
    version: u32,
    pieces: u32,
    end_size: f32,
    life: f32,
    reach: f32,
    size: f32,
    spread: f32,
    gravity: f32,
    drag: f32,
    swirl: f32,
    bounce: f32,
    wind: Vec3,
    trail: f32,
    end_color: [f32; 3],
    has_end_color: f32,
    first_place: u32,
    place_count: u32,
    place_now: f32,
    place_step: f32,
    size_of_box: Vec3,
    world_moves: f32,
    moved: Vec3,
    has_center: f32,
    moved_boxes: [i32; 3],
    end_opacity: f32,
    falling: Vec3,
    padding_3: u32,
}

/// Must match `Wave` in particle_paths.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
struct Wave {
    emitter: u32,
    first: u32,
    count: u32,
    before: u32,
    pieces_before: u32,
    age: f32,
    step: f32,
    first_path: u32,
    path_count: u32,
    path_start: u32,
    stride: u32,
    place: u32,
}

/// The same before the graphics card needs it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Known {
    first: i64,
    /// How much larger the number of each is than of the one before.
    stride: i64,
    burst: Option<Burst>,
    count: u32,
    age: f64,
    step: f64,
}

/// Particles that come all at once.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Burst {
    number: i64,
    age: f64,
    amount: f32,
    /// Where, if a script asked for it.
    place: Option<Mat4>,
}

/// A time in which particles come at the same pace.
struct Flow {
    since: f64,
    until: f64,
    /// The number of the one that comes at a time, which isn't whole for most times.
    start: (f64, f64),
    /// How many come in a second.
    rate: f64,
}

impl Flow {
    fn number_at(&self, time: f64) -> f64 {
        self.start.1 + (time - self.start.0) * self.rate
    }
}

/// Bursts have numbers that are this far apart, which is more than any has particles.
const BURST_NUMBERS: i64 = 1 << 17;

impl Emitter {
    /// If it is drawn by fluids.rs where that is possible.
    pub fn is_volume(&self) -> bool {
        self.settings.volume && matches!(self.kind, Kind::Smoke | Kind::Fire)
    }

    /// The bursts that scripts asked for and that are still seen: their number, their age as a part of their
    /// life, and where they are.
    pub fn placed_bursts(&self, time: f32) -> Vec<(i64, f32, Mat4)> {
        let life = self.life();
        let bursts = self.bursts(f64::from(time)).into_iter();
        let placed = bursts.filter_map(|burst| {
            let part = (burst.age / life) as f32;
            Some((burst.number, part, burst.place?))
        });
        placed.collect()
    }

    /// How much comes out right now, where 1 is usual: of one burst that a script asked for, or of everything
    /// else.
    pub fn gives_off(&self, time: f32, number: Option<i64>) -> f32 {
        // A burst takes a moment.
        const BURST: f64 = 0.25;
        let time = f64::from(time);
        let steady = match self.settings.timing == Timing::Steady && number.is_none() {
            true => {
                let flows = self.flows().into_iter();
                let now = flows.filter(|flow| flow.since <= time && time < flow.until);
                now.map(|flow| flow.rate / self.rate_of_one()).sum::<f64>() as f32
            }
            false => 0.0,
        };
        let bursts = self.bursts(time).into_iter();
        let bursts = bursts.filter(|burst| match number {
            Some(number) => burst.number == number,
            None => burst.place.is_none(),
        });
        let bursts = bursts.filter(|burst| burst.age < BURST);
        steady + bursts.map(|burst| 1.5 * burst.amount.max(0.0)).sum::<f32>()
    }

    /// How much of what fell is on the ground, from 0 to 1.
    pub fn gathered(&self, time: f64) -> f64 {
        // How many seconds it takes until about two thirds are there, and until about two thirds are gone.
        let [gathers, goes] = match self.kind {
            Kind::Snow => [60.0, 180.0],
            _ => [12.0, 90.0],
        };
        let mut left = self.said().before.map_or(0.0, |before| before.gathered);
        for flow in self.flows().iter().filter(|flow| flow.since <= time) {
            let full = match flow.rate / self.rate_of_one() {
                amount if amount > 0.0 => (0.6 + 0.4 * amount).min(1.0),
                _ => 0.0,
            };
            let pace = if full > left { gathers } else { goes };
            let past = flow.until.min(time) - flow.since;
            left = full + (left - full) * (-past / pace).exp();
        }
        left
    }

    /// If it matters what is in their way.
    pub fn hits(&self) -> bool {
        self.settings.on_hit != OnHit::Pass && self.kind != Kind::Dust
    }

    /// How long the longest-lived are there, in seconds.
    pub fn life(&self) -> f64 {
        let usual = match self.kind {
            Kind::Sparks => (8.0 * self.reach / GRAVITY).sqrt() * 1.1,
            Kind::Fire => 0.5 + 0.5 * self.reach.sqrt(),
            _ => 1.5 + 1.5 * self.reach.sqrt(),
        };
        f64::from(usual * self.settings.lifetime)
    }

    fn said(&self) -> Said {
        let said = self.said.read();
        said.unwrap_or_else(|broken| broken.into_inner()).clone()
    }

    fn pieces(&self) -> u32 {
        match self.settings.trail > 0.0 && !self.kind.fills() {
            true => TRAIL_PIECES,
            false => 1,
        }
    }

    /// How many come each second with an amount of 1.
    fn rate_of_one(&self) -> f64 {
        match self.kind {
            Kind::Sparks => 90.0,
            Kind::Fire => 70.0,
            _ => 14.0,
        }
    }

    /// The times at which they come at different paces, if they come all the time.
    fn flows(&self) -> Vec<Flow> {
        let said = self.said();
        let most = MOST_OF_ONE as f64 / f64::from(self.pieces()) / self.life();
        let rate = |amount: f32| (self.rate_of_one() * f64::from(amount.max(0.0))).min(most);
        let start = said.began + f64::from(self.settings.start);
        // What is there from the start looks as if it always was.
        let mut since = if start > 0.0 { start } else { f64::MIN };
        let mut from = (start, 0.0);
        let mut amount = self.amount;
        if let Some(before) = said.before {
            (since, from, amount) = (before.time, (before.time, before.number), before.amount);
        }
        let mut flows = Vec::new();
        for &(when, next) in &said.amounts {
            if when > from.0 {
                let flow = Flow {
                    since,
                    until: when,
                    start: from,
                    rate: rate(amount),
                };
                from = (when, flow.number_at(when));
                since = when;
                flows.push(flow);
            }
            amount = next;
        }
        flows.push(Flow {
            since,
            until: f64::MAX,
            start: from,
            rate: rate(amount),
        });
        flows
    }

    /// Keeps only the newest changes of the amount, if there are very many.
    pub fn forget(&self) {
        if self.said().amounts.len() < 2 * MOST_AMOUNTS {
            return;
        }
        let flows = self.flows();
        let gathered = (self.said().amounts.get(MOST_AMOUNTS - 1))
            .map_or(0.0, |(when, _)| self.gathered(*when));
        let mut said = self
            .said
            .write()
            .unwrap_or_else(|broken| broken.into_inner());
        let Some(&(when, amount)) = said.amounts.get(MOST_AMOUNTS - 1) else {
            return;
        };
        if let Some(flow) = flows.iter().find(|flow| flow.since == when) {
            said.before = Some(Before {
                time: when,
                amount,
                number: flow.number_at(when),
                gathered,
            });
            said.amounts.drain(..MOST_AMOUNTS);
        }
    }

    /// The bursts that are seen at a time.
    fn bursts(&self, time: f64) -> Vec<Burst> {
        let life = self.life();
        let settings = &self.settings;
        let said = self.said();
        let is_there = |burst: &Burst| (0.0..life).contains(&burst.age);
        let mut bursts = Vec::new();
        // It starts again after each stop.
        let starts = std::iter::once(said.began + f64::from(settings.start))
            .chain(said.stops.iter().filter_map(|(_, end)| *end));
        let stops = (said.stops.iter().map(|(stop, _)| *stop)).chain([f64::MAX]);
        for (round, (start, stop)) in starts.zip(stops).enumerate() {
            let numbers = match settings.timing {
                Timing::Once => 0..1,
                Timing::Repeat => {
                    let every = f64::from(settings.every.max(0.01));
                    let last = ((time - start) / every).floor() as i64;
                    (last - MOST_BURSTS + 1).max(0)..last + 1
                }
                Timing::Steady | Timing::Script => 0..0,
            };
            bursts.extend(numbers.filter_map(|number| {
                let when = start + number as f64 * f64::from(settings.every.max(0.01));
                let changed = said.amounts.iter().rev().find(|(since, _)| *since <= when);
                (when < stop).then_some(Burst {
                    number: 2 * (number + round as i64 * 5003),
                    age: time - when,
                    amount: changed.map_or(self.amount, |(_, amount)| *amount),
                    place: None,
                })
            }));
        }
        let called = (said.calls.iter().enumerate().rev())
            .map(|(number, call)| Burst {
                number: 2 * (said.forgotten + number) as i64 + 1,
                age: time - call.time,
                amount: call.amount.unwrap_or(self.amount),
                place: Some(call.place),
            })
            .skip_while(|burst| burst.age < 0.0)
            .take(MOST_BURSTS as usize);
        bursts.extend(called);
        bursts.retain(is_there);
        bursts
    }

    /// The particles that are there at a time. Of each `stride` of them, only one is. Those that are keep
    /// their number, and so their place, whatever `stride` is.
    fn waves(&self, time: f64, stride: i64) -> Vec<Known> {
        let most = MOST_OF_ONE as f64 / f64::from(self.pieces());
        if self.kind.fills() {
            let sides = self.source.transform.to_scale_rotation_translation().0;
            let in_a_meter = match self.kind {
                Kind::Dust => 25.0,
                Kind::Snow => 7.0,
                _ => 5.0,
            };
            let said = self.said();
            let changed = said.amounts.iter().rev().find(|(since, _)| *since <= time);
            let amount = changed.map_or(self.amount, |(_, amount)| *amount).max(0.0);
            let count = f64::from(in_a_meter * amount * sides.abs().element_product()).min(most);
            return vec![Known {
                first: 0,
                stride: 1,
                burst: None,
                count: (count / stride as f64) as u32,
                age: 0.0,
                step: 0.0,
            }];
        }
        let life = self.life();
        let mut waves = Vec::new();
        if self.settings.timing == Timing::Steady {
            for flow in self.flows() {
                let (since, until) = (flow.since.max(time - life), flow.until.min(time));
                if since > until || flow.rate <= 0.0 {
                    continue;
                }
                let first = (flow.number_at(since) / stride as f64).ceil() as i64;
                let last = flow.number_at(until) / stride as f64;
                // What comes right when the pace changes only counts once.
                let last = match flow.until <= time {
                    true => last.ceil() as i64 - 1,
                    false => last.floor() as i64,
                };
                if last < first {
                    continue;
                }
                let first = first * stride;
                waves.push(Known {
                    first,
                    stride,
                    burst: None,
                    count: (last - first / stride + 1) as u32,
                    age: time - flow.start.0 - (first as f64 - flow.start.1) / flow.rate,
                    step: stride as f64 / flow.rate,
                });
            }
        }
        waves.extend(self.bursts(time).into_iter().map(|burst| {
            let count = f64::from(self.settings.burst * burst.amount.max(0.0)).min(most);
            Known {
                first: burst.number * BURST_NUMBERS,
                stride,
                burst: Some(burst),
                count: (count / stride as f64).ceil() as u32,
                age: burst.age,
                step: 0.0,
            }
        }));
        waves
    }

    /// How bright its light is at a time, from 0 to 1, with a flicker.
    pub fn glow_at(&self, time: f32) -> f32 {
        let time = f64::from(time);
        let life = self.life();
        let steady = match self.settings.timing == Timing::Steady {
            // It takes a while until all are there, and until all are gone.
            true => {
                let there = self.flows().into_iter().map(|flow| {
                    let (since, until) = (flow.since.max(time - life), flow.until.min(time));
                    (until - since).max(0.0) * flow.rate
                });
                (there.sum::<f64>() / (self.rate_of_one() * life)).min(1.0) as f32
            }
            false => 0.0,
        };
        let bursts = self.bursts(time).into_iter().map(|burst| {
            let left = 1.0 - (burst.age / life) as f32;
            left * left * left
        });
        let seed = f64::from(self.seed % 1000) * 0.04;
        let wave = |speed: f64, phase: f64| ((time * speed + phase + seed).sin()) as f32;
        // Three waves that never meet again look like chance.
        let flicker = 0.8 + 0.1 * wave(9.1, 0.0) + 0.06 * wave(17.3, 1.0) + 0.04 * wave(31.7, 2.0);
        (steady + bursts.sum::<f32>()) * flicker
    }

    /// Where its light comes from, above the middle of its box, in meters.
    pub fn glow_height(&self) -> f32 {
        0.3 * self.reach
    }
}

/// Where a thing that physics or a script moves was. Nothing else keeps that.
type Past = VecDeque<(f32, Mat4)>;

/// What the graphics card has to know about the particles of a time.
#[derive(Default)]
struct Plan {
    emitters: Vec<EmitterData>,
    waves: Vec<Wave>,
    places: Vec<[Vec4; 3]>,
    /// How many particles there are, and of how many pieces they are.
    count: u32,
    pieces: u32,
    paths: u32,
}

/// What a `Plan` is made for.
#[derive(Clone, Copy)]
pub struct Moment {
    pub time: f32,
    pub wind: Vec2,
    pub camera: Vec3,
    /// Which way the camera looks.
    pub toward: Vec3,
}

/// The particles of all emitters, so few that there is room for them. Those that are far away and have many
/// give way first.
fn shared_waves(scene: &Scene, moment: Moment, volumes: &[Subject]) -> Vec<Vec<Known>> {
    let time = f64::from(moment.time);
    let waves = |index: usize, stride: i64| {
        let mut waves = scene.emitters[index].waves(time, stride);
        // Those that flow as a volume aren't drawn again.
        for volume in volumes.iter().filter(|volume| volume.emitter == index) {
            waves.retain(|wave| match (volume.burst, wave.burst) {
                (Some(number), burst) => burst.is_none_or(|burst| burst.number != number),
                (None, burst) => burst.is_some_and(|burst| burst.place.is_some()),
            });
        }
        waves
    };
    let mut all: Vec<_> = (scene.emitters.iter().enumerate())
        .map(|(index, emitter)| {
            emitter.forget();
            let place = emitter.source.transform_at(moment.time).w_axis.truncate();
            let away = match emitter.settings.around_camera && emitter.kind.falls() {
                true => 0.0,
                false => place.distance(moment.camera),
            };
            (1, away, waves(index, 1))
        })
        .collect();
    let pieces = |emitter: &Emitter, waves: &[Known]| {
        let count: usize = waves.iter().map(|wave| wave.count as usize).sum();
        count * emitter.pieces() as usize
    };
    loop {
        let each: Vec<_> = (scene.emitters.iter().zip(&all))
            .map(|(emitter, (_, _, waves))| pieces(emitter, waves))
            .collect();
        if each.iter().sum::<usize>() <= MOST {
            break;
        }
        let weight = |index: &usize| each[*index] as f32 * (10.0 + all[*index].1);
        let can = (0..all.len()).filter(|index| all[*index].0 < BURST_NUMBERS);
        let next = can.max_by(|a, b| weight(a).total_cmp(&weight(b)));
        let Some(next) = next else { break };
        let (stride, _, known) = &mut all[next];
        *stride *= 2;
        *known = waves(next, *stride);
    }
    all.into_iter().map(|(.., waves)| waves).collect()
}

/// The lamps that light particles: how many, and then the numbers of those that are nearest.
fn near_lamps(scene: &Scene, moment: Moment) -> Vec<u32> {
    let mut lamps: Vec<_> = (scene.lights.iter().enumerate())
        .map(|(index, light)| {
            let light = light.at(moment.time);
            (
                light.position.distance(moment.camera) - light.range,
                index as u32,
            )
        })
        .collect();
    lamps.sort_by(|a, b| a.0.total_cmp(&b.0));
    lamps.truncate(LAMPS);
    let count = lamps.len() as u32;
    let numbers = lamps.into_iter().map(|(_, index)| index);
    std::iter::once(count).chain(numbers).collect()
}

/// What can stop particles and never moves. Everything that moves is looked at again all the time.
fn obstacles(scene: &Scene) -> u32 {
    let mut hasher = std::hash::DefaultHasher::new();
    for object in scene.objects.iter().filter(|one| one.motion.is_none()) {
        Arc::as_ptr(&scene.meshes[object.mesh]).hash(&mut hasher);
        bytemuck::bytes_of(&object.transform).hash(&mut hasher);
        let material = &scene.materials[object.material];
        // Only some of them stop particles.
        let stops = (material.emission > 0.0, material.see_through);
        (stops, material.is_cut_out()).hash(&mut hasher);
    }
    hasher.finish() as u32
}

/// Changes with everything that decides where its particles go.
fn version_of(emitter: &Emitter, data: &EmitterData, place: Mat4, version: u32) -> u32 {
    let ways = EmitterData {
        // Only how they look, and where the emitter's places happen to be
        material: 0,
        end_color: [0.0; 3],
        has_end_color: 0.0,
        end_size: 1.0,
        end_opacity: 1.0,
        first_place: 0,
        moved: Vec3::ZERO,
        moved_boxes: [0; 3],
        // Turning changes its last digits, and then only what fills it has to know.
        size_of_box: match emitter.kind.fills() {
            true => data.size_of_box,
            false => Vec3::ZERO,
        },
        ..*data
    };
    let mut hasher = std::hash::DefaultHasher::new();
    bytemuck::bytes_of(&ways).hash(&mut hasher);
    let follows = emitter.kind.fills() && !emitter.settings.around_camera;
    if follows || emitter.source.motion.is_none() {
        bytemuck::bytes_of(&place).hash(&mut hasher);
    }
    version.hash(&mut hasher);
    hasher.finish() as u32
}

fn plan(
    scene: &Scene,
    moment: Moment,
    pasts: &HashMap<u32, Past>,
    version: u32,
    has_rays: bool,
    volumes: &[Subject],
) -> Plan {
    let mut plan = Plan::default();
    let world_moves =
        !scene.characters.is_empty() || scene.objects.iter().any(|object| object.motion.is_some());
    for (emitter, waves) in scene
        .emitters
        .iter()
        .zip(shared_waves(scene, moment, volumes))
    {
        let settings = &emitter.settings;
        let count: u32 = waves.iter().map(|wave| wave.count).sum();
        if count == 0 {
            continue;
        }
        let time = moment.time;
        let wind = Vec3::new(moment.wind.x, 0.0, moment.wind.y) * emitter.source.sway;
        let source = emitter.source.transform_at(time);
        let (sides, turn, _) = source.to_scale_rotation_translation();
        let sides = sides.abs();
        let drag = settings.drag.max(0.05);
        let hits = emitter.hits() && has_rays;
        let first_place = plan.places.len() as u32;
        let life = emitter.life() as f32;
        let mut data = EmitterData {
            kind: emitter.kind as u32,
            material: emitter.source.material as u32,
            seed: emitter.seed,
            on_hit: settings.on_hit as u32,
            hits: u32::from(hits),
            pieces: emitter.pieces(),
            end_size: settings.end_size,
            end_opacity: settings.end_opacity,
            life,
            reach: emitter.reach,
            size: settings.size,
            spread: settings.spread,
            gravity: GRAVITY * settings.weight,
            drag,
            swirl: settings.swirl,
            bounce: settings.bounce,
            wind,
            trail: settings.trail,
            end_color: settings.end_color.unwrap_or_default(),
            has_end_color: f32::from(u8::from(settings.end_color.is_some())),
            first_place,
            place_count: 1,
            place_now: 0.0,
            place_step: 1.0,
            size_of_box: sides,
            world_moves: f32::from(u8::from(world_moves)),
            ..EmitterData::zeroed()
        };
        // Different for each emitter, because they can get each other's places in `paths`.
        data.version = version_of(emitter, &data, source, version);
        let mut steady_paths = 0;
        if emitter.kind.fills() {
            let falling = match emitter.kind {
                // Indoors, air is nearly still.
                Kind::Dust => turn.inverse() * wind * 0.1 - Vec3::Y * 0.01,
                _ => wind - Vec3::Y * (data.gravity / drag),
            };
            let around_camera = settings.around_camera && emitter.kind != Kind::Dust;
            let place = match around_camera {
                // More of it is above the camera than below.
                true => Mat4::from_scale_rotation_translation(
                    sides,
                    Quat::IDENTITY,
                    moment.camera + Vec3::Y * 0.2 * sides.y,
                ),
                false => source,
            };
            let falling = match emitter.kind != Kind::Dust && !around_camera {
                true => turn.inverse() * falling,
                false => falling,
            };
            let sides = sides.max(Vec3::splat(1e-3));
            // In whole boxes and the rest, which stays exact however long it takes.
            let moved = DVec3::from(falling) * f64::from(time) / (16.0 * DVec3::from(sides));
            data.size_of_box = sides;
            data.falling = falling;
            data.moved = (moved - moved.floor()).as_vec3();
            data.moved_boxes = moved.floor().as_ivec3().to_array();
            data.has_center = f32::from(u8::from(around_camera));
            // Rarely another number, so that the paths of others stay where they are.
            steady_paths = count.next_power_of_two();
            plan.places.push(rows(place));
        } else {
            // Particles come from where the box was then, so what moves leaves a trail.
            let past = pasts.get(&emitter.seed).filter(|past| past.len() > 1);
            let at = |time: f32| match past {
                Some(past) => {
                    let after = past.partition_point(|(known, _)| *known <= time);
                    past[after.saturating_sub(1)].1
                }
                None => emitter.source.transform_at(time.max(0.0)),
            };
            if emitter.source.motion.is_some() {
                // Always at the same times, so that nobody's start moves afterwards.
                let step = (life / 60.0).max(1.0 / 60.0);
                let newest = (time / step).floor() + 1.0;
                let count = (life / step).ceil() as u32 + 2;
                data.place_step = step;
                data.place_now = newest - time / step;
                data.place_count = count;
                let places = (0..count).map(|back| rows(at((newest - back as f32) * step)));
                plan.places.extend(places);
            } else {
                plan.places.push(rows(source));
            }
            if settings.timing == Timing::Steady {
                // As many as can be there at once, so that no two have the same place. Rarely another number,
                // because all would have to be found again then.
                let steady = waves.iter().filter(|wave| wave.burst.is_none());
                let most = steady
                    .map(|wave| life / wave.step as f32)
                    .fold(0.0, f32::max);
                steady_paths = (most.ceil() as u32 + 3).next_power_of_two();
            }
        }
        // Bursts take turns with rooms for their paths.
        let rooms = 2
            * (waves.iter().filter(|wave| wave.burst.is_some()).count() as u32).next_power_of_two();
        let each = (waves.iter().filter(|wave| wave.burst.is_some()))
            .map(|wave| wave.count)
            .max()
            .unwrap_or(0);
        let first_path = plan.paths;
        // One large burst among many small ones would waste a lot. Then they only lie behind each other.
        let all_bursts: u32 = (waves.iter().filter(|wave| wave.burst.is_some()))
            .map(|wave| wave.count)
            .sum();
        let has_rooms = u64::from(rooms) * u64::from(each) <= 8 * u64::from(all_bursts);
        if hits {
            plan.paths += steady_paths + if has_rooms { rooms * each } else { all_bursts };
        }
        let mut next_burst = first_path + steady_paths;
        let mut taken = Vec::new();
        for wave in waves {
            let pieces = wave.count * data.pieces;
            if wave.count == 0 || (plan.pieces + pieces) as usize > MOST {
                continue;
            }
            let Known {
                first,
                stride,
                burst,
                count,
                age,
                step,
            } = wave;
            let (first_path, path_count) = match burst {
                _ if !hits => (NO_PATH, 1),
                None => (first_path, steady_paths),
                Some(_) if !has_rooms => {
                    next_burst += count;
                    (next_burst - count, 0)
                }
                Some(burst) => {
                    // The same one in each picture, if it isn't taken by chance.
                    let wanted = burst.number.rem_euclid(i64::from(rooms)) as u32;
                    let mut all = (0..rooms).map(|next| (wanted + next) % rooms);
                    let room = all.find(|room| !taken.contains(room)).unwrap_or(0);
                    taken.push(room);
                    (first_path + steady_paths + room * each, 0)
                }
            };
            let place = burst
                .and_then(|burst| burst.place)
                .map_or(NO_PATH, |place| {
                    plan.places.push(rows(place));
                    plan.places.len() as u32 - 1
                });
            plan.waves.push(Wave {
                emitter: plan.emitters.len() as u32,
                first: first as u32,
                count,
                before: plan.count,
                pieces_before: plan.pieces,
                age: age as f32,
                step: step as f32,
                first_path,
                path_count,
                // The first ones have numbers below 0, which shaders can't divide.
                path_start: (first / stride).rem_euclid(i64::from(path_count.max(1))) as u32,
                stride: stride as u32,
                place,
            });
            plan.count += count;
            plan.pieces += count * data.pieces;
        }
        plan.emitters.push(data);
    }
    plan
}

/// Smooth noise that repeats: in red what smoke looks like, and in the others which way air whirls.
fn noise(device: &wgpu::Device, queue: &wgpu::Queue) -> (TextureView, wgpu::Sampler) {
    let size = wgpu::Extent3d {
        width: NOISE,
        height: NOISE,
        depth_or_array_layers: NOISE,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("particle noise"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(NOISE * 4),
        rows_per_image: Some(NOISE),
    };
    queue.write_texture(texture.as_image_copy(), &noise_texels(), layout, size);
    let repeat = wgpu::AddressMode::Repeat;
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("particle noise"),
        address_mode_u: repeat,
        address_mode_v: repeat,
        address_mode_w: repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (texture.create_view(&Default::default()), sampler)
}

fn noise_texels() -> Vec<u8> {
    let chance = |x: u32, y: u32, z: u32, seed: u32| {
        let mut mixed = x | y << 8 | z << 16 | seed << 24;
        mixed = (mixed ^ (mixed >> 16)).wrapping_mul(0x45d9_f3b5);
        mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x2c1b_3c6d);
        ((mixed ^ (mixed >> 16)) >> 8) as f32 / (1 << 24) as f32
    };
    // `cells` random numbers on each side, and something smooth in between.
    let layer = |cells: u32, seed: u32| {
        let known: Vec<f32> = (0..cells.pow(3))
            .map(|at| chance(at % cells, at / cells % cells, at / cells / cells, seed))
            .collect();
        let wide = NOISE / cells;
        let soft: Vec<f32> = (0..wide)
            .map(|at| {
                let part = at as f32 / wide as f32;
                part * part * (3.0 - 2.0 * part)
            })
            .collect();
        move |place: [u32; 3]| {
            let cell = place.map(|at| at / wide);
            let part = place.map(|at| soft[(at % wide) as usize]);
            let corner = |x: u32, y: u32, z: u32| {
                let [x, y, z] = [cell[0] + x, cell[1] + y, cell[2] + z].map(|at| at % cells);
                known[(x + cells * (y + cells * z)) as usize]
            };
            let along = |y, z| corner(0, y, z) + (corner(1, y, z) - corner(0, y, z)) * part[0];
            let across = |z| along(0, z) + (along(1, z) - along(0, z)) * part[1];
            across(0) + (across(1) - across(0)) * part[2]
        }
    };
    let wisps = [layer(4, 1), layer(8, 2), layer(16, 3)];
    let ways = [layer(4, 4), layer(4, 5), layer(4, 6)];
    let mut texels = Vec::with_capacity((NOISE.pow(3) * 4) as usize);
    for at in 0..NOISE.pow(3) {
        let place = [at % NOISE, at / NOISE % NOISE, at / NOISE / NOISE];
        let [low, middle, high] = [0, 1, 2].map(|index: usize| wisps[index](place));
        let wisps = low * 0.55 + middle * 0.3 + high * 0.15;
        texels.push((wisps * 255.0) as u8);
        texels.extend([0, 1, 2].map(|index: usize| (ways[index](place) * 255.0) as u8));
    }
    texels
}

/// Keeps a buffer that is large enough.
struct Room {
    buffer: wgpu::Buffer,
    label: &'static str,
    usage: Usage,
}

impl Room {
    fn new(device: &wgpu::Device, label: &'static str, usage: Usage) -> Self {
        let usage = usage | Usage::STORAGE;
        let buffer = gfx::empty_buffer(device, label, 256, usage);
        Self {
            buffer,
            label,
            usage,
        }
    }

    /// What was in it is gone if it has to grow.
    fn fit(&mut self, device: &wgpu::Device, size: u64) {
        if self.buffer.size() < size {
            // Some more, so that it doesn't grow in every picture.
            let size = (size + size / 4).next_multiple_of(256);
            self.buffer = gfx::empty_buffer(device, self.label, size, self.usage);
        }
    }

    fn write<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[T]) {
        let bytes = bytemuck::cast_slice(data);
        // Shaders ask a buffer how much is in it, so it can't be larger than that.
        if self.buffer.size() == bytes.len() as u64 {
            queue.write_buffer(&self.buffer, 0, bytes);
        } else {
            self.buffer = gfx::buffer(device, self.label, data, self.usage);
        }
    }
}

/// What the engine and the path tracer both need: which particles there are, and what they hit.
pub struct Crowd {
    emitters: Room,
    waves: Room,
    places: Room,
    paths: Room,
    noise: (TextureView, wgpu::Sampler),
    solve: Option<wgpu::ComputePipeline>,
    pasts: HashMap<u32, Past>,
    /// Changes whenever what is in `paths` may not be true any more.
    version: u32,
    obstacles: Option<u32>,
    last_time: f32,
    lamps: Room,
    knew_rays: bool,
    plan: Plan,
    /// What fluids.rs draws instead.
    volumes: Vec<Subject>,
}

impl Crowd {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let room = |label| Room::new(device, label, Usage::COPY_DST);
        Self {
            emitters: room("particle emitters"),
            waves: room("particle waves"),
            places: room("particle places"),
            paths: room("particle paths"),
            noise: noise(device, queue),
            solve: None,
            pasts: HashMap::new(),
            version: 1,
            obstacles: None,
            last_time: 0.0,
            lamps: room("lamps for particles"),
            knew_rays: false,
            plan: Plan::default(),
            volumes: Vec::new(),
        }
    }

    /// Call after every edit of the scene. What doesn't change anything that particles hit costs nothing.
    pub fn scene_changed(&mut self) {
        self.obstacles = None;
    }

    /// Remembers where emitters are that physics or scripts move.
    fn remember(&mut self, scene: &Scene, time: f32) {
        let moved = |emitter: &&Emitter| {
            matches!(
                emitter.source.motion,
                Some(Motion::Placed(_) | Motion::Held(_))
            )
        };
        let moved: Vec<_> = scene.emitters.iter().filter(moved).collect();
        self.pasts
            .retain(|seed, _| moved.iter().any(|one| one.seed == *seed));
        for emitter in moved {
            let past = self.pasts.entry(emitter.seed).or_default();
            if past.back().is_some_and(|(last, _)| *last > time) {
                past.clear();
            }
            if past.back().is_none_or(|(last, _)| *last < time) {
                past.push_back((time, emitter.source.transform_at(time)));
            }
            let life = emitter.life() as f32;
            while past.get(1).is_some_and(|(known, _)| *known < time - life) {
                past.pop_front();
            }
        }
    }

    /// Finds out which particles there are and, with `world`, what new ones hit. False if there are none.
    #[expect(clippy::too_many_arguments, reason = "one for each thing it needs")]
    fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        (frame_buffer, data): (&wgpu::Buffer, &SceneData),
        world: Option<&World>,
        scene: &Scene,
        moment: Moment,
        profiler: &mut Option<&mut Profiler>,
    ) -> bool {
        self.remember(scene, moment.time);
        if self.knew_rays != world.is_some() {
            self.knew_rays = world.is_some();
            self.version = self.version.wrapping_add(1);
        }
        // While time stands still, nothing is looked at again. A game that starts again goes back in time, and
        // has other bursts with the same numbers.
        if self.obstacles.is_none() && moment.time <= self.last_time {
            self.version = self.version.wrapping_add(1);
        }
        self.last_time = moment.time;
        let obstacles = *self.obstacles.get_or_insert_with(|| obstacles(scene));
        self.plan = plan(
            scene,
            moment,
            &self.pasts,
            self.version ^ obstacles,
            world.is_some(),
            &self.volumes,
        );
        let plan = &self.plan;
        if plan.count == 0 {
            return false;
        }
        self.emitters.write(device, queue, &plan.emitters);
        self.waves.write(device, queue, &plan.waves);
        self.places.write(device, queue, &plan.places);
        (self.lamps).write(device, queue, &near_lamps(scene, moment));
        let Some(world) = world.filter(|_| plan.paths > 0) else {
            return true;
        };
        self.paths.fit(device, u64::from(plan.paths) * PATH_SIZE);
        let solve = self.solve.get_or_insert_with(|| {
            let source = include_str!("shaders/particle_solve.wgsl");
            let module = gfx::shader(device, "particle solve", source);
            gfx::compute_pipeline(device, "particle solve", &module, "solve")
        });
        let mut resources = vec![
            (0, frame_buffer.as_entire_binding()),
            (4, self.paths.buffer.as_entire_binding()),
            (5, world.tlas.as_binding()),
            (6, data.objects.as_entire_binding()),
            (7, world.meshes.as_entire_binding()),
            (8, data.vertices.as_entire_binding()),
            (9, data.indices.as_entire_binding()),
        ];
        resources.extend(shared(
            [&self.emitters, &self.waves, &self.places],
            &self.noise,
        ));
        let bindings = gfx::bind(device, &solve.get_bind_group_layout(0), &resources);
        let mut pass = gfx::compute_pass(encoder, profiler, "particle hits");
        pass.set_pipeline(solve);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(plan.count.div_ceil(GROUP), 1, 1);
        true
    }

    /// What every shader that says `//#use particle_paths` reads.
    fn bindings(&self) -> [(u32, wgpu::BindingResource<'_>); 5] {
        shared([&self.emitters, &self.waves, &self.places], &self.noise)
    }
}

fn shared<'a>(
    [emitters, waves, places]: [&'a Room; 3],
    (noise, sampler): &'a (TextureView, wgpu::Sampler),
) -> [(u32, wgpu::BindingResource<'a>); 5] {
    [
        (1, emitters.buffer.as_entire_binding()),
        (2, waves.buffer.as_entire_binding()),
        (3, places.buffer.as_entire_binding()),
        (10, view(noise)),
        (11, wgpu::BindingResource::Sampler(sampler)),
    ]
}

pub struct Inputs<'a> {
    pub data: &'a SceneData,
    /// What rays hit, if this computer can follow them. Without it, nothing is in the way of particles.
    pub world: Option<&'a World>,
    pub frame_buffer: &'a wgpu::Buffer,
    pub views: wgpu::BindingResource<'a>,
    pub shadow_map: &'a TextureView,
    pub shadow_sampler: &'a wgpu::Sampler,
    pub linear_sampler: &'a wgpu::Sampler,
    pub environment: &'a TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
    pub depth: &'a TextureView,
    pub cloud_noise: &'a crate::air::CloudNoise,
    /// Of the technique `volumetrics`, or anything else without it.
    pub fog: &'a TextureView,
    pub hdr: &'a TextureView,
}

/// Draws the particles of the engine's own pictures.
pub struct Particles {
    pub crowd: Crowd,
    fluids: Option<Fluids>,
    place: wgpu::ComputePipeline,
    /// Counting into slices, where each starts, handing out places, and order within slices.
    sort: [wgpu::ComputePipeline; 4],
    pipeline: wgpu::RenderPipeline,
    items: Room,
    order: Room,
    slices: wgpu::Buffer,
    /// What is drawn. See `Drawn` in particle_place.wgsl.
    drawn: wgpu::Buffer,
}

impl Particles {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let module = gfx::shader(device, "particles", include_str!("shaders/particles.wgsl"));
        let target = wgpu::ColorTargetState {
            format: HDR_FORMAT,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::COLOR,
        };
        let triangles = Default::default();
        let source = include_str!("shaders/particle_sort.wgsl");
        let sort = gfx::shader(device, "particle order", source);
        let sort = ["count", "add_up", "hand_out", "tidy"]
            .map(|step| gfx::compute_pipeline(device, "particle order", &sort, step));
        let usage = Usage::STORAGE | Usage::COPY_DST;
        Self {
            crowd: Crowd::new(device, queue),
            fluids: None,
            place: place_pipeline(device, "place"),
            sort,
            pipeline: gfx::render_pipeline(
                device,
                "particles",
                &module,
                triangles,
                None,
                &[Some(target)],
            ),
            items: Room::new(device, "particle items", Usage::COPY_SRC),
            order: Room::new(device, "particle order", Usage::COPY_SRC),
            slices: gfx::empty_buffer(device, "particle slices", SLICES * 4, usage),
            drawn: gfx::empty_buffer(
                device,
                "drawn particles",
                28,
                usage | Usage::INDIRECT | Usage::COPY_SRC,
            ),
        }
    }

    /// Finds where they are and draws them.
    #[expect(clippy::too_many_arguments, reason = "one for each thing it needs")]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        scene: &Scene,
        moment: Moment,
        profiler: &mut Option<&mut Profiler>,
    ) {
        // Before the particles: fire is behind its own sparks more often than before them.
        if scene.emitters.iter().any(Emitter::is_volume) {
            let crowd = &mut self.crowd;
            (crowd.lamps).write(device, queue, &near_lamps(scene, moment));
            let obstacles = crowd.obstacles.unwrap_or_else(|| obstacles(scene));
            let (noise, sampler) = &crowd.noise;
            let fluids = self.fluids.get_or_insert_with(|| Fluids::new(device));
            let known = (obstacles, &crowd.lamps.buffer);
            let noise = (noise, sampler);
            crowd.volumes = fluids.draw(
                device, encoder, inputs, scene, moment, known, noise, profiler,
            );
        } else {
            self.fluids = None;
            self.crowd.volumes.clear();
        }
        let known = (inputs.frame_buffer, inputs.data);
        let world = inputs.world;
        if !(self.crowd).update(
            device, queue, encoder, known, world, scene, moment, profiler,
        ) {
            return;
        }
        let pieces = self.crowd.plan.pieces;
        self.items.fit(device, u64::from(pieces) * ITEM_SIZE);
        self.order.fit(device, u64::from(pieces) * 4);
        queue.write_buffer(
            &self.drawn,
            0,
            bytemuck::cast_slice(&[6, 0, 0, 0, f32::MAX.to_bits(), 0, pieces]),
        );
        encoder.clear_buffer(&self.slices, 0, None);
        let sampler = wgpu::BindingResource::Sampler;
        let entire = wgpu::Buffer::as_entire_binding;
        let items = &self.items.buffer;
        let mut resources = vec![
            (0, entire(inputs.frame_buffer)),
            (4, entire(&self.crowd.paths.buffer)),
            (5, entire(items)),
            (6, entire(&self.drawn)),
            (7, entire(&inputs.data.lights)),
            (17, entire(&self.crowd.lamps.buffer)),
            (12, view(inputs.shadow_map)),
            (13, sampler(inputs.shadow_sampler)),
            (14, inputs.views.clone()),
            (15, view(inputs.fog)),
            (16, sampler(inputs.linear_sampler)),
            (20, view(inputs.environment)),
            (21, sampler(inputs.environment_sampler)),
            (24, view(&inputs.cloud_noise.texture)),
            (25, sampler(&inputs.cloud_noise.sampler)),
        ];
        resources.extend(self.crowd.bindings());
        let place = gfx::bind(device, &self.place.get_bind_group_layout(0), &resources);
        let sorting = [
            (4, entire(items)),
            (5, entire(&self.drawn)),
            (6, entire(&self.slices)),
            (7, entire(&self.order.buffer)),
        ];
        let sorting = [&[0, 1, 2][..], &[2], &[0, 1, 2, 3], &[0, 2, 3]]
            .iter()
            .zip(&self.sort)
            .map(|(used, pipeline)| {
                let used: Vec<_> = used.iter().map(|&at: &usize| sorting[at].clone()).collect();
                gfx::bind(device, &pipeline.get_bind_group_layout(0), &used)
            })
            .collect::<Vec<_>>();
        {
            let mut pass = gfx::compute_pass(encoder, profiler, "particle places");
            let groups = pieces.div_ceil(GROUP);
            pass.set_pipeline(&self.place);
            pass.set_bind_group(0, &place, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
            let groups = [groups, 1, groups, SLICES as u32 / GROUP];
            for ((pipeline, bindings), groups) in self.sort.iter().zip(&sorting).zip(groups) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bindings, &[]);
                pass.dispatch_workgroups(groups, 1, 1);
            }
        }
        let mut resources = vec![
            (0, entire(inputs.frame_buffer)),
            (4, entire(items)),
            (5, entire(&self.order.buffer)),
            (6, entire(&inputs.data.materials)),
            (7, view(inputs.depth)),
        ];
        let used = |(at, _): &(u32, wgpu::BindingResource)| [1, 10, 11].contains(at);
        resources.extend(self.crowd.bindings().into_iter().filter(used));
        let bindings = gfx::bind(device, &self.pipeline.get_bind_group_layout(0), &resources);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particles"),
            color_attachments: &[gfx::draw_on(inputs.hdr)],
            timestamp_writes: (profiler.as_mut()).map(|profiler| profiler.render("particles")),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw_indirect(&self.drawn, 0);
    }
}

fn place_pipeline(device: &wgpu::Device, entry: &str) -> wgpu::ComputePipeline {
    let source = include_str!("shaders/particle_place.wgsl");
    let module = gfx::shader(device, "particle places", source);
    gfx::compute_pipeline(device, "particle places", &module, entry)
}

#[cfg(test)]
impl Particles {
    /// How far away each one is that was drawn last, in the order that they were drawn in.
    pub fn drawn_depths(&self, gpu: &crate::gpu::Gpu) -> Vec<f32> {
        let read = |buffer| bytemuck::pod_collect_to_vec::<u8, u32>(&tests::read(gpu, buffer));
        let count = read(&self.drawn)[1] as usize;
        let (items, order) = (read(&self.items.buffer), read(&self.order.buffer));
        (order[..count].iter())
            .map(|&item| f32::from_bits(items[item as usize * ITEM_SIZE as usize / 4 + 11]))
            .collect()
    }
}

/// Each particle is two pyramids for rays: 6 corners, and 8 triangles.
const CORNERS: [u32; 24] = [
    0, 2, 3, 0, 3, 4, 0, 4, 5, 0, 5, 2, 1, 3, 2, 1, 4, 3, 1, 5, 4, 1, 2, 5,
];

/// The particles for the path tracer: something that rays can hit around each of them.
pub struct Traced {
    pub crowd: Crowd,
    place: wgpu::ComputePipeline,
    items: Room,
    corners: Room,
    indices: Room,
    /// Its size is for this many particles.
    hull: Option<(wgpu::Blas, u32)>,
    tlas: wgpu::Tlas,
    /// How many there are, as the shaders want to know it.
    drawn: Option<wgpu::Buffer>,
    /// Lighting them, and drawing them on what the denoiser made.
    veil: Option<[wgpu::ComputePipeline; 2]>,
}

impl Traced {
    /// What path_trace.wgsl needs to see them, or to do without.
    pub fn code(is_there: bool) -> &'static str {
        match is_there {
            true => concat!(
                include_str!("shaders/particle_look.wgsl"),
                include_str!("shaders/particle_rays.wgsl"),
                include_str!("shaders/path_particles.wgsl")
            ),
            false => include_str!("shaders/no_particles.wgsl"),
        }
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let room = |label, usage| Room::new(device, label, usage);
        Self {
            crowd: Crowd::new(device, queue),
            place: place_pipeline(device, "place_all"),
            items: room("traced particles", Usage::COPY_SRC),
            corners: room("particle corners", Usage::BLAS_INPUT),
            indices: room("particle triangles", Usage::BLAS_INPUT | Usage::COPY_DST),
            hull: None,
            drawn: None,
            veil: None,
            tlas: device.create_tlas(&wgpu::CreateTlasDescriptor {
                label: Some("particles"),
                max_instances: 1,
                flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            }),
        }
    }

    /// Finds where they are at a time. True if what `bindings` gives has changed.
    #[expect(clippy::too_many_arguments, reason = "one for each thing it needs")]
    pub fn follow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        known: (&wgpu::Buffer, &SceneData),
        world: &World,
        scene: &Scene,
        moment: Moment,
    ) -> bool {
        let is_there = (self.crowd).update(
            device,
            queue,
            encoder,
            known,
            Some(world),
            scene,
            moment,
            &mut None,
        );
        if !is_there {
            self.tlas[0] = None;
            self.drawn = None;
            encoder.build_acceleration_structures([], [&self.tlas]);
            return false;
        }
        let pieces = self.crowd.plan.pieces;
        let before = self.items.buffer.clone();
        self.items.fit(device, u64::from(pieces) * ITEM_SIZE);
        self.corners.fit(device, u64::from(pieces) * 6 * 12);
        if self.indices.buffer.size() < u64::from(pieces) * 24 * 4 {
            let indices: Vec<_> = (0..pieces + pieces / 4)
                .flat_map(|piece| CORNERS.map(|corner| piece * 6 + corner))
                .collect();
            self.indices.write(device, queue, &indices);
        }
        let drawn = [0, 0, 0, 0, 0, 0, pieces];
        let drawn = gfx::buffer(device, "traced particle count", &drawn, Usage::STORAGE);
        let mut resources = vec![
            (0, known.0.as_entire_binding()),
            (4, self.crowd.paths.buffer.as_entire_binding()),
            (5, self.items.buffer.as_entire_binding()),
            (6, drawn.as_entire_binding()),
            (8, known.1.materials.as_entire_binding()),
            (9, self.corners.buffer.as_entire_binding()),
        ];
        resources.extend(self.crowd.bindings());
        let bindings = gfx::bind(device, &self.place.get_bind_group_layout(0), &resources);
        {
            let mut pass = gfx::compute_pass(encoder, &mut None, "traced particles");
            pass.set_pipeline(&self.place);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(pieces.div_ceil(GROUP), 1, 1);
        }
        self.drawn = Some(drawn);
        let size = |pieces: u32| wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: pieces * 6,
            index_format: Some(wgpu::IndexFormat::Uint32),
            index_count: Some(pieces * 24),
            // Rays go through most of them.
            flags: wgpu::AccelerationStructureGeometryFlags::empty(),
        };
        if self.hull.as_ref().is_none_or(|(_, most)| *most < pieces) {
            let most = pieces + pieces / 4;
            let blas = device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("particles"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size(most)],
                },
            );
            self.hull = Some((blas, most));
        }
        let (blas, _) = self.hull.as_ref().expect("it was just made");
        let rows = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        self.tlas[0] = Some(wgpu::TlasInstance::new(
            blas,
            rows,
            0,
            0xff,
            0,
            wgpu::AccelerationStructureInstanceFlags::empty(),
        ));
        let size = size(pieces);
        let entry = wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &size,
                vertex_buffer: &self.corners.buffer,
                first_vertex: 0,
                vertex_stride: 12,
                index_buffer: Some(&self.indices.buffer),
                first_index: Some(0),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        };
        encoder.build_acceleration_structures([&entry], [&self.tlas]);
        before != self.items.buffer
    }

    /// Draws those that the last call of `follow` found, without noise, to what the denoiser adds to its picture.
    pub fn draw_veil(
        &mut self,
        gpu: &crate::gpu::Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &crate::renderer::Renderer,
        world: &World,
        veil: &TextureView,
    ) {
        let device = &gpu.device;
        let pipelines = self.veil.get_or_insert_with(|| {
            [
                ("light_up", include_str!("shaders/particle_light.wgsl")),
                ("draw", include_str!("shaders/particle_veil.wgsl")),
            ]
            .map(|(entry, source)| {
                let module = gfx::shader(device, "particle veil", source);
                gfx::compute_pipeline(device, "particle veil", &module, entry)
            })
        });
        let [light, draw] = &pipelines.clone();
        let frame = (0, renderer.frame_buffer().as_entire_binding());
        if let Some(drawn) = &self.drawn {
            let resources = [
                frame.clone(),
                (1, world.tlas.as_binding()),
                (2, self.items.buffer.as_entire_binding()),
                (3, renderer.data().lights.as_entire_binding()),
                (4, drawn.as_entire_binding()),
                (5, self.crowd.lamps.buffer.as_entire_binding()),
            ];
            let bindings = gfx::bind(device, &light.get_bind_group_layout(0), &resources);
            let mut pass = gfx::compute_pass(encoder, &mut None, "particle light");
            pass.set_pipeline(light);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(self.crowd.plan.pieces.div_ceil(GROUP), 1, 1);
        }
        let panorama = renderer.panorama();
        let mut resources = vec![
            frame,
            (1, view(renderer.surfaces().1)),
            (2, view(veil)),
            (20, view(&panorama.view)),
            (21, wgpu::BindingResource::Sampler(&panorama.sampler)),
        ];
        resources.extend(self.bindings());
        let bindings = gfx::bind(device, &draw.get_bind_group_layout(0), &resources);
        let size = renderer.size().into();
        gfx::compute(encoder, &mut None, "particle veil", draw, &bindings, size);
    }

    /// What particle_rays.wgsl reads.
    pub fn bindings(&self) -> [(u32, wgpu::BindingResource<'_>); 4] {
        [
            (11, self.items.buffer.as_entire_binding()),
            (12, view(&self.crowd.noise.0)),
            (13, wgpu::BindingResource::Sampler(&self.crowd.noise.1)),
            (14, self.tlas.as_binding()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{self, Document, Library, Shape},
    };

    use crate::{
        camera::Camera,
        gpu::Gpu,
        renderer::{Frame, Renderer},
        settings::Settings,
    };

    pub fn read(gpu: &Gpu, buffer: &wgpu::Buffer) -> Vec<u8> {
        let usage = Usage::COPY_DST | Usage::MAP_READ;
        let copy = gfx::empty_buffer(&gpu.device, "copy", buffer.size(), usage);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &copy, 0, buffer.size());
        gpu.queue.submit([encoder.finish()]);
        gpu.read_buffer(&copy).unwrap()
    }

    /// Where all particles are at the last of `times`, if the scene was looked at at all of them. The one
    /// that isn't there is `None`.
    fn places(
        gpu: &Gpu,
        times: &[f32],
        change: impl Fn(&mut Vec<document::Object>),
    ) -> Vec<Option<Vec3>> {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = Renderer::new(gpu, scene(change), format, glam::UVec2::splat(64));
        let (device, queue) = (&gpu.device, &gpu.queue);
        let mut world = World::new(
            device,
            queue,
            &renderer.scene,
            renderer.data(),
            crate::rays::Detail::Everything,
            false,
        );
        let mut traced = Traced::new(device, queue);
        for &time in times {
            let frame = Frame {
                camera: Camera::new(Vec3::new(0.0, 1.0, 5.0), Vec3::Y),
                time,
                settings: Settings::parse("none").unwrap(),
                grid: false,
            };
            let uniform = renderer.prepare(&frame);
            renderer.write_frame(&uniform);
            let moment = Moment {
                time,
                wind: Vec2::ZERO,
                camera: frame.camera.position,
                toward: Vec3::NEG_Z,
            };
            let mut encoder = device.create_command_encoder(&Default::default());
            let scene = &renderer.scene;
            world.follow(
                &mut encoder,
                scene,
                renderer.data(),
                moment.camera,
                time,
                None,
            );
            let known = (renderer.frame_buffer(), renderer.data());
            traced.follow(device, queue, &mut encoder, known, &world, scene, moment);
            queue.submit([encoder.finish()]);
        }
        let items: Vec<f32> = bytemuck::pod_collect_to_vec(&read(gpu, &traced.items.buffer));
        let (items, _) = items.as_chunks::<{ ITEM_SIZE as usize / 4 }>();
        (items.iter())
            .take(traced.crowd.plan.pieces as usize)
            .map(|item| (item[7] > 0.001).then(|| Vec3::from_slice(item)))
            .collect()
    }

    /// The ground, a roof two meters above it, and something above the roof.
    fn below_a_roof(
        objects: &mut Vec<document::Object>,
        shape: Shape,
        change: impl Fn(&mut document::Object),
    ) {
        let mut ground = document::Object::new(Shape::Plane);
        ground.scale = Vec3::new(40.0, 1.0, 40.0);
        let mut roof = document::Object::new(Shape::Cube);
        roof.scale = Vec3::new(4.0, 0.2, 4.0);
        roof.position.y = 2.0;
        let mut falling = document::Object::new(shape);
        falling.position.y = 3.0;
        falling.sway = 0.0;
        change(&mut falling);
        objects.extend([ground, roof, falling]);
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn particles_stop_at_what_is_in_their_way() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        let is_under = |place: &Vec3| {
            place.x.abs() < 1.6 && place.z.abs() < 1.6 && (0.1..1.85).contains(&place.y)
        };
        for (shape, at) in [
            (Shape::Rain, 3.0),
            (Shape::Snow, 20.0),
            (Shape::Sparks, 1.0),
        ] {
            let seen = |on_hit: Option<OnHit>| {
                let change = |objects: &mut Vec<document::Object>| {
                    below_a_roof(objects, shape, |falling| {
                        let settings = falling.particles.as_mut().unwrap();
                        settings.around_camera = false;
                        settings.on_hit = on_hit.unwrap_or(settings.on_hit);
                        if shape == Shape::Sparks {
                            (settings.lifetime, falling.power) = (2.5, 20.0);
                        } else {
                            falling.scale = Vec3::new(12.0, 8.0, 12.0);
                            falling.power = 4.0;
                        }
                    });
                };
                let places = places(&gpu, &[at], change);
                places.into_iter().flatten().collect::<Vec<_>>()
            };
            let under = |places: &[Vec3]| places.iter().filter(|place| is_under(place)).count();
            let through = |places: &[Vec3]| places.iter().filter(|place| place.y < -0.05).count();
            let (free, stopped) = (seen(Some(OnHit::Pass)), seen(None));
            println!(
                "{shape:?}: {} and {} of them, {} and {} under the roof",
                free.len(),
                stopped.len(),
                under(&free),
                under(&stopped)
            );
            assert!(under(&free) > 20 && through(&free) > 20, "{shape:?}");
            assert_eq!((under(&stopped), through(&stopped)), (0, 0), "{shape:?}");
            // Next to the roof, they get to the ground. Sparks jump around on the roof.
            let high = match shape {
                Shape::Sparks => 2.1..2.3,
                _ => 0.0..0.3,
            };
            assert!(
                stopped.iter().any(|place| high.contains(&place.y)),
                "{shape:?}"
            );
        }
    }

    #[test]
    #[ignore = "needs a graphics card, or a program that stands in for one"]
    fn a_time_looks_the_same_however_it_is_reached() {
        let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
        for shape in [Shape::Sparks, Shape::Smoke, Shape::Rain] {
            let change = |objects: &mut Vec<document::Object>| below_a_roof(objects, shape, |_| ());
            let all: Vec<_> = (0..=40).map(|step| 1.0 + step as f32 * 0.05).collect();
            let played = places(&gpu, &all, change);
            let jumped = places(&gpu, &[3.0], change);
            let back = places(&gpu, &[9.0, 3.0], change);
            assert!(played.iter().flatten().count() > 20, "{shape:?}");
            for other in [jumped, back] {
                assert_eq!(played.len(), other.len());
                for (a, b) in played.iter().zip(&other) {
                    let same = match (a, b) {
                        (Some(a), Some(b)) => a.distance(*b) < 5e-3,
                        (a, b) => a == b,
                    };
                    assert!(same, "{shape:?}: {a:?} and {b:?}");
                }
            }
        }
    }

    fn scene(change: impl Fn(&mut Vec<document::Object>)) -> Scene {
        let mut document = Document::default();
        document.objects.clear();
        change(&mut document.objects);
        Library::new().scene(&document, Moves::Game)
    }

    fn one(shape: Shape, change: impl Fn(&mut ParticleSettings)) -> Emitter {
        let scene = scene(|objects| {
            let mut object = document::Object::new(shape);
            change(object.particles.as_mut().unwrap());
            objects.push(object);
        });
        scene.emitters[0].clone()
    }

    fn at(scene: &Scene, time: f32) -> Plan {
        let moment = Moment {
            time,
            wind: Vec2::new(2.0, 0.0),
            camera: Vec3::new(0.0, 1.0, 5.0),
            toward: Vec3::NEG_Z,
        };
        plan(scene, moment, &HashMap::new(), 1, true, &[])
    }

    #[test]
    fn as_many_are_there_at_the_start_as_later() {
        for shape in [
            Shape::Smoke,
            Shape::Dust,
            Shape::Sparks,
            Shape::Fire,
            Shape::Snow,
        ] {
            let scene = scene(|objects| objects.push(document::Object::new(shape)));
            let [start, later] = [0.0, 100.0].map(|time| at(&scene, time).count);
            assert!(start > 20, "{shape:?}: {start}");
            assert!(start.abs_diff(later) <= 1, "{shape:?}: {start} {later}");
        }
    }

    #[test]
    fn a_particle_keeps_its_number_and_its_age() {
        let sparks = one(Shape::Sparks, |_| {});
        let [before, after] = [50.0, 50.01].map(|time| sparks.waves(time, 1)[0]);
        let age = |wave: Known, number: i64| wave.age - (number - wave.first) as f64 * wave.step;
        let number = after.first + 5;
        assert!((age(after, number) - age(before, number) - 0.01).abs() < 1e-9);
    }

    #[test]
    fn bursts_come_when_they_should() {
        let counts = |emitter: &Emitter, times: &[f64]| -> Vec<usize> {
            let count = |time: &f64| {
                emitter
                    .waves(*time, 1)
                    .iter()
                    .map(|one| one.count as usize)
                    .sum()
            };
            times.iter().map(count).collect()
        };
        let once = one(Shape::Sparks, |all| {
            (all.timing, all.start, all.burst) = (Timing::Once, 1.0, 50.0);
        });
        assert_eq!(counts(&once, &[0.5, 1.1, 9.0]), [0, 50, 0]);
        let again = one(Shape::Sparks, |all| {
            (all.timing, all.every, all.burst) = (Timing::Repeat, 3.0, 50.0);
        });
        assert_eq!(counts(&again, &[0.1, 2.9, 3.1]), [50, 0, 50]);
        let numbers = |time: f64| again.waves(time, 1)[0].first;
        assert_ne!(numbers(0.1), numbers(3.1));
        let asked = one(Shape::Sparks, |all| {
            (all.timing, all.burst) = (Timing::Script, 50.0)
        });
        assert_eq!(counts(&asked, &[0.1]), [0]);
        asked.said.write().unwrap().burst(4.0, Mat4::IDENTITY);
        assert_eq!(counts(&asked, &[3.9, 4.1, 9.0]), [0, 50, 0]);
    }

    #[test]
    fn what_is_stopped_runs_out() {
        let smoke = one(Shape::Smoke, |_| {});
        smoke.said.write().unwrap().stop(10.0, smoke.amount);
        let count = |time: f64| -> u32 { (smoke.waves(time, 1).iter()).map(|one| one.count).sum() };
        assert!(count(10.0) > count(11.0) && count(11.0) > 0);
        assert_eq!(count(20.0), 0);
        // Those that were there stay when it starts again.
        let before = count(11.0);
        smoke.said.write().unwrap().start(11.0, smoke.amount);
        assert!(count(11.01) >= before && count(11.5) > 0 && count(30.0) >= count(9.0) - 1);
    }

    #[test]
    fn an_amount_can_change_all_the_time() {
        let fire = one(Shape::Fire, |_| {});
        let all = |time: f64| -> Vec<(i64, f64)> {
            let waves = fire.waves(time, 1);
            let each = waves.iter().flat_map(|wave| {
                (0..wave.count).map(|index| {
                    let number = wave.first + i64::from(index);
                    (number, wave.age - f64::from(index) * wave.step)
                })
            });
            each.collect()
        };
        for step in 0..300 {
            let amount = 1.0 + (step as f32 * 0.1).sin();
            let time = 5.0 + f64::from(step) / 60.0;
            (fire.said.write().unwrap()).set_amount(time, amount, fire.amount);
        }
        let (before, after) = (all(8.0), all(8.1));
        // No number comes twice, and those that are still there only got older.
        assert!(before.is_sorted_by(|a, b| a.0 + 1 == b.0), "{before:?}");
        let mut same = 0;
        for (number, age) in &before {
            if let Some((_, later)) = after.iter().find(|(other, _)| other == number) {
                assert!((later - age - 0.1).abs() < 1e-6);
                same += 1;
            }
        }
        assert!(same > before.len() / 2);
    }

    #[test]
    fn numbers_stay_when_old_amounts_are_forgotten() {
        let fire = one(Shape::Fire, |all| all.start = 5.0);
        for step in 0..9000 {
            // Some are more than there can be.
            let amount = 2000.0 * (step % 7) as f32;
            let time = 6.0 + f64::from(step) / 60.0;
            (fire.said.write().unwrap()).set_amount(time, amount, fire.amount);
        }
        let before = fire.waves(160.0, 1);
        fire.forget();
        assert!(fire.said().amounts.len() < 9000);
        let after = fire.waves(160.0, 1);
        let count = |waves: &[Known]| waves.iter().map(|wave| i64::from(wave.count)).sum::<i64>();
        assert_eq!(before[0].first, after[0].first);
        assert!((count(&before) - count(&after)).abs() <= 1);
    }

    #[test]
    fn one_large_burst_needs_no_room_for_many() {
        let scene = scene(|objects| {
            let mut sparks = document::Object::new(Shape::Sparks);
            let all = sparks.particles.as_mut().unwrap();
            (all.timing, all.burst) = (Timing::Script, 100.0);
            objects.push(sparks);
        });
        {
            let mut said = scene.emitters[0].said.write().unwrap();
            said.set_amount(1.0, 1000.0, 1.0);
            said.burst(1.0, Mat4::IDENTITY);
            said.set_amount(1.0, 0.1, 1.0);
            (0..32).for_each(|_| said.burst(1.01, Mat4::IDENTITY));
        }
        let plan = at(&scene, 1.1);
        assert!(plan.count > 50_000 && plan.paths <= 8 * plan.count);
    }

    #[test]
    fn too_many_share_the_room() {
        let scene = scene(|objects| {
            for _ in 0..6 {
                let mut dust = document::Object::new(Shape::Dust);
                dust.scale = Vec3::splat(20.0);
                objects.push(dust);
            }
        });
        let plan = at(&scene, 1.0);
        assert!(plan.pieces as usize <= MOST && plan.pieces as usize > MOST / 2);
        let counts = plan.waves.iter().map(|wave| wave.count);
        assert!(counts.clone().min().unwrap() * 2 + 2 >= counts.max().unwrap());
    }

    #[test]
    fn bursts_share_the_room_too() {
        let scene = scene(|objects| {
            for (burst, x) in [(2000.0, 300.0), (100.0, 0.0)] {
                let mut sparks = document::Object::new(Shape::Sparks);
                (sparks.power, sparks.position.x) = (50.0, x);
                let all = sparks.particles.as_mut().unwrap();
                (all.timing, all.every, all.burst) = (Timing::Repeat, 0.05, burst);
                all.lifetime = 4.0;
                objects.push(sparks);
            }
        });
        let plan = at(&scene, 9.0);
        assert!(plan.pieces as usize <= MOST && plan.pieces as usize > MOST / 2);
        // Those far away give way more.
        let strides = [0, 1].map(|emitter| {
            let mut waves = plan.waves.iter();
            waves.find(|wave| wave.emitter == emitter).unwrap().stride
        });
        assert!(strides[0] > strides[1], "{strides:?}");
    }

    #[test]
    fn no_two_particles_have_the_same_path() {
        for timing in [Timing::Steady, Timing::Repeat] {
            let scene = scene(|objects| {
                for _ in 0..3 {
                    let mut sparks = document::Object::new(Shape::Sparks);
                    let all = sparks.particles.as_mut().unwrap();
                    (all.timing, all.every, all.burst) = (timing, 0.2, 30.0);
                    objects.push(sparks);
                }
            });
            scene.emitters[0]
                .said
                .write()
                .unwrap()
                .burst(6.9, Mat4::IDENTITY);
            for time in [6.95, 7.0] {
                (scene.emitters[0].said.write().unwrap()).burst(time, Mat4::IDENTITY);
            }
            // At the start, some came before 0.
            for time in [0.3, 7.03] {
                let plan = at(&scene, time);
                let paths = plan.waves.iter().flat_map(|wave| {
                    (0..wave.count).map(|index| match wave.path_count {
                        0 => wave.first_path + index,
                        count => wave.first_path + (wave.path_start + index) % count,
                    })
                });
                let mut paths: Vec<_> = paths.collect();
                assert!(paths.iter().all(|path| *path < plan.paths));
                paths.sort_unstable();
                let count = paths.len();
                paths.dedup();
                assert_eq!(paths.len(), count, "{timing:?}");
            }
        }
    }
}
