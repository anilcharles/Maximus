//! Landscapes: hills with a valley between them, made from a few numbers. Only those are saved, and what was shaped by hand on top of them (see sculpt.rs).
//!
//! Ground is lifted, and water that runs down to the river carves it, as in "Large Scale Terrain
//! Generation from Tectonic Uplift and Fluvial Erosion" (Cordonnier et al., 2016). Each step is solved
//! from the river upwards, after "A very efficient O(n), implicit and parallel method to solve the
//! stream power equation" (Braun and Willett, 2013). Ledges and small bumps are added afterwards.

use std::sync::{Arc, OnceLock};

use glam::{IVec2, Vec2, Vec3, vec2, vec3};
use serde::{Deserialize, Serialize};

use crate::{
    document::outer_points,
    heights::{self, HeightMap},
    material_graph::{Graph, Kind, Value},
    mesh::Mesh,
    procedural::noise,
    read_files::in_parallel,
    sculpt::{Ground, Sculpted, Stroke},
};

/// The limits of the numbers. The inspector and the AI tools have the same.
pub const SIZE: [f32; 2] = [50.0, 4000.0];
pub const HEIGHT: [f32; 2] = [0.0, 1500.0];
pub const VALLEY: [f32; 2] = [0.0, 1000.0];
pub const RIVER: [f32; 2] = [0.0, 200.0];
pub const PART: [f32; 2] = [0.0, 1.0];
pub const DETAIL: [f32; 2] = [0.25, 16.0];

/// Quads along each side of a part. Parts are drawn apart, so that those out of view are left out and
/// distant ones are simpler.
const PATCH: usize = 64;
/// The most parts along each side.
const MOST_PATCHES: usize = 16;
/// Water is followed on a grid with this many points along each side.
const COARSE: usize = 257;
/// How often the ground is lifted and carved. More changes little.
const STEPS: usize = 40;

/// What a `Shape::Terrain` looks like.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Terrain {
    /// Another number gives another landscape.
    pub seed: u32,
    /// How long its sides are, in meters.
    pub size: f32,
    /// How high its mountains are, in meters above the bottom of the valley.
    pub height: f32,
    /// How wide the flat bottom of the valley is, in meters.
    pub valley: f32,
    /// How wide the bed of the river is, in meters. 0 for none.
    pub river: f32,
    /// How much water carved the slopes, from 0 for soft hills to 1 for ridges and ravines.
    pub erosion: f32,
    /// How many ledges and bumps there are, from 0 to 1.
    pub roughness: f32,
    /// How far its points are from each other, in meters. A large terrain can't be as detailed.
    pub detail: f32,
    /// Pictures of how high the ground is. With any, the numbers above don't count.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub heights: Vec<HeightMap>,
    /// What was shaped by hand. See sculpt.rs.
    #[serde(skip_serializing_if = "Sculpted::is_empty")]
    pub sculpted: Sculpted,
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            seed: 1,
            size: 500.0,
            height: 120.0,
            valley: 60.0,
            river: 12.0,
            erosion: 1.0,
            roughness: 0.5,
            detail: 1.0,
            heights: Vec::new(),
            sculpted: Sculpted::default(),
        }
    }
}

/// How a terrain is drawn.
pub struct Drawn {
    pub meshes: Vec<Arc<Mesh>>,
    pub corners: [Vec3; 2],
    pub outer_points: Vec<Vec3>,
}

impl Terrain {
    /// Says what is wrong with it, if it can't be used.
    pub fn check(&self) -> Result<(), String> {
        let numbers = [
            (self.size, SIZE),
            (self.height, HEIGHT),
            (self.valley, VALLEY),
            (self.river, RIVER),
            (self.erosion, PART),
            (self.roughness, PART),
            (self.detail, DETAIL),
        ];
        let is_right = |(value, [low, high]): &(f32, [f32; 2])| (*low..=*high).contains(value);
        if !numbers.iter().all(is_right) {
            return Err("has a terrain with a number that is too large or too small".into());
        }
        if self.heights.len() > heights::MOST_MAPS {
            let most = heights::MOST_MAPS;
            return Err(format!("has a terrain with more than {most} height maps"));
        }
        self.heights.iter().try_for_each(HeightMap::check)?;
        self.sculpted.check()
    }

