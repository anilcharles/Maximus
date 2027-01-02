//! Measures whether a technique is worth its time: the same scene with and without it, in turns, from
//! the same places. A run only counts if what it measured was really drawn.

use std::{
    collections::VecDeque,
    error::Error,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

use glam::{UVec2, Vec3};
use serde_json::{Value, json};
use wgpu::BufferUsages as Usage;

use crate::{
    animation::Moves,
    bench,
    camera::Camera,
    gfx,
    gpu::Gpu,
    mesh::Mesh,
    picture::Canvas,
    profiler::Profiler,
    renderer::{Frame, Renderer, Savings},
    scene::{Object, Scene},
    scene_data::Keeping,
    settings::Settings,
};

/// Frames before measuring starts, and frames measured, in each run.
const LENGTH: (u32, u32) = (30, 50);
/// How many frames the processor is ahead of the graphics card in a window, at most.
const AHEAD: usize = 2;
/// Runs that count, of each kind.
const RUNS: usize = 3;
/// How often a picture is saved along the path of a camera, in frames.
const PICTURES: u32 = 30;
/// More than this, and something is wrong with the computer or the scene.
const MOST_RUNS: usize = 6;
/// How fast the camera moves to the side, in meters per second, and for how long in one direction.
const SPEED: f32 = 60.0;
const TURN: f32 = 2.0;
/// How far apart the places are where the height of the ground is known, in meters.
const STEP: f32 = 4.0;
/// Higher than any ground, in meters.
const HIGH: f32 = 20_000.0;
/// What can be ground reaches further than this from its middle, in meters.
const LARGE: f32 = 40.0;
/// After techniques: upscaling without MetalFX.
const OWN: &str = "~own";
/// The same, without the first of `Savings`.
const NO_SHADOWS_KEPT: &str = "~redrawn";
/// The same, with another number in `Savings`, such as `high~shadows4`.
const SHADOW_ERROR: &str = "~shadows";
const GROUND_ERROR: &str = "~ground";
/// The same, with materials that are worked out while triangles are drawn.
/// The same, with light probes in every so many frames.
const LIGHT_GAP: &str = "~gap";
const TOGETHER: &str = "~together";
/// A run ends at a frame that takes longer, in seconds. The system stops a graphics card that is busy
/// for much longer, and nothing else on the screen moves until then.
const TOO_LONG: f64 = 1.0;
const TOO_SLOW: &str = "a frame took too long";
/// Frames that may take longer, because something is prepared in them.
const FIRST: u32 = 8;
/// How long one of those may take, in seconds.
const LONGEST: f64 = 5.0;
/// A scene with more triangles isn't drawn without culling.
const MOST_TRIANGLES: usize = 100_000_000;
/// Rays in each direction, to see if there is anything that they can hit.
const RAYS: u32 = 16;

pub struct Options {
    /// Where results are added, one in each line.
    pub file: PathBuf,
    pub scene: PathBuf,
    /// The first is compared with each of the others.
    pub settings: Vec<String>,
    /// As `name:x,y,z:x,y,z`, from where and to where. None is the view that the scene was saved with.
    pub views: Vec<String>,
    pub size: UVec2,
    /// Saves pictures of every view and along every path, and measures nothing.
    pub pictures_only: bool,
}

fn place(text: &str) -> Option<Vec3> {
    let parts: Vec<f32> = (text.split(',').map(str::parse))
        .collect::<Result<_, _>>()
        .ok()?;
    Some(Vec3::from_array(parts.try_into().ok()?))
}

fn view(text: &str) -> Result<(String, Camera), String> {
    let parts: Vec<_> = text.split(':').collect();
    let known = match parts[..] {
        [name, from, to] => place(from).zip(place(to)).map(|places| (name, places)),
        _ => None,
    };
    let (name, (from, to)) = known.ok_or_else(|| format!("not a view: {text:?}"))?;
    Ok((name.into(), Camera::new(from, to)))
}

/// The height of the ground below the camera at the start, and then after every `STEP` to the side.
/// `None` where there is none.
fn ground(scene: &Scene, start: &Camera) -> Vec<Option<f32>> {
    let side = start.forward().cross(Vec3::Y).normalize_or_zero();
    let sizes: Vec<_> = scene.meshes.iter().map(|mesh| mesh.bounds().1).collect();
    let size = |object: &Object| sizes[object.mesh] * object.transform_at(0.0).x_axis.length();
    let large: Vec<_> = (scene.objects.iter())
        .filter(|object| size(object) > LARGE)
        .collect();
    (0..=(SPEED * TURN / STEP) as u32)
        .map(|step| {
            let from = (start.position + side * STEP * step as f32).with_y(HIGH);
            let heights = large.iter().filter_map(|object| {
                let into = object.transform_at(0.0).inverse();
                let (from, along) = (
                    into.transform_point3(from),
                    into.transform_vector3(Vec3::NEG_Y),
                );
                let length = along.length();
                let way = scene.meshes[object.mesh].hit(from, along / length)?;
                Some(HIGH - way / length)
            });
            heights.reduce(f32::max)
        })
        .collect()
}

/// Follows the camera to one side and back again. It stays as high above the ground as it was, where
/// that rises.
fn moved(start: &Camera, time: f32, ground: &[Option<f32>]) -> Camera {
    let side = start.forward().cross(Vec3::Y).normalize_or_zero();
    let part = time.rem_euclid(2.0 * TURN);
    let far = SPEED * part.min(2.0 * TURN - part);
    let first = ground.first().copied().flatten();
    let rise = |step: usize| match (ground.get(step).copied().flatten(), first) {
        (Some(here), Some(first)) => (here - first).max(0.0),
        _ => 0.0,
    };
    let step = far / STEP;
    let (low, high) = (rise(step as usize), rise(step as usize + 1));
    let way = side * far + Vec3::Y * (low + (high - low) * step.fract());
    Camera::new(start.position + way, start.position + way + start.forward())
}

/// How many of some rays that the camera could send hit something in `world`.
fn hits(gpu: &Gpu, renderer: &Renderer, camera: &Camera) -> Result<Option<u32>, Box<dyn Error>> {
    let Some(world) = renderer.ray_world() else {
        return Ok(None);
    };
    let device = &gpu.device;
    let code = format!(
        "enable wgpu_ray_query;
@group(0) @binding(0) var world: acceleration_structure;
@group(0) @binding(1) var<uniform> camera: array<vec4f, 4>;
@group(0) @binding(2) var<storage, read_write> count: atomic<u32>;
@compute @workgroup_size({RAYS}, {RAYS})
fn main(@builtin(local_invocation_id) id: vec3u) {{
    let part = (vec2f(id.xy) + 0.5) / {RAYS}.0 * 2.0 - 1.0;
    let way = camera[1].xyz + camera[2].xyz * part.x + camera[3].xyz * part.y;
    var query: ray_query;
    rayQueryInitialize(&query, world,
        RayDesc(1u, 255u, 0.01, 100000.0, camera[0].xyz, normalize(way)));
    rayQueryProceed(&query);
    if rayQueryGetCommittedIntersection(&query).kind != RAY_QUERY_INTERSECTION_NONE {{
        atomicAdd(&count, 1u);
    }}
}}"
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("count hits"),
        source: wgpu::ShaderSource::Wgsl(code.into()),
    });
    let pipeline = gfx::compute_pipeline(device, "count hits", &shader, "main");
    let forward = camera.forward();
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let places = [camera.position, forward, right, right.cross(forward)].map(|v| v.extend(0.0));
    let places = gfx::buffer(device, "camera", &places, Usage::UNIFORM);
    let count = gfx::buffer(device, "hits", &[0u32], Usage::STORAGE | Usage::COPY_SRC);
    let bindings = gfx::bind(
        device,
        &pipeline.get_bind_group_layout(0),
        &[
            (0, world.as_binding()),
            (1, places.as_entire_binding()),
            (2, count.as_entire_binding()),
        ],
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    gfx::compute(
        &mut encoder,
        &mut None,
        "count hits",
        &pipeline,
        &bindings,
        (1, 1),
    );
    let readback = gfx::buffer(device, "hits", &[0u32], Usage::MAP_READ | Usage::COPY_DST);
    encoder.copy_buffer_to_buffer(&count, 0, &readback, 0, 4);
    gpu.queue.submit([encoder.finish()]);
    let bytes = gpu.read_buffer(&readback)?;
    Ok(Some(bytemuck::pod_read_unaligned(&bytes[..4])))
}

/// The number after `what` in the name of some settings, or `usual`.
fn number(name: &str, what: &str, usual: f32) -> Result<f32, String> {
    let Some((_, rest)) = name.split_once(what) else {
        return Ok(usual);
    };
    let number = rest.split('~').next().unwrap_or(rest);
    number
        .parse()
        .map_err(|_| format!("no number after {what} in {name:?}"))
}

/// What the name of some settings says after the techniques.
fn savings(name: &str) -> Result<Savings, String> {
    let usual = Savings::default();
    Ok(Savings {
        shadows: !name.contains(NO_SHADOWS_KEPT),
        shadow_error: number(name, SHADOW_ERROR, usual.shadow_error)?,
        ground_error: number(name, GROUND_ERROR, usual.ground_error)?,
        light_gap: number(name, LIGHT_GAP, usual.light_gap as f32)? as u32,
        apart: !name.contains(TOGETHER),
    })
}

struct Test<'a> {
    gpu: &'a Gpu,
    renderer: Renderer,
    canvas: Canvas,
    profiler: Profiler,
}

