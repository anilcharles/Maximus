//! Landscapes from height maps: pictures whose colors say how high the ground is. Laser scans and
//! programs such as World Machine make them. Smaller and more detailed ones can lie on a large one.
//!
//! The ground is divided into four parts again and again until each part has as many points as the
//! most detailed map there ("The quadtree data structure and related hierarchical data structures",
//! Samet, 1984). Parts of different sizes meet without gaps, because points on a shared edge lie on
//! the lines of the larger part ("Real-Time Generation of Continuous Levels of Detail for Height
//! Fields", Röttger et al., 1998). Points that level or even ground doesn't need are left out.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};

use glam::{Vec2, Vec3, vec2, vec3};
use image::{DynamicImage, ImageDecoder, ImageReader};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{mesh::Mesh, terrain::smooth};

/// The limits of the numbers. The inspector and the AI tools have the same.
pub const SIZE: [f32; 2] = [10.0, 500_000.0];
pub const PLACE: [f32; 2] = [-250_000.0, 250_000.0];
pub const LEVEL: [f32; 2] = [-20_000.0, 20_000.0];
/// How many maps a terrain can have.
pub const MOST_MAPS: usize = 8;
/// The most points along each side of a map.
const MOST_POINTS: u32 = 16_385;

/// Quads along each side of a part. Its edge stays the same in simpler versions, so many small parts
/// would cost more than a few large ones.
const PATCH: usize = 256;
/// The most parts. Beyond that the ground gets less detailed.
const MOST_PATCHES: usize = 4096;
/// How far left out points can be from the ground, in distances between points: in the most detailed
/// parts, and in all others.
const LEFT_OUT: [f32; 2] = [0.15, 0.3];
/// Which part of a map, along its edge, turns into the map below it.
const BLEND: f32 = 0.05;

/// A square picture of how high the ground is.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeightMap {
    /// A square PNG picture. Gray ones, best with 16 bits, go from `low` to `high`. In colored ones
    /// each color is a height in meters: red * 256 + green + blue / 256 - 32768 (Terrarium).
    pub file: PathBuf,
    /// How long its sides are, in meters, from 10 to 500000.
    pub size: f32,
    /// How far its middle is from the middle of the terrain, in meters.
    #[serde(default)]
    pub x: f32,
    /// The same in the other direction.
    #[serde(default)]
    pub z: f32,
    /// The height of black, in meters. Only for gray pictures.
    #[serde(default)]
    pub low: f32,
    /// The height of white, in meters. Only for gray pictures.
    #[serde(default = "usual_high")]
    pub high: f32,
}

fn usual_high() -> f32 {
    USUAL_HIGH
}

pub const USUAL_HIGH: f32 = 1000.0;

impl HeightMap {
    /// Says what is wrong with its numbers.
    pub fn check(&self) -> Result<(), String> {
        let within = |value: f32, [low, high]: [f32; 2]| (low..=high).contains(&value);
        let is_right = within(self.size, SIZE)
            && [self.x, self.z].iter().all(|place| within(*place, PLACE))
            && [self.low, self.high]
                .iter()
                .all(|level| within(*level, LEVEL));
        match is_right {
            true => Ok(()),
            false => Err("has a height map with a number that is too large or too small".into()),
        }
    }

    /// Says what is wrong with its file, without reading all of it.
    pub fn check_file(&self) -> Result<(), String> {
        points_in(&self.file).map(|_| ())
    }

    fn corner(&self) -> Vec2 {
        vec2(self.x, self.z) - self.size / 2.0
    }
}

fn reader(file: &Path) -> Result<ImageReader<std::io::BufReader<std::fs::File>>, String> {
    let name = file.display();
    let opened = ImageReader::open(file).and_then(ImageReader::with_guessed_format);
    opened.map_err(|error| format!("Could not open the height map {name}: {error}"))
}

/// How many points a map has along each side.
fn points_in(file: &Path) -> Result<u32, String> {
    let name = file.display();
    let decoder = reader(file)?.into_decoder();
    let decoder =
        decoder.map_err(|error| format!("Could not read the height map {name}: {error}"))?;
    let (width, height) = decoder.dimensions();
    if width != height {
        return Err(format!(
            "The height map {name} is {width} × {height}, but has to be square"
        ));
    }
    match (2..=MOST_POINTS).contains(&width) {
        true => Ok(width),
        false => Err(format!(
            "The height map {name} has {width} points along each side, but can have 2 to {MOST_POINTS}"
        )),
    }
}