    /// Parts along each side.
    fn patches(&self) -> usize {
        let wanted = (self.size / self.detail / PATCH as f32).ceil() as usize;
        wanted.clamp(1, MOST_PATCHES)
    }

    /// Points along each side.
    fn side(&self) -> usize {
        self.patches() * PATCH + 1
    }

    /// How far its points really are from each other, in meters.
    pub fn spacing(&self) -> f32 {
        self.size / (self.patches() * PATCH) as f32
    }

    /// How far a place is from the middle of the river, in meters.
    fn river_distance(&self, place: Vec2) -> f32 {
        let turn = |far: f32, number: i64| {
            let start = noise(vec2(number as f32 + 0.5, 0.5), i64::from(self.seed)) * 6.3;
            (place.y / self.size * far + start).sin_cos()
        };
        let ((a, a_slope), (b, b_slope)) = (turn(6.5, 1), turn(15.0, 2));
        let wide = [0.11, 0.035].map(|part| part * self.size);
        let middle = a * wide[0] + b * wide[1];
        let slope = (a_slope * wide[0] * 6.5 + b_slope * wide[1] * 15.0) / self.size;
        (place.x - middle).abs() / (1.0 + slope * slope).sqrt()
    }

    /// From 0 at the bottom of the valley to 1 at the sides.
    fn valley_side(&self, far: f32) -> f32 {
        let start = self.valley.max(self.river) / 2.0;
        ((far - start) / (self.size * 0.42 - start).max(self.size * 0.1)).clamp(0.0, 1.0)
    }

    /// Hills before any water ran over them, from 0 to about 1.
    fn hills(&self, place: Vec2, far: f32) -> f32 {
        let wide = place / (self.size * 0.2);
        let seed = i64::from(self.seed);
        let uneven = noise(wide, seed + 10) * 0.65 + noise(wide * 2.3, seed + 11) * 0.35;
        smooth(self.valley_side(far)) * (0.35 + 0.9 * uneven)
    }

