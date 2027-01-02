//! Smoke and fire as air that really flows, on the graphics card.
//!
//! Each object that gives off smoke or fire and has `ParticleSettings::volume` gets a grid of cells around
//! it. fluid_steps.wgsl carries heat and smoke along in it, in steps of the same length whatever the frame
//! rate is. fluid_light.wgsl finds how much light gets into it, and fluid_draw.wgsl draws it. Only those near
//! the camera have one. Others, and all in the path tracer, are drawn as particles.

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use wgpu::{TextureUsages as Usage, TextureView};

use crate::{
    gfx::{self, view},
    particle_settings::Kind,
    particles::{Inputs, Moment},
    profiler::Profiler,
    renderer::HDR_FORMAT,
    scene::Scene,
};

/// How many there are at once at most.
const MOST: usize = 4;
/// They are particles from this many times their own height away.
const FAR: f32 = 40.0;
/// How long a step is, in seconds, and how many there are in a picture at most. What takes longer than that
/// runs slower than it should.
const STEP: f32 = 1.0 / 60.0;
const MOST_STEPS: u32 = 4;
/// What is there from the start has burnt for a while: so many steps, which are longer.
const FIRST_STEPS: u32 = 40;
const FIRST_STEP: f32 = 1.0 / 16.0;
/// How often the pressure is evened out in a step. An even number.
const ROUNDS: usize = 20;
/// The most cells on a side.
const MOST_CELLS: u32 = 208;
/// How often it looks for what is in the way while something in the scene moves, in seconds.
const LOOK: f32 = 0.25;
const GROUP: u32 = 4;
/// Cameras of the same scene take turns. A grid that none of them needed for so many pictures goes.
const UNUSED: u32 = 8;

/// Must match `Fluid` in fluid.wgsl.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Pod, Zeroable)]
struct FluidData {
    corner: Vec3,
    cell: f32,
    cells: Vec3,
    step: f32,
    shift: Vec3,
    is_fire: f32,
    wind: Vec3,
    drag: f32,
    source: Vec3,
    strength: f32,
    source_half: Vec3,
    lift: f32,
    color: Vec3,
    cooling: f32,
    end_color: [f32; 3],
    has_end_color: f32,
    fading: f32,
    weight: f32,
    swirl: f32,
    thickness: f32,
    time: f32,
    seed: f32,
    reach: f32,
    has_solid: f32,
    spread: f32,
    unused: [f32; 3],
}

/// Something that has a grid: what comes out of an emitter, or one burst that a script asked for, which stays
/// where it was.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Subject {
    /// Its place among the emitters of the scene.
    pub emitter: usize,
    pub burst: Option<i64>,
    /// Where it is, if not where the emitter is.
    place: Option<Mat4>,
    /// How much of a burst is over.
    part: f32,
}

/// What is drawn as volumes, the nearest first. `goes_on` says if there is a grid for it in which something
/// still is.
fn shown(scene: &Scene, moment: Moment, goes_on: impl Fn(Subject) -> bool) -> Vec<Subject> {
    let mut found = Vec::new();
    let emitters = scene.emitters.iter().enumerate();
    for (index, emitter) in emitters.filter(|(_, emitter)| emitter.is_volume()) {
        let own = Subject {
            emitter: index,
            burst: None,
            place: None,
            part: 0.0,
        };
        let bursts = emitter.placed_bursts(moment.time).into_iter();
        let bursts = bursts.map(|(number, part, place)| Subject {
            burst: Some(number),
            place: Some(place),
            part,
            ..own
        });
        for subject in std::iter::once(own).chain(bursts) {
            let has_grid = goes_on(subject);
            // Those that wait for something don't keep others from being seen.
            let is_idle = subject.burst.is_none() && emitter.gives_off(moment.time, None) <= 0.0;
            if is_idle && !has_grid {
                continue;
            }
            let place = (subject.place).unwrap_or_else(|| emitter.source.transform_at(moment.time));
            let reach = emitter.reach.max(0.1);
            let way = place.w_axis.truncate() + Vec3::Y * 0.5 * reach - moment.camera;
            let away = way.length() / reach;
            if away >= FAR {
                continue;
            }
            // What is behind the camera comes last, and what flows already goes on if it can.
            let is_behind = way.dot(moment.toward) < -reach;
            let order = (away + 1.0) * if is_behind { 4.0 } else { 1.0 };
            found.push((subject, order * if has_grid { 0.75 } else { 1.0 }));
        }
    }
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found.truncate(MOST);
    found.into_iter().map(|(subject, _)| subject).collect()
}