impl Test<'_> {
    /// How many triangles a frame without culling draws.
    fn triangles(&self, settings: Settings) -> usize {
        let scene = &self.renderer.scene;
        let count = |mesh: &Mesh| match mesh.lods.last() {
            Some(lod) if settings.has("lod") => lod.indices.len() / 3,
            _ => mesh.indices.len() / 3,
        };
        let counts: Vec<_> = scene.meshes.iter().map(|mesh| count(mesh)).collect();
        scene.objects.iter().map(|object| counts[object.mesh]).sum()
    }

    /// Draws a view without moving, and then the path to one side, and saves what it looks like.
    fn save_pictures(
        &mut self,
        start: &Camera,
        ground: &[Option<f32>],
        settings: Settings,
        (folder, view, name): (&Path, &str, &str),
    ) -> Result<(), Box<dyn Error>> {
        for moves in [false, true] {
            let last = if moves {
                (TURN * 60.0) as u32
            } else {
                LENGTH.0
            };
            for number in 0..=last {
                let time = number as f32 / 60.0;
                let camera = if moves {
                    moved(start, time, ground)
                } else {
                    *start
                };
                let frame = Frame {
                    camera,
                    time,
                    settings,
                    grid: false,
                };
                self.renderer.builds_in_background = number > 0;
                let before = Instant::now();
                self.renderer.keep(Keeping::of(&settings));
                self.renderer.draw(&self.canvas.view, &frame, None);
                self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                let most = if number < FIRST { LONGEST } else { TOO_LONG };
                if before.elapsed().as_secs_f64() > most {
                    return Err(format!("{view}, {name}: {TOO_SLOW}").into());
                }
                let file = match moves {
                    true if number % PICTURES == 0 => format!("{view}-path{number:03}-{name}.png"),
                    false if number == last => format!("{view}-still-{name}.png"),
                    _ => continue,
                };
                self.canvas.read(self.gpu)?.save(&folder.join(file))?;
            }
        }
        Ok(())
    }

    /// How long a frame takes when the processor already works on the next ones, as in a window, in
    /// milliseconds. Otherwise the graphics card has nothing to do for a part of each frame, and macOS
    /// lets it run slower.
    fn as_in_a_window(
        &mut self,
        start: &Camera,
        moves: Option<&[Option<f32>]>,
        settings: Settings,
    ) -> Result<f64, Box<dyn Error>> {
        let first = LENGTH.0 + LENGTH.1;
        let mut waiting = VecDeque::new();
        let mut before = Instant::now();
        for number in 0..AHEAD as u32 + LENGTH.1 {
            if number == AHEAD as u32 {
                before = Instant::now();
            }
            let time = (first + number) as f32 / 60.0;
            let camera = moves.map_or(*start, |ground| moved(start, time, ground));
            let frame = Frame {
                camera,
                time,
                settings,
                grid: false,
            };
            self.renderer.draw(&self.canvas.view, &frame, None);
            waiting.push_back(self.gpu.queue.submit([]));
            if waiting.len() > AHEAD {
                self.gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: waiting.pop_front().flatten(),
                    timeout: None,
                })?;
            }
        }
        // As many frames were finished as were started, except for the first ones.
        let took = before.elapsed().as_secs_f64();
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(took * 1000.0 / f64::from(LENGTH.1))
    }

    /// Draws the frames of one run, and returns what it found with the picture of the last one.
    fn run(
        &mut self,
        start: &Camera,
        moves: Option<&[Option<f32>]>,
        settings: Settings,
    ) -> Result<(Value, crate::picture::Picture), Box<dyn Error>> {
        let (warm_up, count) = LENGTH;
        // Without culling, one frame of a large landscape took 68 seconds, and nothing can stop it.
        if !settings.has("culling") && self.triangles(settings) > MOST_TRIANGLES {
            let result = json!({"wall": null, "wrong": [TOO_SLOW]});
            return Ok((result, self.canvas.read(self.gpu)?));
        }
        let (mut wall, mut cpu) = (Vec::new(), Vec::new());
        let mut camera = *start;
        for number in 0..warm_up + count {
            let time = number as f32 / 60.0;
            if let Some(ground) = moves {
                camera = moved(start, time, ground);
            }
            let frame = Frame {
                camera,
                time,
                settings,
                grid: false,
            };
            let is_timed = number >= warm_up;
            // The first frame waits for everything. Later ones bring meshes little by little, as in a
            // window.
            self.renderer.builds_in_background = number > 0;
            let before = Instant::now();
            self.renderer.keep(Keeping::of(&settings));
            let profiler = is_timed.then_some(&mut self.profiler);
            self.renderer.draw(&self.canvas.view, &frame, profiler);
            let sent = before.elapsed();
            self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            let took = before.elapsed().as_secs_f64();
            let most = if number < FIRST { LONGEST } else { TOO_LONG };
            if took > most {
                let _ = self.profiler.read(self.gpu)?;
                let result = json!({"wall": round(took * 1000.0), "wrong": [TOO_SLOW]});
                return Ok((result, self.canvas.read(self.gpu)?));
            }
            if is_timed {
                cpu.push(sent.as_secs_f64() * 1000.0);
                wall.push(took * 1000.0);
            }
        }
        let window = self.as_in_a_window(start, moves, settings)?;
        let frames = self.profiler.read(self.gpu)?;
        let gpu = frames.iter().map(|passes| bench::frame_time(passes));
        let gpu = gpu.sum::<f64>() / f64::from(count);
        let passes: serde_json::Map<_, _> = (bench::average_passes(&frames).into_iter())
            .map(|(name, time)| (name.into(), json!(round(time))))
            .collect();
        let average = |times: &[f64]| times.iter().sum::<f64>() / times.len() as f64;
        wall.sort_by(f64::total_cmp);
        let worst = wall[wall.len() - 1];
        let picture = self.canvas.read(self.gpu)?;
        let mut wrong = self.renderer.why_invalid(settings);
        let hits = match settings.has("gi") || settings.has("manylights") {
            true => hits(self.gpu, &self.renderer, &camera)?,
            false => None,
        };
        if hits == Some(0) {
            wrong.push("rays hit nothing".into());
        }
        if picture.lower_contrast() < 6.0 {
            wrong.push("the picture is only sky".into());
        }
        let result = json!({
            "wall": round(average(&wall)),
            "worst": round(worst),
            "window": round(window),
            "gpu": round(gpu),
            "cpu": round(average(&cpu)),
            "memory": self.gpu.allocated_memory().map(|bytes| bytes >> 20),
            "hits": hits,
            "passes": passes,
            "wrong": wrong,
        });
        Ok((result, picture))
    }
}