/// A map that was read.
struct Heights {
    heights: Vec<f32>,
    side: usize,
    corner: Vec2,
    size: f32,
}

impl Heights {
    fn read(map: &HeightMap) -> Result<Self, String> {
        let side = points_in(&map.file)? as usize;
        let mut reader = reader(&map.file)?;
        // Large maps need more than the usual limit. Their size is known here.
        reader.no_limits();
        let picture = reader.decode().map_err(|error| {
            let name = map.file.display();
            format!("Could not read the height map {name}: {error}")
        })?;
        let between = |part: f32| map.low + (map.high - map.low) * part;
        let is_gray =
            |picture: &image::RgbImage| picture.pixels().all(|p| p[0] == p[1] && p[1] == p[2]);
        let heights = match picture {
            DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => {
                let colors = picture.into_rgb8();
                match is_gray(&colors) {
                    true => (colors.pixels())
                        .map(|pixel| between(f32::from(pixel[0]) / 255.0))
                        .collect(),
                    false => (colors.pixels())
                        .map(|pixel| {
                            let [red, green, blue] = pixel.0.map(f32::from);
                            red * 256.0 + green + blue / 256.0 - 32768.0
                        })
                        .collect(),
                }
            }
            gray => (gray.into_luma16().pixels())
                .map(|pixel| between(f32::from(pixel[0]) / 65535.0))
                .collect(),
        };
        Ok(Self {
            heights,
            side,
            corner: map.corner(),
            size: map.size,
        })
    }

    /// How far its points are from each other, in meters.
    fn spacing(&self) -> f32 {
        self.size / (self.side - 1) as f32
    }

    /// How far a place is from its edge, in meters. Below 0 outside.
    fn inside(&self, place: Vec2) -> f32 {
        let place = place - self.corner;
        place.min(self.size - place).min_element()
    }

    /// The height at a place, or at the nearest one that it has.
    fn at(&self, place: Vec2) -> f32 {
        let last = self.side - 1;
        let at =
            ((place - self.corner) / self.spacing()).clamp(Vec2::ZERO, Vec2::splat(last as f32));
        let (x, z) = ((at.x as usize).min(last - 1), (at.y as usize).min(last - 1));
        let part = at - vec2(x as f32, z as f32);
        let row = |z: usize| {
            let first = self.heights[z * self.side + x];
            first + (self.heights[z * self.side + x + 1] - first) * part.x
        };
        let first = row(z);
        first + (row(z + 1) - first) * part.y
    }
}

/// A square part of the ground. Its numbers count the smallest distance between points.
struct Part {
    x: usize,
    z: usize,
    /// From one of its points to the next.
    step: usize,
    /// The first of the four that it is divided into.
    parts: Option<usize>,
}

struct Ground {
    /// The largest one first.
    maps: Vec<Heights>,
    parts: Vec<Part>,
    /// How many of the smallest distances each side is long.
    side: usize,
    /// The smallest distance between points, in meters.
    unit: f32,
}