/// Where a grid is and what it has to know. `size` is the least number of cells.
fn plan(subject: Subject, scene: &Scene, moment: Moment, time: f32, size: IVec3) -> FluidData {
    let emitter = &scene.emitters[subject.emitter];
    let settings = &emitter.settings;
    let source = (subject.place).unwrap_or_else(|| emitter.source.transform_at(time));
    let middle = source.w_axis.truncate();
    let axes = [source.x_axis, source.y_axis, source.z_axis];
    let half = axes
        .iter()
        .fold(Vec3::ZERO, |sum, axis| sum + axis.truncate().abs() * 0.5);
    let reach = emitter.reach.max(0.1);
    let is_fire = emitter.kind == Kind::Fire;
    let rise = if is_fire { 2.2 } else { 1.1 } * reach.sqrt();
    let wind = Vec3::new(moment.wind.x, 0.0, moment.wind.y) * emitter.source.sway;
    // Near the ground, the wind is weaker.
    let wind = wind * 0.45;
    // Wind leans it over, and the grid with it.
    let lean = (wind / rise * 0.6).clamp_length_max(1.0) * reach;
    // The same however it is turned, or it would need another grid all the time.
    let side = axes
        .map(|axis| axis.length())
        .into_iter()
        .fold(0.06, f32::max);
    let half = half.clamp(Vec3::splat(0.03), Vec3::splat(side * 0.5));
    let wide = side + reach * if is_fire { 0.8 } else { 1.1 };
    let high = side + reach * 1.6;
    let cell = (high / 104.0).max(wide / 88.0) / settings.detail;
    let fit = |length: f32| ((length / cell).ceil() as i32).next_multiple_of_8();
    let cells = IVec3::new(
        fit(wide + lean.x.abs()),
        fit(high),
        fit(wide + lean.z.abs()),
    );
    let cells = cells.max(size).min(IVec3::splat(MOST_CELLS as i32));
    let low = middle + lean * 0.5 - Vec3::new(0.0, half.y + (reach * 0.08).max(cell), 0.0);
    let all = cells.as_vec3() * cell;
    let corner = low - Vec3::new(all.x, 0.0, all.z) * 0.5;
    // In whole cells, so that nothing gets blurred when it moves along.
    let corner = (corner / cell).round() * cell;
    let life = emitter.life() as f32;
    let strength = emitter.gives_off(time, subject.burst);
    // A burst fades away before its particles would be gone.
    let over = ((subject.part - 0.5) * 2.0).clamp(0.0, 1.0);
    let color = scene.materials[emitter.source.material].color;
    FluidData {
        corner,
        cell,
        cells: cells.as_vec3(),
        step: STEP,
        shift: Vec3::ZERO,
        is_fire: f32::from(u8::from(is_fire)),
        wind,
        drag: settings.drag * if is_fire { 0.2 } else { 0.6 },
        source: middle - corner,
        strength,
        source_half: half,
        lift: if is_fire { 20.0 } else { 5.0 },
        color,
        cooling: match is_fire {
            true => 0.5 * rise / (reach * settings.lifetime),
            false => 0.8 / life,
        },
        end_color: settings.end_color.unwrap_or_default(),
        has_end_color: f32::from(u8::from(settings.end_color.is_some())),
        fading: 0.9 / life,
        weight: 9.81 * settings.weight,
        swirl: 0.5 + 2.0 * settings.swirl / reach.sqrt(),
        thickness: if is_fire { 8.0 } else { 14.0 }
            * emitter.amount.clamp(0.1, 10.0)
            * settings.size
            * (1.0 - over * over * (3.0 - 2.0 * over))
            / (2.0 * half.x + 0.2 * reach),
        time,
        seed: (emitter.seed % 1000) as f32 * 0.001,
        reach,
        has_solid: 0.0,
        // Little of it for what rises by itself, and much in an explosion.
        spread: settings.spread * settings.spread * strength.min(3.0) * rise * cell
            / half.min_element().max(cell),
        unused: [0.0; 3],
    }
}

trait Multiple {
    fn next_multiple_of_8(self) -> Self;
}