fn round(number: f64) -> f64 {
    (number * 100.0).round() / 100.0
}

pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    // Builds to compare say which version they are.
    println!(
        "version {}",
        option_env!("MAXIMUS_COMMIT").unwrap_or("unknown")
    );
    let settings = (options.settings.iter())
        .map(|text| {
            let plain = text.split('~').next().unwrap_or(text);
            Ok((text.as_str(), Settings::parse(plain)?))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let [(base, without), others @ ..] = &settings[..] else {
        return Err("name what to compare with --with".into());
    };
    let gpu = pollster::block_on(Gpu::new(Gpu::instance(), None, true));
    let (renderer, start) = bench::open(&gpu, &options.scene, Moves::Game, options.size)?;
    let views = match options.views.is_empty() {
        true => vec![("saved".to_string(), start)],
        false => (options.views.iter().map(|text| view(text))).collect::<Result<_, _>>()?,
    };
    let profiler = Profiler::new(&gpu, LENGTH.1).ok_or("this graphics card has no timers")?;
    let mut test = Test {
        gpu: &gpu,
        renderer,
        canvas: Canvas::new(&gpu, options.size),
        profiler,
    };
    let mut file = (OpenOptions::new().create(true).append(true)).open(&options.file)?;
    let pictures = options.file.with_extension("");
    std::fs::create_dir_all(&pictures)?;
    for (view, camera) in &views {
        let ground = ground(&test.renderer.scene, camera);
        println!(
            "{view}: the camera is at {}, the ground at {ground:?}",
            camera.position
        );
        if options.pictures_only {
            for (name, settings) in &settings {
                test.renderer.allow_metal_fx(!name.contains(OWN));
                test.renderer.savings = savings(name)?;
                let names = (pictures.as_path(), view.as_str(), *name);
                test.save_pictures(camera, &ground, *settings, names)?;
            }
            continue;
        }
        for moves in [false, true] {
            let all: Vec<_> = (std::iter::once((*base, *without)))
                .chain(others.iter().copied())
                .collect();
            let mut good = vec![0; all.len()];
            let mut first = None;
            for turn in 0..MOST_RUNS {
                for (place, (name, settings)) in all.iter().enumerate() {
                    if good[place] == RUNS {
                        continue;
                    }
                    test.renderer.allow_metal_fx(!name.contains(OWN));
                    test.renderer.savings = savings(name)?;
                    let (mut result, picture) =
                        test.run(camera, moves.then_some(&ground[..]), *settings)?;
                    let is_good = result["wrong"].as_array().is_some_and(Vec::is_empty);
                    good[place] += usize::from(is_good);
                    if result["wrong"][0] == TOO_SLOW {
                        // Once is enough.
                        good[place] = RUNS;
                    }
                    let difference = first.as_ref().map_or(0.0, |base| picture.difference(base));
                    result["picture"] = json!(round(difference.into()));
                    result["view"] = json!(view);
                    result["moves"] = json!(moves);
                    result["with"] = json!(name);
                    result["turn"] = json!(turn);
                    writeln!(file, "{result}")?;
                    if turn == 0 {
                        let moves = if moves { "moving" } else { "still" };
                        picture.save(&pictures.join(format!("{view}-{moves}-{name}.png")))?;
                    }
                    first.get_or_insert(picture);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_are_read_and_the_camera_comes_back() {
        let (name, camera) = view("lake:1,2,3:1,2,-7").unwrap();
        assert_eq!(
            (name.as_str(), camera.position),
            ("lake", Vec3::new(1.0, 2.0, 3.0))
        );
        assert!(view("lake:1,2:3").is_err());
        assert!(
            moved(&camera, 2.0 * TURN, &[])
                .position
                .distance(camera.position)
                < 1e-3
        );
        let far = moved(&camera, TURN, &[]).position.distance(camera.position);
        assert!((far - SPEED * TURN).abs() < 1e-3);
        assert_eq!(
            number("high~own~shadows4~redrawn", SHADOW_ERROR, 2.0),
            Ok(4.0)
        );
        assert_eq!(number("high~own", SHADOW_ERROR, 2.0), Ok(2.0));
        assert!(number("high~shadows", SHADOW_ERROR, 2.0).is_err());
        let hill = [Some(1.0), Some(5.0), Some(-3.0)];
        let height = |far| moved(&camera, far / SPEED, &hill).position.y - camera.position.y;
        assert!((height(0.5 * STEP) - 2.0).abs() < 1e-3 && (height(STEP) - 4.0).abs() < 1e-3);
        assert!(height(2.0 * STEP).abs() < 1e-3);
    }
}