    /// The hills after water carved them, on the coarse grid.
    fn carved(&self) -> Vec<f32> {
        let side = COARSE;
        let step = self.size / (side - 1) as f32;
        let place = |index: usize| {
            vec2((index % side) as f32, (index / side) as f32) * step - self.size / 2.0
        };
        let seed = i64::from(self.seed);
        let count = side * side;
        let mut heights = Vec::with_capacity(count);
        let mut lift = Vec::with_capacity(count);
        for index in 0..count {
            let place = place(index);
            let far = self.river_distance(place);
            // Water leaves through the bottom of the valley.
            let is_bottom = far <= (self.valley.max(self.river) / 2.0).max(step);
            lift.push(match is_bottom {
                true => 0.0,
                false => 0.02 + self.hills(place, far),
            });
            // A little uneven, so that water finds a way.
            heights.push(match is_bottom {
                true => 0.0,
                false => 0.02 + 0.1 * noise(place / step / 3.0, seed + 20),
            });
        }
        let mut order: Vec<u32> = (0..count as u32).collect();
        let mut below = vec![0u32; count];
        let mut far_below = vec![1.0f32; count];
        let mut water = vec![1.0f32; count];
        for _ in 0..STEPS {
            for index in 0..count {
                let (x, z) = (index % side, index / side);
                let mut best = (0.0, index, 1.0);
                for dz in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let (x, z) = (x as i32 + dx, z as i32 + dz);
                        let inside = 0..side as i32;
                        if !inside.contains(&x) || !inside.contains(&z) {
                            continue;
                        }
                        let other = z as usize * side + x as usize;
                        let far = ((dx * dx + dz * dz) as f32).sqrt().max(1.0);
                        let fall = (heights[index] - heights[other]) / far;
                        if fall > best.0 {
                            best = (fall, other, far);
                        }
                    }
                }
                (below[index], far_below[index]) = (best.1 as u32, best.2);
            }
            order.sort_unstable_by(|a, b| heights[*a as usize].total_cmp(&heights[*b as usize]));
            water.fill(1.0);
            for &index in order.iter().rev() {
                let (index, next) = (index as usize, below[index as usize] as usize);
                if next != index {
                    water[next] += water[index];
                }
            }
            for &index in &order {
                let index = index as usize;
                let next = below[index] as usize;
                let lifted = heights[index] + lift[index];
                heights[index] = if lift[index] == 0.0 {
                    0.0
                } else if next == index {
                    lifted
                } else {
                    let carve = water[index].sqrt() / far_below[index];
                    (lifted + carve * heights[next]) / (1.0 + carve)
                };
            }
        }
        // As high as it should be, whatever the hills and the water left.
        let most = heights.iter().copied().fold(1e-3, f32::max);
        let steepest = 1.5 * step;
        for height in &mut heights {
            *height *= self.height / most;
        }
        for &index in &order {
            let index = index as usize;
            let next = below[index] as usize;
            if next != index {
                // Steeper ground slides down.
                let most = heights[next] + steepest * far_below[index];
                heights[index] = heights[index].min(most);
            }
        }
        for (index, height) in heights.iter_mut().enumerate() {
            let place = place(index);
            let soft = self.hills(place, self.river_distance(place)) * self.height * 0.8;
            *height = soft + (*height - soft) * self.erosion;
        }
        heights
    }

    /// The height at every point before anything was shaped by hand, row by row, and how many there are in a row.
    fn heights(&self) -> Vec<f32> {
        let side = self.side();
        let coarse = self.carved();
        let mut heights = vec![0.0; side * side];
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let rows = side.div_ceil(threads);
        std::thread::scope(|scope| {
            for (number, part) in heights.chunks_mut(rows * side).enumerate() {
                let coarse = &coarse;
                scope.spawn(move || {
                    for (index, height) in part.iter_mut().enumerate() {
                        let at = vec2((index % side) as f32, (number * rows + index / side) as f32);
                        *height = self.height_at(coarse, at / (side - 1) as f32);
                    }
                });
            }
        });
        heights
    }

    /// `part` goes from 0 to 1 along each side.
    fn height_at(&self, coarse: &[f32], part: Vec2) -> f32 {
        let place = (part - 0.5) * self.size;
        let (mut height, slope) = curved(coarse, part * (COARSE - 1) as f32);
        let steep = (slope / (self.size / (COARSE - 1) as f32)).length();
        let seed = i64::from(self.seed);
        let far = self.river_distance(place);
        // Ledges, where layers of rock come out of a slope.
        let cliff = smooth(((steep - 0.55) / 0.6).clamp(0.0, 1.0)) * self.roughness;
        if cliff > 0.0 {
            let thick = (self.height * 0.06).clamp(1.0, 14.0);
            let layer = height / thick + 1.6 * noise(place / (thick * 6.0), seed + 30);
            let ledge = layer.floor() + smooth(smooth(layer.fract()));
            height += (ledge - layer) * thick * 0.8 * cliff;
        }
        // Bumps of every size that the grid can show, larger on slopes.
        let mut wide = (self.size / (COARSE - 1) as f32 * 6.0).max(12.0);
        let bumpy = self.roughness * (0.02 + 0.16 * steep.min(1.2)) * self.off_meadow(far);
        let mut number = 40;
        while wide > self.spacing() * 2.0 {
            // Sharp on top, as rock breaks.
            let bump = 1.0 - (noise(place / wide, seed + number) * 2.0 - 1.0).abs();
            height += (bump - 0.5) * wide * bumpy;
            wide *= 0.47;
            number += 1;
        }
        // The meadow at the bottom is not quite level, and rises away from the river.
        let meadow = noise(place / 14.0, seed + 50) + 0.4 * noise(place / 5.0, seed + 51);
        let bank = (far - self.river / 2.0).max(0.0);
        height += (meadow * 0.7 + 0.35) * smooth((bank / 6.0).min(1.0));
        if self.river > 0.0 {
            let deep = (self.river * 0.12).clamp(0.3, 4.0);
            let across = (far / (self.river / 2.0 + 1.5)).min(1.0);
            height -= deep * (1.0 - smooth(across)) * 1.2;
        }
        height
    }

    /// 0 at the bottom of the valley, and 1 a little way up.
    fn off_meadow(&self, far: f32) -> f32 {
        let start = self.valley.max(self.river) / 2.0;
        smooth(((far - start * 0.7) / (start * 0.6 + 8.0)).clamp(0.0, 1.0))
    }

    /// `base` is what `heights` gives. With `before`, only the parts between two points changed since then. A
    /// quick one has simpler versions that fit less well.
    fn draw(&self, base: &[f32], before: Option<(&Drawn, [IVec2; 2], bool)>) -> Drawn {
        let start = std::time::Instant::now();
        let meshes = match self.heights.is_empty() {
            true => self.carved_meshes(base, before),
            false => heights::draw(&self.heights),
        };
        let corners = meshes.iter().map(|mesh| mesh.corners());
        let corners = corners.fold(
            [Vec3::INFINITY, Vec3::NEG_INFINITY],
            |[low, high], corners| [low.min(corners[0]), high.max(corners[1])],
        );
        // A few hundred points are enough to find those furthest out.
        let count: usize = meshes.iter().map(|mesh| mesh.own_vertices().len()).sum();
        let some = meshes.iter().flat_map(|mesh| mesh.own_vertices().iter());
        let outer_points = outer_points(some.step_by(1 + count / 20_000));
        let (parts, time) = (meshes.len(), start.elapsed());
        log::debug!("made a terrain of {parts} parts and {count} points in {time:?}");
        Drawn {
            meshes,
            corners,
            outer_points,
        }
    }

    fn carved_meshes(
        &self,
        base: &[f32],
        before: Option<(&Drawn, [IVec2; 2], bool)>,
    ) -> Vec<Arc<Mesh>> {
        let side = self.side();
        let mut heights = base.to_vec();
        self.sculpted.add_to(&mut heights, side);
        let step = self.spacing();
        let last = side - 1;
        let height = |x: usize, z: usize| heights[z * side + x];
        let normal = |x: usize, z: usize| {
            let (left, right) = (x.saturating_sub(1), (x + 1).min(last));
            let (back, front) = (z.saturating_sub(1), (z + 1).min(last));
            vec3(
                (height(left, z) - height(right, z)) / ((right - left) as f32 * step),
                1.0,
                (height(x, back) - height(x, front)) / ((front - back) as f32 * step),
            )
            .normalize()
        };
        let patches = self.patches();
        let build = |number: usize| {
            let (first_x, first_z) = (number % patches * PATCH, number / patches * PATCH);
            let known = before.and_then(|(before, changed, is_quick)| {
                let mesh = before.meshes.get(number)?;
                // Normals look at the next points too.
                let first = IVec2::new(first_x as i32, first_z as i32);
                let last = first + PATCH as i32;
                let is_changed =
                    changed[0].cmple(last + 1).all() && changed[1].cmpge(first - 1).all();
                Some((mesh, is_changed, is_quick))
            });
            if let Some((mesh, false, _)) = known {
                return mesh.clone();
            }
            let points = (0..=PATCH).flat_map(|z| (0..=PATCH).map(move |x| (x, z)));
            let points: Vec<_> = points.map(|(x, z)| (first_x + x, first_z + z)).collect();
            let place = |(x, z): (usize, usize)| {
                let flat = vec2(x as f32, z as f32) * step - self.size / 2.0;
                vec3(flat.x, height(x, z), flat.y)
            };
            let uvs = points.iter().map(|&at| {
                let place = place(at);
                [place.x, place.z]
            });
            let uvs = uvs.collect();
            let mut indices = Vec::with_capacity(PATCH * PATCH * 6);
            for z in 0..PATCH {
                for x in 0..PATCH {
                    let a = (z * (PATCH + 1) + x) as u32;
                    let below = a + PATCH as u32 + 1;
                    indices.extend([a, below, below + 1, a, below + 1, a + 1]);
                }
            }
            let points = points.iter().map(|&at| (place(at), normal(at.0, at.1)));
            let mut mesh = Mesh::new(points, indices, Some(uvs));
            // Next to a simpler part there would be gaps.
            mesh.keeps_edge = true;
            Arc::new(match known {
                Some((other, _, true)) => mesh.with_lods_of(other),
                _ => mesh.with_lods(),
            })
        };
        let count = patches * patches;
        in_parallel((0..count).collect(), usize::MAX, build)
    }

    /// What it is made of until someone changes that: grass on level ground, soil in between, rock
    /// where it is steep, and gravel along the water. Images can take the place of each color.
    pub fn material() -> Graph {
        let mut graph = Graph::default();
        let mut add = |kind, place: [f32; 2], settings: &[(&str, Value)]| {
            let node = graph.add(kind, place).expect("not the main node");
            for (setting, value) in settings {
                let set = graph.set(node, setting, value.clone());
                set.expect("the node has this setting");
            }
            node
        };
        let number = Value::Number;
        let name = |name: &str| ("name", Value::Text(name.into()));
        let mut color = |text: &str, y: f32, color| {
            let settings = [name(text), ("value", Value::Color(color))];
            add(Kind::VectorParameter, [-980.0, y], &settings)
        };
        let grass = color("Grass", -300.0, [0.085, 0.115, 0.03]);
        let dry = color("Dry Grass", -200.0, [0.17, 0.15, 0.06]);
        let soil = color("Soil", -100.0, [0.12, 0.085, 0.055]);
        let rock = color("Rock", 0.0, [0.2, 0.19, 0.175]);
        let gravel = color("Gravel", 100.0, [0.23, 0.21, 0.18]);
        let patches = [
            ("scale", number(0.05)),
            ("output_min", number(0.0)),
            ("output_max", number(1.0)),
        ];
        let patches = add(Kind::Noise, [-980.0, 240.0], &patches);
        let edge = [
            ("scale", number(0.35)),
            ("output_min", number(-0.09)),
            ("output_max", number(0.09)),
        ];
        let edge = add(Kind::Noise, [-980.0, 440.0], &edge);
        let slope = add(Kind::Slope, [-980.0, 640.0], &[]);
        let uneven = add(Kind::Add, [-780.0, 560.0], &[]);
        let place = add(Kind::WorldPosition, [-980.0, 740.0], &[]);
        let step = |low, high| [("min", number(low)), ("max", number(high))];
        let is_soil = add(Kind::SmoothStep, [-600.0, 300.0], &step(0.26, 0.36));
        let is_rock = add(Kind::SmoothStep, [-600.0, 460.0], &step(0.38, 0.47));
        let is_grass = add(Kind::SmoothStep, [-600.0, 740.0], &step(-0.1, 0.5));
        let mix = [-560.0, -420.0, -280.0, -140.0];
        let mix = mix.map(|x| add(Kind::Lerp, [x, -160.0], &[]));
        let shine = [("value", number(0.92))];
        let shine = add(Kind::Constant, [-200.0, 160.0], &shine);
        for (from, output, to, input) in [
            (grass, "out", mix[0], "a"),
            (dry, "out", mix[0], "b"),
            (patches, "out", mix[0], "alpha"),
            (gravel, "out", mix[1], "a"),
            (mix[0], "out", mix[1], "b"),
            (place, "y", is_grass, "value"),
            (is_grass, "out", mix[1], "alpha"),
            (slope, "out", uneven, "a"),
            (edge, "out", uneven, "b"),
            (uneven, "out", is_soil, "value"),
            (uneven, "out", is_rock, "value"),
            (mix[1], "out", mix[2], "a"),
            (soil, "out", mix[2], "b"),
            (is_soil, "out", mix[2], "alpha"),
            (mix[2], "out", mix[3], "a"),
            (rock, "out", mix[3], "b"),
            (is_rock, "out", mix[3], "alpha"),
            (mix[3], "out", 1, "base_color"),
            (shine, "out", 1, "roughness"),
        ] {
            let connected = graph.connect(from, output, to, input);
            connected.expect("the nodes fit");
        }
        crate::graph_ui::give_room(&mut graph);
        graph
    }
}