impl Multiple for i32 {
    fn next_multiple_of_8(self) -> Self {
        (self.max(8) + 7) / 8 * 8
    }
}

/// One grid.
struct Grid {
    key: (u32, Option<i64>),
    /// In which picture it was seen last.
    used: u32,
    /// What it was made for: nothing of it fits another size of cells.
    data: FluidData,
    /// What was asked for in the last picture, and when that was.
    asked: (FluidData, f32, u32),
    /// Until when it was moved on.
    time: f32,
    velocity: [TextureView; 2],
    matter: [TextureView; 2],
    pressure: [TextureView; 2],
    whirls: TextureView,
    solid: TextureView,
    light: TextureView,
    /// What was in the way when `solid` was found, and when and where that was.
    known: Option<(u32, f32, Vec3)>,
    /// When something came out of it last.
    last: f32,
}

fn volume(device: &wgpu::Device, label: &str, cells: IVec3) -> TextureView {
    let [width, height, depth_or_array_layers] = cells.to_array().map(|side| side as u32);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: Usage::TEXTURE_BINDING | Usage::STORAGE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

impl Grid {
    fn new(device: &wgpu::Device, key: (u32, Option<i64>), data: FluidData, time: f32) -> Self {
        let cells = data.cells.as_ivec3();
        let new = |label| volume(device, label, cells);
        let two = |label| [new(label), new(label)];
        Self {
            key,
            used: 0,
            data,
            asked: (data, f32::MIN, 0),
            time,
            velocity: two("air"),
            matter: two("smoke and heat"),
            pressure: two("air pressure"),
            whirls: new("whirls"),
            solid: new("solid cells"),
            light: volume(device, "light in smoke", cells / 2),
            known: None,
            last: f32::MIN,
        }
    }
}

const STEPS: [&str; 6] = [
    "find_whirls",
    "move_air",
    "find_outflow",
    "even_out",
    "push_apart",
    "move_matter",
];

pub struct Fluids {
    grids: Vec<Grid>,
    pictures: u32,
    steps: [wgpu::ComputePipeline; 6],
    solid: Option<wgpu::ComputePipeline>,
    light: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
}

impl Fluids {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = gfx::shader(device, "fluid", include_str!("shaders/fluid_steps.wgsl"));
        let steps = STEPS.map(|step| gfx::compute_pipeline(device, step, &module, step));
        let module = gfx::shader(
            device,
            "light in smoke",
            include_str!("shaders/fluid_light.wgsl"),
        );
        let light = gfx::compute_pipeline(device, "light in smoke", &module, "light_up");
        let module = gfx::shader(device, "volumes", include_str!("shaders/fluid_draw.wgsl"));
        let target = wgpu::ColorTargetState {
            format: HDR_FORMAT,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::COLOR,
        };
        // Its far sides, which are there even if the camera is inside.
        let sides = wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Front),
            ..Default::default()
        };
        let draw = gfx::render_pipeline(device, "volumes", &module, sides, None, &[Some(target)]);
        Self {
            grids: Vec::new(),
            pictures: 0,
            steps,
            solid: None,
            light,
            draw,
        }
    }

    /// Moves them on to the time of the picture and draws them. `obstacles` changes with what is in the way,
    /// and `lamps` has those that are near.
    #[expect(clippy::too_many_arguments, reason = "one for each thing it needs")]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Inputs,
        scene: &Scene,
        moment: Moment,
        (obstacles, lamps): (u32, &wgpu::Buffer),
        (noise, noise_sampler): (&TextureView, &wgpu::Sampler),
        profiler: &mut Option<&mut Profiler>,
    ) -> Vec<Subject> {
        self.pictures = self.pictures.wrapping_add(1);
        let pictures = self.pictures;
        let key_of = |subject: Subject| (scene.emitters[subject.emitter].seed, subject.burst);
        let shown = shown(scene, moment, |subject| {
            let life = scene.emitters[subject.emitter].life() as f32;
            let mut grids = self.grids.iter();
            let grid = grids.find(|grid| grid.key == key_of(subject));
            grid.is_some_and(|grid| (0.0..4.0 * life).contains(&(moment.time - grid.last)))
        });
        (self.grids).retain(|grid| pictures.wrapping_sub(grid.used) < UNUSED);
        let entire = wgpu::Buffer::as_entire_binding;
        let sampler = wgpu::BindingResource::Sampler;
        let moves = !scene.characters.is_empty()
            || scene.objects.iter().any(|object| object.motion.is_some());
        // The farthest first, as they are drawn.
        for &subject in shown.iter().rev() {
            let emitter = &scene.emitters[subject.emitter];
            let key = key_of(subject);
            let found = self.grids.iter().position(|grid| grid.key == key);
            let size = found.map_or(IVec3::ZERO, |at| self.grids[at].data.cells.as_ivec3());
            let now = plan(subject, scene, moment, moment.time, size);
            // Other cells, or a time that it can't get to step by step.
            let goes_on = |grid: &Grid| {
                grid.data.cell == now.cell
                    && grid.data.cells == now.cells
                    && (-1e-4..1.0).contains(&(moment.time - grid.time))
                    // It or something in its way was edited while time stands still
                    && (moment.time != grid.asked.1 || (grid.asked.0, grid.asked.2) == (now, obstacles))
            };
            let at = match found.filter(|&at| goes_on(&self.grids[at])) {
                Some(at) => at,
                None => {
                    self.grids.retain(|grid| grid.key != key);
                    let began = moment.time - FIRST_STEPS as f32 * FIRST_STEP;
                    // Before a burst, there was nothing.
                    let began = began.max(match subject.burst {
                        Some(_) => moment.time - subject.part * emitter.life() as f32,
                        None => began,
                    });
                    self.grids.push(Grid::new(device, key, now, began));
                    self.grids.len() - 1
                }
            };
            let grid = &mut self.grids[at];
            grid.asked = (now, moment.time, obstacles);
            grid.used = pictures;
            let behind = moment.time - grid.time;
            let (count, step) = match behind > 1.0 {
                true => (FIRST_STEPS, FIRST_STEP),
                false => (((behind / STEP + 1e-3) as u32).min(MOST_STEPS), STEP),
            };
            for number in 0..count {
                let time = match behind > MOST_STEPS as f32 * STEP && count == MOST_STEPS {
                    // It can't keep up.
                    true => moment.time - (count - 1 - number) as f32 * step,
                    false => grid.time + step,
                };
                let mut data = plan(subject, scene, moment, time, grid.data.cells.as_ivec3());
                data.step = step;
                data.shift = ((data.corner - grid.data.corner) / data.cell).round();
                if data.strength > 0.0 {
                    grid.last = time;
                }
                grid.time = time;
                // Nothing is left of it.
                if time - grid.last > 4.0 * emitter.life() as f32 {
                    grid.data = data;
                    continue;
                }
                let stale = grid.known.is_none_or(|(known, when, corner)| {
                    known != obstacles
                        || corner != data.corner
                        || moves && !(0.0..LOOK).contains(&(time - when))
                });
                data.has_solid = f32::from(u8::from(inputs.world.is_some()));
                let uniform = gfx::buffer(device, "fluid", &[data], wgpu::BufferUsages::UNIFORM);
                if let Some(world) = inputs.world.filter(|_| stale) {
                    let solid = self.solid.get_or_insert_with(|| {
                        let source = include_str!("shaders/fluid_solid.wgsl");
                        let module = gfx::shader(device, "solid cells", source);
                        gfx::compute_pipeline(device, "solid cells", &module, "find_solid")
                    });
                    let resources = [
                        (1, world.tlas.as_binding()),
                        (30, entire(&uniform)),
                        (36, view(&grid.solid)),
                    ];
                    let mut pass = gfx::compute_pass(encoder, profiler, "solid cells");
                    run(device, &mut pass, solid, &resources, data.cells);
                    grid.known = Some((obstacles, time, data.corner));
                }
                // The profiler has no room for all of the first ones.
                let mut no_profiler = None;
                let timed = match number + 1 == count {
                    true => &mut *profiler,
                    false => &mut no_profiler,
                };
                let mut pass = gfx::compute_pass(encoder, timed, "fluid");
                let [a, b] = [&grid.velocity[0], &grid.velocity[1]];
                let [p, q] = [&grid.pressure[0], &grid.pressure[1]];
                let (whirls, solid) = (&grid.whirls, &grid.solid);
                let chance = [(10, view(noise)), (11, sampler(noise_sampler))];
                let smooth = (16, sampler(inputs.linear_sampler));
                let own = (30, entire(&uniform));
                let mut go = |step: usize, resources: &[(u32, wgpu::BindingResource)]| {
                    run(device, &mut pass, &self.steps[step], resources, data.cells);
                };
                go(0, &[own.clone(), (31, view(a)), (36, view(whirls))]);
                let [first, second] = chance.clone();
                go(
                    1,
                    &[
                        first.clone(),
                        second.clone(),
                        smooth.clone(),
                        own.clone(),
                        (31, view(a)),
                        (32, view(&grid.matter[0])),
                        (34, view(solid)),
                        (35, view(whirls)),
                        (36, view(b)),
                    ],
                );
                go(
                    2,
                    &[
                        own.clone(),
                        (31, view(b)),
                        (33, view(p)),
                        (34, view(solid)),
                        (36, view(q)),
                    ],
                );
                for round in 0..ROUNDS + 1 {
                    let (from, to) = if round % 2 == 0 { (q, p) } else { (p, q) };
                    go(3, &[own.clone(), (33, view(from)), (36, view(to))]);
                }
                go(
                    4,
                    &[own.clone(), (31, view(b)), (33, view(p)), (36, view(a))],
                );
                go(
                    5,
                    &[
                        first,
                        second,
                        smooth,
                        own,
                        (31, view(a)),
                        (32, view(&grid.matter[0])),
                        (34, view(solid)),
                        (36, view(&grid.matter[1])),
                    ],
                );
                drop(pass);
                grid.matter.swap(0, 1);
                grid.data = data;
            }
            if moment.time - grid.last > 4.0 * emitter.life() as f32 {
                continue;
            }
            let data = FluidData {
                color: now.color,
                end_color: now.end_color,
                has_end_color: now.has_end_color,
                thickness: now.thickness,
                ..grid.data
            };
            let uniform = gfx::buffer(device, "fluid", &[data], wgpu::BufferUsages::UNIFORM);
            let matter = &grid.matter[0];
            let resources = [
                (0, entire(inputs.frame_buffer)),
                (7, entire(&inputs.data.lights)),
                (12, view(inputs.shadow_map)),
                (13, sampler(inputs.shadow_sampler)),
                (14, inputs.views.clone()),
                (16, sampler(inputs.linear_sampler)),
                (17, entire(lamps)),
                (24, view(&inputs.cloud_noise.texture)),
                (25, sampler(&inputs.cloud_noise.sampler)),
                (30, entire(&uniform)),
                (32, view(matter)),
                (36, view(&grid.light)),
            ];
            {
                let mut pass = gfx::compute_pass(encoder, profiler, "light in smoke");
                run(device, &mut pass, &self.light, &resources, data.cells / 2.0);
            }
            let resources = [
                (0, entire(inputs.frame_buffer)),
                (7, view(inputs.depth)),
                (10, view(noise)),
                (11, sampler(noise_sampler)),
                (15, view(inputs.fog)),
                (16, sampler(inputs.linear_sampler)),
                (20, view(inputs.environment)),
                (21, sampler(inputs.environment_sampler)),
                (30, entire(&uniform)),
                (32, view(matter)),
                (37, view(&grid.light)),
            ];
            let bindings = gfx::bind(device, &self.draw.get_bind_group_layout(0), &resources);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("volumes"),
                color_attachments: &[gfx::draw_on(inputs.hdr)],
                timestamp_writes: (profiler.as_mut()).map(|profiler| profiler.render("volumes")),
                ..Default::default()
            });
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, &bindings, &[]);
            pass.draw(0..36, 0..1);
        }
        shown
    }
}