impl Ground {
    fn new(mut maps: Vec<Heights>) -> Self {
        maps.sort_by(|a, b| b.size.total_cmp(&a.size));
        let whole = &maps[0];
        // How far points may be apart in a square, for the most detailed map that it touches.
        let is_coarse = |low: Vec2, size: f32| {
            maps.iter().any(|map| {
                let overlap = (low + size).min(map.corner + map.size) - low.max(map.corner);
                overlap.min_element() > size * 1e-3 && size / PATCH as f32 > map.spacing() * 1.01
            })
        };
        // First how deep it goes, because places are counted in the smallest steps.
        let mut parts = vec![(0usize, 0usize, 0u32)];
        let mut open = VecDeque::from([0]);
        let mut firsts: Vec<Option<usize>> = vec![None];
        let mut leaves = 1;
        while let Some(index) = open.pop_front() {
            let (x, z, level) = parts[index];
            let size = whole.size / (1u64 << level) as f32;
            let low = whole.corner + vec2(x as f32, z as f32) * size;
            if leaves + 3 > MOST_PATCHES || level > 20 || !is_coarse(low, size) {
                continue;
            }
            firsts[index] = Some(parts.len());
            leaves += 3;
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                open.push_back(parts.len());
                parts.push((x * 2 + dx, z * 2 + dz, level + 1));
                firsts.push(None);
            }
        }
        let deepest = parts.iter().map(|part| part.2).max().unwrap_or_default();
        let parts = parts.into_iter().zip(firsts);
        let parts = parts.map(|((x, z, level), parts)| {
            let step = 1 << (deepest - level);
            Part {
                x: x * step * PATCH,
                z: z * step * PATCH,
                step,
                parts,
            }
        });
        let side = PATCH << deepest;
        Self {
            parts: parts.collect(),
            side,
            unit: whole.size / side as f32,
            maps,
        }
    }

    fn place(&self, x: usize, z: usize) -> Vec2 {
        self.maps[0].corner + vec2(x as f32, z as f32) * self.unit
    }

    /// The height at a place, from the most detailed map there.
    fn height(&self, place: Vec2) -> f32 {
        let mut height = self.maps[0].at(place);
        for map in &self.maps[1..] {
            let inside = map.inside(place);
            if inside > 0.0 {
                let part = smooth((inside / (map.size * BLEND)).min(1.0));
                height += (map.at(place) - height) * part;
            }
        }
        height
    }

    /// The distance between points in the largest part that has this point in it or on its edge.
    fn largest_step(&self, x: usize, z: usize) -> usize {
        let last = self.side - 1;
        let step = |x: usize, z: usize| {
            let mut part = &self.parts[0];
            while let Some(first) = part.parts {
                let half = part.step * PATCH / 2;
                let (right, front) = (x >= part.x + half, z >= part.z + half);
                part = &self.parts[first + usize::from(right) + 2 * usize::from(front)];
            }
            part.step
        };
        let near = |at: usize| [at.saturating_sub(1), at.min(last)];
        let steps = near(z)
            .into_iter()
            .flat_map(|z| near(x).map(|x| step(x, z)));
        steps.max().unwrap_or(1)
    }

    /// The height of a point on the edge of a part, so that it lies on the edge of a larger one beside
    /// it.
    fn edge_height(&self, x: usize, z: usize) -> f32 {
        let step = self.largest_step(x, z);
        let (over_x, over_z) = (x % step, z % step);
        // It can only be between the points of the larger part in one direction.
        let (over, [first, second]) = match (over_x, over_z) {
            (0, 0) => return self.height(self.place(x, z)),
            (over, 0) => (over, [(x - over, z), (x - over + step, z)]),
            (_, over) => (over, [(x, z - over), (x, z - over + step)]),
        };
        let [first, second] = [first, second].map(|(x, z)| self.edge_height(x, z));
        first + (second - first) * (over as f32 / step as f32)
    }

    fn normal(&self, x: usize, z: usize, step: usize) -> Vec3 {
        let far = step as f32 * self.unit;
        let place = self.place(x, z);
        let height = |x: f32, z: f32| self.height(place + vec2(x, z));
        vec3(
            height(-far, 0.0) - height(far, 0.0),
            2.0 * far,
            height(0.0, -far) - height(0.0, far),
        )
        .normalize()
    }

    fn mesh(&self, part: &Part) -> Mesh {
        let step = part.step;
        let row = PATCH + 1;
        let spacing = step as f32 * self.unit;
        let mut points = Vec::with_capacity(row * row);
        for z in 0..row {
            for x in 0..row {
                let is_edge = [0, PATCH].contains(&x) || [0, PATCH].contains(&z);
                let (x, z) = (part.x + x * step, part.z + z * step);
                let place = self.place(x, z);
                let height = match is_edge {
                    true => self.edge_height(x, z),
                    false => self.height(place),
                };
                points.push([place.x, height, place.y]);
            }
        }
        let mut indices = Vec::with_capacity(PATCH * PATCH * 6);
        for z in 0..PATCH {
            for x in 0..PATCH {
                let a = (z * row + x) as u32;
                let below = a + row as u32;
                indices.extend([a, below, below + 1, a, below + 1, a + 1]);
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&points);
        let adapter = meshopt::VertexDataAdapter::new(bytes, size_of::<[f32; 3]>(), 0);
        let options =
            meshopt::SimplifyOptions::ErrorAbsolute | meshopt::SimplifyOptions::LockBorder;
        let mut indices = meshopt::simplify(
            &indices,
            &adapter.expect("points are their position"),
            0,
            spacing * LEFT_OUT[usize::from(step > 1)],
            options,
            None,
        );
        // Only the points that are left.
        let mut places = vec![u32::MAX; points.len()];
        let mut kept = Vec::new();
        for index in &mut indices {
            let old = *index as usize;
            if places[old] == u32::MAX {
                places[old] = kept.len() as u32;
                kept.push(old);
            }
            *index = places[old];
        }
        let uvs = kept.iter().map(|&at| [points[at][0], points[at][2]]);
        let uvs = uvs.collect();
        let kept = kept.iter().map(|&at| {
            let (column, line) = (at % row, at / row);
            let (x, z) = (part.x + column * step, part.z + line * step);
            let is_edge = [0, PATCH].contains(&column) || [0, PATCH].contains(&line);
            // The same on both sides of an edge.
            let step = if is_edge {
                self.largest_step(x, z)
            } else {
                step
            };
            (Vec3::from(points[at]), self.normal(x, z, step))
        });
        let mut mesh = Mesh::new(kept, indices, Some(uvs));
        mesh.keeps_edge = true;
        mesh.with_lods()
    }
}