/// From 0 to 1, level at both ends.
pub fn smooth(part: f32) -> f32 {
    part * part * (3.0 - 2.0 * part)
}

/// A smooth surface through the points of the coarse grid (Catmull and Rom, 1974): its height at a place,
/// and how it changes from one point to the next.
fn curved(points: &[f32], at: Vec2) -> (f32, Vec2) {
    let last = COARSE as i32 - 1;
    let cell = at.floor();
    let weights = |t: f32| {
        [
            ((2.0 - t) * t - 1.0) * t * 0.5,
            ((3.0 * t - 5.0) * t * t + 2.0) * 0.5,
            ((4.0 - 3.0 * t) * t + 1.0) * t * 0.5,
            (t - 1.0) * t * t * 0.5,
        ]
    };
    let slopes = |t: f32| {
        [
            ((4.0 - 3.0 * t) * t - 1.0) * 0.5,
            (9.0 * t - 10.0) * t * 0.5,
            ((8.0 - 9.0 * t) * t + 1.0) * 0.5,
            (3.0 * t - 2.0) * t * 0.5,
        ]
    };
    let part = at - cell;
    let [x, z] = [part.x, part.y].map(|t| (weights(t), slopes(t)));
    let (mut height, mut slope) = (0.0, Vec2::ZERO);
    for row in 0..4 {
        for column in 0..4 {
            let near = |at: f32, step: usize| (at as i32 + step as i32 - 1).clamp(0, last) as usize;
            let point = points[near(cell.y, row) * COARSE + near(cell.x, column)];
            height += point * x.0[column] * z.0[row];
            slope += point * vec2(x.1[column] * z.0[row], x.0[column] * z.1[row]);
        }
    }
    (height, slope)
}