fn run(
    device: &wgpu::Device,
    pass: &mut wgpu::ComputePass,
    pipeline: &wgpu::ComputePipeline,
    resources: &[(u32, wgpu::BindingResource)],
    cells: Vec3,
) {
    let bindings = gfx::bind(device, &pipeline.get_bind_group_layout(0), resources);
    let [x, y, z] = cells.to_array().map(|side| (side as u32).div_ceil(GROUP));
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bindings, &[]);
    pass.dispatch_workgroups(x, y, z);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        document::{self, Document, Library, Shape},
        particle_settings::{Call, Said, Timing},
    };

    fn still() -> Moment {
        Moment {
            time: 1.0,
            wind: glam::Vec2::ZERO,
            camera: Vec3::ZERO,
            toward: Vec3::NEG_Z,
        }
    }

    fn scene(count: usize, change: impl Fn(&mut document::Object)) -> Scene {
        let mut document = Document::default();
        for number in 0..count {
            let mut object = document::Object::new(Shape::Fire);
            object.name = format!("Fire {number}");
            object.position = Vec3::new(0.0, 0.5, 3.0 * number as f32);
            let mut settings = object.particle_settings().unwrap();
            settings.volume = true;
            object.particles = Some(settings);
            change(&mut object);
            document.objects.push(object);
        }
        Library::new().scene(&document, Moves::Game)
    }

    fn whole(emitter: usize) -> Subject {
        Subject {
            emitter,
            burst: None,
            place: None,
            part: 0.0,
        }
    }

    #[test]
    fn a_turned_volume_keeps_its_grid() {
        let data = [0.0, 20.0, 45.0].map(|angle| {
            let scene = scene(1, |object| {
                object.scale = Vec3::new(1.0, 0.2, 0.4);
                object.rotation = Vec3::splat(angle);
            });
            plan(whole(0), &scene, still(), 1.0, IVec3::ZERO)
        });
        assert!(data.iter().all(|one| one.cell == data[0].cell));
    }

    #[test]
    fn only_the_nearest_are_volumes() {
        let scene = scene(7, |_| ());
        let moment = Moment {
            camera: Vec3::new(0.0, 1.0, 18.0),
            ..still()
        };
        let near = |moment| -> Vec<_> {
            let shown = shown(&scene, moment, |_| false).into_iter();
            shown.map(|subject| subject.emitter).collect()
        };
        assert_eq!(near(moment), [6, 5, 4, 3]);
        // Those behind the camera only if there is room.
        let back = Moment {
            camera: Vec3::new(0.0, 1.0, 10.5),
            toward: Vec3::Z,
            ..moment
        };
        assert_eq!(near(back)[..3], [4, 5, 6]);
        let away = Moment {
            camera: Vec3::splat(5000.0),
            ..moment
        };
        assert!(near(away).is_empty());
    }

    #[test]
    fn a_grid_has_room_for_what_rises_in_it() {
        for (reach, side) in [(0.3, 0.1), (1.0, 0.5), (30.0, 4.0), (1.0, 40.0)] {
            let scene = scene(1, |object| {
                object.reach = reach;
                object.scale = Vec3::splat(side);
            });
            let moment = Moment {
                wind: glam::Vec2::new(4.0, 1.0),
                ..still()
            };
            let data = plan(whole(0), &scene, moment, 1.0, IVec3::ZERO);
            let size = data.cells * data.cell;
            assert!(data.cells.max_element() <= MOST_CELLS as f32, "{data:?}");
            assert!(size.y > reach + data.source.y, "{data:?}");
            let low = data.source - data.source_half;
            let high = data.source + data.source_half;
            assert!(
                low.cmpge(Vec3::ZERO).all() && high.cmple(size).all(),
                "{data:?}"
            );
            assert!(data.strength > 0.5);
        }
    }

    #[test]
    fn a_burst_takes_only_a_moment() {
        let scene = scene(1, |object| {
            object.particles.as_mut().unwrap().timing = Timing::Once;
        });
        let fire = &scene.emitters[0];
        assert!(fire.gives_off(0.1, None) > 1.0);
        assert_eq!(fire.gives_off(0.5, None), 0.0);
    }

    #[test]
    fn explosions_stay_where_they_were_and_others_have_room() {
        let scene = scene(6, |object| {
            object.particles.as_mut().unwrap().timing = Timing::Script;
        });
        assert!(shown(&scene, still(), |_| false).is_empty());
        let place = |x| Mat4::from_translation(Vec3::new(x, 0.0, -3.0));
        let call = |time, x| Call {
            time,
            place: place(x),
            amount: None,
        };
        *scene.emitters[5].said.write().unwrap() = Said {
            calls: vec![call(0.8, 1.0), call(0.9, -1.0)],
            ..Said::default()
        };
        let shown = shown(&scene, still(), |_| false);
        assert_eq!(shown.len(), 2);
        for subject in shown {
            let data = plan(subject, &scene, still(), 1.0, IVec3::ZERO);
            assert_eq!((data.corner + data.source).x.abs(), 1.0);
            assert!(data.strength > 1.0);
        }
    }
}