/// The ground of maps, in parts. Those whose file can't be read are left out.
pub fn draw(maps: &[HeightMap]) -> Vec<Arc<Mesh>> {
    let read = std::thread::scope(|scope| {
        let maps = maps.iter().map(|map| scope.spawn(|| Heights::read(map)));
        let maps: Vec<_> = maps.collect();
        let maps = maps.into_iter().filter_map(|map| match map.join() {
            Ok(Ok(map)) => Some(map),
            Ok(Err(error)) => {
                log::error!("{error}");
                None
            }
            Err(_) => None,
        });
        maps.collect::<Vec<_>>()
    });
    if read.is_empty() {
        // Level ground shows that something is there.
        let size = maps.iter().map(|map| map.size).fold(SIZE[0], f32::max) / 2.0;
        let corners = [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)];
        let points = corners.map(|(x, z)| (vec3(x, 0.0, z) * size, Vec3::Y));
        let uvs = points.map(|(point, _)| [point.x, point.z]).into();
        return vec![Arc::new(Mesh::new(
            points,
            vec![0, 1, 2, 0, 2, 3],
            Some(uvs),
        ))];
    }
    let ground = Ground::new(read);
    let leaves: Vec<_> = (ground.parts.iter())
        .filter(|part| part.parts.is_none())
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut made = std::thread::scope(|scope| {
        let work = || {
            let mut made = Vec::new();
            loop {
                let number = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(part) = leaves.get(number) else {
                    return made;
                };
                made.push((number, Arc::new(ground.mesh(part))));
            }
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let made = threads
            .into_iter()
            .flat_map(|thread| thread.join().expect("no part fails"));
        made.collect::<Vec<_>>()
    });
    made.sort_by_key(|(number, _)| *number);
    for step in (0..12).map(|level| 1 << level) {
        let of = made
            .iter()
            .filter(|(number, _)| leaves[*number].step == step);
        let (mut parts, mut points, mut corners) = (0, 0, 0);
        for (_, mesh) in of {
            parts += 1;
            points += mesh.vertices.len();
            corners += mesh.bytes()[1] / 4;
        }
        if parts > 0 {
            log::debug!(
                "{parts} parts, {} m: {points} points, {corners} corners",
                step as f32 * ground.unit
            );
        }
    }
    made.into_iter().map(|(_, mesh)| mesh).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, side: u32, color: impl Fn(u32, u32) -> f32) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("maximus-heights-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        let picture = image::RgbImage::from_fn(side, side, |x, z| {
            let number = ((color(x, z) + 32768.0) * 256.0).round() as u32;
            image::Rgb([number >> 16, number >> 8 & 255, number & 255].map(|part| part as u8))
        });
        picture.save(&file).unwrap();
        file
    }

    fn map(file: PathBuf, size: f32) -> HeightMap {
        HeightMap {
            file,
            size,
            x: 0.0,
            z: 0.0,
            low: 0.0,
            high: 100.0,
        }
    }

    fn bumps(x: f32, z: f32) -> f32 {
        900.0 + 30.0 * (x / 41.0).sin() * (z / 57.0).cos() + 4.0 * (x / 7.0 + z / 5.0).sin()
    }

    /// A large map with a more detailed one on it, off the middle.
    /// `test` keeps the files of tests apart that run at the same time.
    fn nested(test: &str) -> [HeightMap; 2] {
        let large = write(&format!("{test}-large.png"), 257, |x, z| {
            bumps(x as f32 * 8.0 - 1024.0, z as f32 * 8.0 - 1024.0)
        });
        let fine = write(&format!("{test}-fine.png"), 513, |x, z| {
            bumps(x as f32 - 128.0, z as f32 - 512.0)
        });
        let fine = HeightMap {
            x: 128.0,
            z: -256.0,
            ..map(fine, 512.0)
        };
        [fine, map(large, 2048.0)]
    }

    #[test]
    fn ground_is_as_high_as_its_maps() {
        let meshes = draw(&nested("ground"));
        assert!(meshes.len() > 4, "{}", meshes.len());
        let count: usize = meshes.iter().map(|mesh| mesh.own_vertices().len()).sum();
        assert!(count < meshes.len() * PATCH * PATCH / 2, "{count}");
        for (x, z) in [(130.5, -250.0), (200.0, -100.0), (30.0, -400.0)] {
            let hits = meshes
                .iter()
                .filter_map(|mesh| mesh.hit(vec3(x, 2000.0, z), Vec3::NEG_Y));
            let height = 2000.0 - hits.fold(f32::INFINITY, f32::min);
            assert!((height - bumps(x, z)).abs() < 0.3, "{height} at {x} {z}");
        }
    }

    #[test]
    fn parts_meet_without_gaps() {
        let maps = nested("parts").map(|map| Heights::read(&map).unwrap());
        let ground = Ground::new(maps.into());
        let leaves = ground.parts.iter().filter(|part| part.parts.is_none());
        let leaves: Vec<_> = leaves.collect();
        let steps = leaves.iter().map(|part| part.step);
        assert!(steps.clone().max().unwrap() >= 4 * steps.min().unwrap());
        // Every point on an edge lies on a line between two points of the larger part beside it.
        for part in &leaves {
            for at in 0..=PATCH {
                let (x, z) = (part.x, part.z + at * part.step);
                let step = ground.largest_step(x, z);
                if z % step == 0 {
                    continue;
                }
                let start = z - z % step;
                let ends = [start, start + step].map(|z| ground.edge_height(x, z));
                let along = (z % step) as f32 / step as f32;
                let line = ends[0] + (ends[1] - ends[0]) * along;
                assert!((ground.edge_height(x, z) - line).abs() < 1e-2);
            }
        }
        // They cover all of it once.
        let covered: usize = leaves.iter().map(|part| (part.step * PATCH).pow(2)).sum();
        assert_eq!(covered, ground.side.pow(2));
    }

    #[test]
    fn gray_maps_go_from_the_lowest_to_the_highest() {
        let folder = std::env::temp_dir().join(format!("maximus-heights-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("gray.png");
        let gray = image::ImageBuffer::from_fn(65, 65, |x, _| image::Luma([(x * 1023) as u16]));
        DynamicImage::ImageLuma16(gray).save(&file).unwrap();
        let heights = Heights::read(&map(file, 64.0)).unwrap();
        assert!(heights.at(vec2(-32.0, 5.0)).abs() < 0.01);
        assert!((heights.at(vec2(0.0, 5.0)) - 49.95).abs() < 0.05);
        assert!((heights.at(vec2(32.0, 5.0)) - 99.9).abs() < 0.05);
    }

    #[test]
    fn wrong_maps_are_explained() {
        let missing = map("nowhere.png".into(), 100.0);
        assert!(missing.check_file().is_err());
        // Level ground instead.
        assert_eq!(draw(std::slice::from_ref(&missing)).len(), 1);
        let folder = std::env::temp_dir().join(format!("maximus-heights-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("wide.png");
        image::RgbImage::new(20, 10).save(&file).unwrap();
        assert!(
            map(file, 100.0)
                .check_file()
                .unwrap_err()
                .contains("square")
        );
        assert!(map("a.png".into(), f32::NAN).check().is_err());
    }
}