struct Known {
    terrain: Terrain,
    /// The ground before it was shaped by hand. Shared with those that were only shaped differently.
    base: Arc<OnceLock<Vec<f32>>>,
    drawn: OnceLock<Drawn>,
}

/// A terrain that never changes, so that a scene can be copied for undo without making it again.
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "Terrain", into = "Terrain")]
pub struct SharedTerrain(Arc<Known>);

impl SharedTerrain {
    /// Made when it is first seen.
    pub fn drawn(&self) -> &Drawn {
        (self.0.drawn).get_or_init(|| self.0.terrain.draw(self.base(), None))
    }

    fn base(&self) -> &[f32] {
        // Height maps take the place of it.
        let terrain = &self.0.terrain;
        let base = || match terrain.heights.is_empty() {
            true => terrain.heights(),
            false => Vec::new(),
        };
        self.0.base.get_or_init(base)
    }

    /// How high the ground is at places, from its middle.
    pub fn heights_at(&self, places: &[Vec2]) -> Vec<f32> {
        let terrain = &self.0.terrain;
        if !terrain.heights.is_empty() {
            let [low, high] = self.drawn().corners;
            let height = |place: &Vec2| {
                let hit = self.hit(vec3(place.x, high.y + 1.0, place.y), Vec3::NEG_Y);
                hit.map_or(low.y, |far| high.y + 1.0 - far)
            };
            return places.iter().map(height).collect();
        }
        let mut heights = self.base().to_vec();
        let side = terrain.side();
        terrain.sculpted.add_to(&mut heights, side);
        let step = terrain.spacing();
        let heights = &mut heights;
        let ground = Ground {
            heights,
            side,
            step,
        };
        let heights = places.iter().map(|place| ground.height_at(*place));
        heights.collect()
    }

    /// The same terrain after some strokes, and where it changed. Nothing if they are all beside it, or if
    /// it is made from height maps, which can't be shaped. While the mouse is down, `is_quick` is enough.
    pub fn sculpt(&self, strokes: &[Stroke], is_quick: bool) -> Option<(Self, [IVec2; 2])> {
        let terrain = &self.0.terrain;
        if !terrain.heights.is_empty() {
            return None;
        }
        let side = terrain.side();
        let known = terrain.sculpted.fitted(side);
        let mut before = self.base().to_vec();
        known.add_to(&mut before, side);
        let mut after = before.clone();
        let mut ground = Ground {
            heights: &mut after,
            side,
            step: terrain.spacing(),
        };
        let changed = strokes.iter().filter_map(|stroke| ground.sculpt(stroke));
        let changed = changed.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])?;
        let sculpted = known.with(&before, &after, changed);
        let sculpted = if is_quick {
            sculpted
        } else {
            sculpted.rounded()
        };
        Some((self.changed(sculpted, changed, is_quick), changed))
    }

    /// Ends what was quick: everything is exact where it changed.
    pub fn finished(&self, changed: [IVec2; 2]) -> Self {
        self.changed(self.0.terrain.sculpted.rounded(), changed, false)
    }

    fn changed(&self, sculpted: Sculpted, changed: [IVec2; 2], is_quick: bool) -> Self {
        let terrain = Terrain {
            sculpted,
            ..self.0.terrain.clone()
        };
        let drawn = terrain.draw(self.base(), Some((self.drawn(), changed, is_quick)));
        Self(Arc::new(Known {
            terrain,
            base: self.0.base.clone(),
            drawn: drawn.into(),
        }))
    }

    /// How many points of what was shaped and of what is drawn another one doesn't share.
    pub fn points_changed_in(&self, other: Option<&Self>) -> usize {
        let Some(other) = other else { return 0 };
        let shaped = self
            .0
            .terrain
            .sculpted
            .points_changed_in(&other.0.terrain.sculpted);
        let (Some(own), Some(other)) = (self.0.drawn.get(), other.0.drawn.get()) else {
            return shaped;
        };
        let pairs = own.meshes.iter().zip(&other.meshes);
        let new = pairs.filter(|(own, other)| !Arc::ptr_eq(own, other));
        shaped + new.map(|(own, _)| own.vertices.len()).sum::<usize>()
    }

    /// The same without anything that was shaped by hand.
    pub fn without_sculpting(&self) -> Self {
        Self(Arc::new(Known {
            terrain: Terrain {
                sculpted: Sculpted::default(),
                ..self.0.terrain.clone()
            },
            base: self.0.base.clone(),
            drawn: OnceLock::new(),
        }))
    }

    /// How far a ray goes until it hits the ground, in lengths of `along`.
    pub fn hit(&self, from: Vec3, along: Vec3) -> Option<f32> {
        let reaches = |mesh: &&Arc<Mesh>| {
            let [low, high] = mesh.corners();
            crate::mesh::hit_box(from, along, [low, high]).is_some()
        };
        let meshes = self.drawn().meshes.iter().filter(reaches);
        let hits = meshes.filter_map(|mesh| mesh.hit(from, along));
        hits.min_by(f32::total_cmp)
    }
}

impl From<Terrain> for SharedTerrain {
    fn from(terrain: Terrain) -> Self {
        Self(Arc::new(Known {
            terrain,
            base: Arc::default(),
            drawn: OnceLock::new(),
        }))
    }
}

impl From<SharedTerrain> for Terrain {
    fn from(shared: SharedTerrain) -> Self {
        shared.0.terrain.clone()
    }
}

impl std::ops::Deref for SharedTerrain {
    type Target = Terrain;

    fn deref(&self) -> &Terrain {
        &self.0.terrain
    }
}

impl PartialEq for SharedTerrain {
    fn eq(&self, other: &Self) -> bool {
        self.0.terrain == other.0.terrain
    }
}

impl std::fmt::Debug for SharedTerrain {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.terrain.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl SharedTerrain {
        fn height_at(&self, place: Vec2) -> f32 {
            self.heights_at(&[place])[0]
        }
    }
    use crate::sculpt::Tool;

    fn small() -> Terrain {
        Terrain {
            size: 256.0,
            height: 60.0,
            valley: 30.0,
            detail: 2.0,
            ..Terrain::default()
        }
    }

    #[test]
    fn it_has_mountains_beside_a_level_valley() {
        let terrain = small();
        let [low, high] = SharedTerrain::from(terrain.clone()).drawn().corners;
        assert!(high.y > 35.0 && high.y < 80.0, "{high}");
        assert!(low.y < -0.5 && low.y > -5.0, "{low}");
        let (heights, side) = (terrain.heights(), terrain.side());
        let step = terrain.spacing();
        for (index, height) in heights.iter().enumerate() {
            let place = vec2((index % side) as f32, (index / side) as f32) * step - 128.0;
            assert!(height.is_finite());
            if terrain.river_distance(place) < 9.0 {
                assert!(*height < 4.0, "{height} at {place}");
            }
        }
    }

    #[test]
    fn its_parts_meet_and_it_is_always_the_same() {
        let shared = SharedTerrain::from(small());
        let again = small().draw(&small().heights(), None);
        let meshes = &shared.drawn().meshes;
        assert_eq!(meshes.len(), 4);
        for (a, b) in meshes.iter().zip(&again.meshes) {
            assert!(
                a.vertices
                    .iter()
                    .zip(&b.vertices)
                    .all(|(a, b)| a.position == b.position)
            );
        }
        // The last column of a part is the first of the next, also in the simpler versions.
        let edge = |mesh: &Mesh, column: usize, lod: Option<usize>| {
            let used = lod.map(|lod| &mesh.lods[lod].indices);
            let rows = (0..=PATCH).map(|row| row * (PATCH + 1) + column);
            let rows = rows.filter(|&at| used.is_none_or(|used| used.contains(&(at as u32))));
            let vertices = rows.map(|at| (mesh.vertices[at].position, mesh.vertices[at].normal));
            vertices.collect::<Vec<_>>()
        };
        assert_eq!(edge(&meshes[0], PATCH, None), edge(&meshes[1], 0, None));
        assert!(meshes[0].lods.len() > 1 && meshes[1].lods.len() > 1);
        let last = Some(meshes[0].lods.len() - 1);
        assert_eq!(edge(&meshes[0], PATCH, last), edge(&meshes[1], 0, None));
    }

    #[test]
    fn shaping_changes_only_the_parts_below_the_brush() {
        let shared = SharedTerrain::from(small());
        let stroke = |place: Vec3, amount| Stroke {
            tool: Tool::Raise,
            path: vec![place],
            radius: 20.0,
            softness: 0.5,
            amount,
            seed: 0,
        };
        let place = vec3(-60.0, 0.0, -60.0);
        let before = shared.height_at(vec2(place.x, place.z));
        let (quick, changed) = shared.sculpt(&[stroke(place, 7.0)], true).unwrap();
        let done = quick.finished(changed);
        for shaped in [&quick, &done] {
            assert!((shaped.height_at(vec2(place.x, place.z)) - before - 7.0).abs() < 0.01);
            let same = shaped.drawn().meshes.iter().zip(&shared.drawn().meshes);
            let same: Vec<_> = same.map(|(a, b)| Arc::ptr_eq(a, b)).collect();
            assert_eq!(same, [false, true, true, true]);
        }
        // Just like one that is made from what is saved.
        let text = serde_json::to_string(&done).unwrap();
        let again: SharedTerrain = serde_json::from_str(&text).unwrap();
        assert!(again == done);
        let positions = |one: &SharedTerrain| one.drawn().meshes[0].vertices.clone();
        let far = positions(&again)
            .iter()
            .zip(&positions(&done))
            .any(|(a, b)| a.position != b.position);
        assert!(!far);
        assert!(
            shared
                .sculpt(&[stroke(vec3(500.0, 0.0, 0.0), 1.0)], true)
                .is_none()
        );
        assert!(done.without_sculpting() == shared);
        // It stays when the hills below it change.
        let other = Terrain {
            seed: 5,
            detail: 1.0,
            ..Terrain::from(done)
        };
        let plain = Terrain {
            sculpted: Sculpted::default(),
            ..other.clone()
        };
        let place = vec2(place.x, place.z);
        let higher = SharedTerrain::from(other).height_at(place)
            - SharedTerrain::from(plain).height_at(place);
        assert!((higher - 7.0).abs() < 0.1, "{higher}");
    }

    #[test]
    #[ignore = "measures"]
    fn how_long_shaping_takes() {
        for size in [500.0, 1000.0] {
            let shared = SharedTerrain::from(Terrain {
                size,
                ..Terrain::default()
            });
            shared.drawn();
            for tool in Tool::ALL.map(|(_, tool, _)| tool) {
                let stroke = Stroke {
                    tool,
                    path: vec![Vec3::ZERO],
                    radius: 20.0,
                    softness: 0.5,
                    amount: 0.5,
                    seed: 0,
                };
                let start = std::time::Instant::now();
                let (quick, changed) = shared.sculpt(&[stroke], true).unwrap();
                let first = start.elapsed();
                quick.finished(changed);
                println!(
                    "{size} {tool:?}: {first:?}, then {:?}",
                    start.elapsed() - first
                );
            }
        }
    }

    #[test]
    fn its_material_has_no_errors() {
        let compiled = Terrain::material().compile(None);
        assert!(compiled.problems.is_empty(), "{:?}", compiled.problems);
        assert!(!compiled.code.is_empty());
    }

    #[test]
    fn wrong_numbers_are_refused() {
        assert_eq!(Terrain::default().check(), Ok(()));
        for size in [f32::NAN, 0.0, 1e6] {
            let terrain = Terrain {
                size,
                ..Terrain::default()
            };
            assert!(terrain.check().is_err());
        }
    }
}
