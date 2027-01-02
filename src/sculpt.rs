//! Terrain that is shaped by hand: what was raised, lowered or smoothed is added to the hills that the
//! numbers give. So another seed or height still works underneath, and only what was touched is saved.

use std::{
    io::{Read, Write},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use glam::{IVec2, Vec2, Vec3, vec2};
use serde::{Deserialize, Serialize};

use crate::{procedural::noise, random::Random};

/// Points along each side of a tile.
const TILE: usize = 64;
/// The most points along each side of a terrain. terrain.rs makes no more.
const MOST: usize = 1025;
/// Saved heights are this exact, in parts of a meter.
const EXACT: f32 = 256.0;

/// How wide a brush can be from its middle, in meters.
pub const RADIUS: [f32; 2] = [1.0, 500.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Raise,
    Lower,
    Smooth,
    /// As high as where the stroke begins, or as a height that was set.
    Flatten,
    /// Evenly from the height at the first point to that at the last, such as a road.
    Ramp,
    Noise,
    /// Rain runs down and takes soil along.
    Erode,
}

impl Tool {
    pub const ALL: [(&str, Self, &str); 7] = [
        ("Raise", Self::Raise, "Lifts the ground"),
        ("Lower", Self::Lower, "Digs"),
        ("Smooth", Self::Smooth, "Takes bumps and edges away"),
        (
            "Flatten",
            Self::Flatten,
            "Makes it as high as where the stroke begins",
        ),
        (
            "Ramp",
            Self::Ramp,
            "Makes an even way from where the stroke begins to where it ends",
        ),
        ("Noise", Self::Noise, "Adds bumps"),
        (
            "Erode",
            Self::Erode,
            "Lets rain carve gullies and leave soil below",
        ),
    ];
}

/// What the mouse shapes terrain with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Brush {
    pub tool: Tool,
    /// In meters.
    pub radius: f32,
    /// From 0 to 1.
    pub strength: f32,
    /// How much of it gets weaker towards its edge, from 0 to 1.
    pub softness: f32,
    /// How high `Tool::Flatten` makes the ground in the scene. If nothing, as high as where the stroke begins.
    pub height: Option<f32>,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            tool: Tool::Raise,
            radius: 20.0,
            strength: 0.5,
            softness: 0.8,
            height: None,
        }
    }
}

/// One stroke of a brush.
pub struct Stroke {
    pub tool: Tool,
    /// Where it goes. The height only counts for `Tool::Flatten` and `Tool::Ramp`.
    pub path: Vec<Vec3>,
    pub radius: f32,
    pub softness: f32,
    /// Meters to raise or lower, or how high the bumps are. For the others, how much of it is done, from
    /// 0 to 1.
    pub amount: f32,
    /// Another number lets the rain of `Tool::Erode` fall elsewhere.
    pub seed: u64,
}

impl Stroke {
    /// The box around it.
    fn corners(&self) -> [Vec2; 2] {
        let points = self.path.iter().map(|point| vec2(point.x, point.z));
        let [low, high] = points.fold([Vec2::INFINITY, Vec2::NEG_INFINITY], |[low, high], at| {
            [low.min(at), high.max(at)]
        });
        [low - self.radius, high + self.radius]
    }
}

/// What a stroke does at each point of a box.
struct Reach {
    low: IVec2,
    size: IVec2,
    /// How much, and how high the ground should be for `Tool::Flatten` and `Tool::Ramp`.
    points: Vec<(f32, f32)>,
}

impl Reach {
    fn new(stroke: &Stroke, [low, high]: [IVec2; 2], ground: &Ground) -> Self {
        let size = high - low + 1;
        // First the distance to the path.
        let mut points = vec![(f32::INFINITY, 0.0); (size.x * size.y) as usize];
        let flat = |point: Vec3| vec2(point.x, point.z);
        let last = stroke.path.len() - 1;
        for number in 0..last.max(1) {
            let (start, end) = (stroke.path[number], stroke.path[(number + 1).min(last)]);
            let (from, way) = (flat(start), flat(end) - flat(start));
            // Only the points near this part of the path, or a long one would take forever.
            let corner = |place: Vec2| place / ground.step + (ground.side - 1) as f32 / 2.0;
            let least = corner(from.min(from + way) - stroke.radius)
                .floor()
                .as_ivec2();
            let most = corner(from.max(from + way) + stroke.radius)
                .ceil()
                .as_ivec2();
            let (least, most) = (least.max(low), most.min(high));
            for z in least.y..=most.y {
                for x in least.x..=most.x {
                    let place = ground.place(IVec2::new(x, z));
                    let part = (place - from).dot(way) / way.length_squared().max(1e-9);
                    let part = part.clamp(0.0, 1.0);
                    let far = place.distance(from + way * part);
                    let best = &mut points[((z - low.y) * size.x + x - low.x) as usize];
                    if far < best.0 {
                        *best = (far, start.y + (end.y - start.y) * part);
                    }
                }
            }
        }
        let inner = stroke.radius * (1.0 - stroke.softness);
        for (far, _) in &mut points {
            let part = (stroke.radius - *far) / (stroke.radius - inner).max(1e-3);
            let part = part.clamp(0.0, 1.0);
            *far = part * part * (3.0 - 2.0 * part);
        }
        Self { low, size, points }
    }

    fn at(&self, at: IVec2) -> (f32, f32) {
        let place = at - self.low;
        if place.cmplt(IVec2::ZERO).any() || place.cmpge(self.size).any() {
            return (0.0, 0.0);
        }
        self.points[(place.y * self.size.x + place.x) as usize]
    }
}

/// The height of a terrain at each of its points.
pub struct Ground<'a> {
    pub heights: &'a mut [f32],
    /// Points along each side.
    pub side: usize,
    /// How far they are from each other, in meters.
    pub step: f32,
}

impl Ground<'_> {
    fn place(&self, at: IVec2) -> Vec2 {
        at.as_vec2() * self.step - (self.side - 1) as f32 * self.step / 2.0
    }

    fn index(&self, at: IVec2) -> usize {
        let at = at.clamp(IVec2::ZERO, IVec2::splat(self.side as i32 - 1));
        at.y as usize * self.side + at.x as usize
    }

    /// The height at a place in meters, and how it changes.
    fn height(&self, place: Vec2) -> (f32, Vec2) {
        let at = place / self.step + (self.side - 1) as f32 / 2.0;
        let cell = at.floor();
        let part = at - cell;
        let cell = cell.as_ivec2();
        let near = |x, z| self.heights[self.index(cell + IVec2::new(x, z))];
        let [a, b, c, d] = [near(0, 0), near(1, 0), near(0, 1), near(1, 1)];
        let (top, bottom) = (a + (b - a) * part.x, c + (d - c) * part.x);
        let slope = vec2(
            (b - a) * (1.0 - part.y) + (d - c) * part.y,
            (c - a) * (1.0 - part.x) + (d - b) * part.x,
        );
        (top + (bottom - top) * part.y, slope / self.step)
    }

    /// The height at a place.
    pub fn height_at(&self, place: Vec2) -> f32 {
        self.height(place).0
    }

    /// Changes the ground, and returns the first and last point of the box in which it did. Nothing if the
    /// stroke is beside the terrain.
    pub fn sculpt(&mut self, stroke: &Stroke) -> Option<[IVec2; 2]> {
        let half = (self.side - 1) as f32 / 2.0;
        let [low, high] = stroke.corners();
        let last = self.side as i32 - 1;
        let low = (low / self.step + half).floor().as_ivec2().max(IVec2::ZERO);
        let high = (high / self.step + half).ceil().as_ivec2();
        let high = high.min(IVec2::splat(last));
        if stroke.path.is_empty() || low.cmpgt(high).any() {
            return None;
        }
        let reach = Reach::new(stroke, [low, high], self);
        match stroke.tool {
            Tool::Smooth => self.smooth(stroke, &reach, low, high),
            Tool::Erode => self.erode(stroke, &reach, low, high),
            _ => {
                for z in low.y..=high.y {
                    for x in low.x..=high.x {
                        let at = IVec2::new(x, z);
                        let place = self.place(at);
                        let (weight, wanted) = reach.at(at);
                        if weight <= 0.0 {
                            continue;
                        }
                        let index = self.index(at);
                        let height = &mut self.heights[index];
                        *height += weight
                            * stroke.amount
                            * match stroke.tool {
                                Tool::Raise => 1.0,
                                Tool::Lower => -1.0,
                                Tool::Flatten | Tool::Ramp => wanted - *height,
                                _ => bumps(place, stroke.radius, self.step),
                            };
                    }
                }
            }
        }
        Some([low, high])
    }

    fn smooth(&mut self, stroke: &Stroke, reach: &Reach, low: IVec2, high: IVec2) {
        // Small steps at first would take forever in a wide brush.
        let mut far = (stroke.radius / self.step / 6.0).clamp(1.0, 32.0) as i32;
        while far > 0 {
            let before = self.heights.to_vec();
            for z in low.y..=high.y {
                for x in low.x..=high.x {
                    let at = IVec2::new(x, z);
                    let weight = reach.at(at).0 * stroke.amount;
                    if weight <= 0.0 {
                        continue;
                    }
                    let mut sum = 0.0;
                    for way in [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y] {
                        sum += before[self.index(at + way * far)];
                    }
                    for way in [
                        IVec2::ONE,
                        IVec2::NEG_ONE,
                        IVec2::new(1, -1),
                        IVec2::new(-1, 1),
                    ] {
                        sum += before[self.index(at + way * far)] * 0.5;
                    }
                    let index = self.index(at);
                    self.heights[index] += (sum / 6.0 - before[index]) * weight;
                }
            }
            far /= 2;
        }
    }

    /// Drops run down, take soil along where they are fast, and leave it where they are slow. After
    /// "Implementation of a method for hydraulic erosion" (Beyer, 2015).
    fn erode(&mut self, stroke: &Stroke, reach: &Reach, low: IVec2, high: IVec2) {
        let area = (high - low + 1).as_vec2();
        let drops = (area.x * area.y * 0.35 * stroke.amount.clamp(0.0, 1.0)).ceil();
        let mut random = Random::new(stroke.seed);
        for _ in 0..(drops as usize).min(200_000) {
            let start = vec2(random.unit(), random.unit()) * (area - 1.0);
            let mut place = self.place(low) + start * self.step;
            let (mut way, mut speed, mut water, mut soil) = (Vec2::ZERO, 1.0f32, 1.0f32, 0.0f32);
            let (mut height, mut slope) = self.height(place);
            for _ in 0..40 {
                way = way * 0.1 - slope * 0.9;
                let Some(along) = way.try_normalize() else {
                    break;
                };
                let next = place + along * self.step;
                let near = (place / self.step + (self.side - 1) as f32 / 2.0).round();
                let weight = reach.at(near.as_ivec2()).0;
                // What is outside of the brush stays.
                if weight <= 0.0 {
                    break;
                }
                let (next_height, next_slope) = self.height(next);
                let fall = height - next_height;
                let room = (fall / self.step).max(0.02) * speed * water * self.step * 0.6;
                let change = if fall < 0.0 {
                    // It fills the hollow that it is in.
                    soil.min(-fall)
                } else if soil > room {
                    (soil - room) * 0.3
                } else {
                    -((room - soil) * 0.3).min(fall)
                };
                let change = change * weight;
                soil -= change;
                self.add(place, change);
                speed = (speed * speed + fall / self.step).max(0.0).sqrt().min(4.0);
                water *= 0.97;
                (place, height, slope) = (next, next_height, next_slope);
            }
        }
        // Single points would stay behind as spikes.
        let amount = 0.25 * stroke.amount.clamp(0.0, 1.0);
        self.smooth_once(amount, reach, low, high);
    }

    fn smooth_once(&mut self, amount: f32, reach: &Reach, low: IVec2, high: IVec2) {
        let before = self.heights.to_vec();
        for z in low.y..=high.y {
            for x in low.x..=high.x {
                let at = IVec2::new(x, z);
                let weight = reach.at(at).0 * amount;
                if weight > 0.0 {
                    let ways = [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y];
                    let sum: f32 = ways.iter().map(|way| before[self.index(at + *way)]).sum();
                    let index = self.index(at);
                    self.heights[index] += (sum / 4.0 - before[index]) * weight;
                }
            }
        }
    }

    /// Adds soil around a place.
    fn add(&mut self, place: Vec2, change: f32) {
        let at = place / self.step + (self.side - 1) as f32 / 2.0;
        let cell = at.floor();
        let part = at - cell;
        for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let share = |far: i32, part: f32| if far == 1 { part } else { 1.0 - part };
            let index = self.index(cell.as_ivec2() + IVec2::new(x, z));
            self.heights[index] += change * share(x, part.x) * share(z, part.y);
        }
    }
}

/// Bumps of several sizes, from -0.5 to 0.5.
fn bumps(place: Vec2, radius: f32, step: f32) -> f32 {
    let (mut sum, mut all, mut part) = (0.0, 0.0, 1.0);
    let mut wide = (radius * 0.6).max(step * 3.0);
    for number in 0..5 {
        if wide < step * 2.0 {
            break;
        }
        sum += (noise(place / wide, 900 + number) - 0.5) * part;
        all += part;
        (wide, part) = (wide * 0.5, part * 0.5);
    }
    sum / f32::max(all, 1e-3)
}

type Tile = Arc<[f32]>;

/// What was shaped by hand: how much higher each point is than what the numbers of the terrain give.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "Saved", into = "Saved")]
pub struct Sculpted {
    /// Points along each side. 0 if nothing was shaped.
    side: usize,
    /// Row by row, and only where anything was.
    tiles: Vec<Option<Tile>>,
}

impl PartialEq for Sculpted {
    fn eq(&self, other: &Self) -> bool {
        let same = |(a, b): (&Option<Tile>, &Option<Tile>)| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            (None, None) => true,
            _ => false,
        };
        self.side == other.side && self.tiles.iter().zip(&other.tiles).all(same)
    }
}

impl std::fmt::Debug for Sculpted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} sculpted tiles", self.tiles.iter().flatten().count())
    }
}

impl Sculpted {
    pub fn is_empty(&self) -> bool {
        self.tiles.iter().all(Option::is_none)
    }

    fn new(side: usize) -> Self {
        let tiles = side.div_ceil(TILE);
        Self {
            side,
            tiles: vec![None; tiles * tiles],
        }
    }

    fn get(&self, x: usize, z: usize) -> f32 {
        let tile = &self.tiles[z / TILE * self.side.div_ceil(TILE) + x / TILE];
        (tile.as_ref()).map_or(0.0, |tile| tile[z % TILE * TILE + x % TILE])
    }

    /// The same for a terrain with more or fewer points.
    pub fn fitted(&self, side: usize) -> Self {
        if self.is_empty() {
            return Self::new(side);
        }
        if self.side == side {
            return self.clone();
        }
        let mut all = vec![0.0; side * side];
        self.add_to(&mut all, side);
        let none = vec![0.0; side * side];
        let last = IVec2::splat(side as i32 - 1);
        Self::new(side).with(&none, &all, [IVec2::ZERO, last])
    }

    /// Adds it to the heights of a terrain.
    pub fn add_to(&self, heights: &mut [f32], side: usize) {
        if self.is_empty() {
            return;
        }
        if self.side == side {
            let across = side.div_ceil(TILE);
            for (number, tile) in self.tiles.iter().enumerate() {
                let Some(tile) = tile else { continue };
                let (x, z) = (number % across * TILE, number / across * TILE);
                let wide = TILE.min(side - x);
                for row in 0..TILE.min(side - z) {
                    let from = &tile[row * TILE..][..wide];
                    let to = &mut heights[(z + row) * side + x..][..wide];
                    to.iter_mut().zip(from).for_each(|(to, from)| *to += from);
                }
            }
            return;
        }
        let scale = (self.side - 1) as f32 / (side - 1) as f32;
        for (index, height) in heights.iter_mut().enumerate() {
            let at = vec2((index % side) as f32, (index / side) as f32) * scale;
            let low = at.floor().min(Vec2::splat(self.side as f32 - 2.0));
            let part = at - low;
            let (x, z) = (low.x as usize, low.y as usize);
            let row = |z| self.get(x, z) * (1.0 - part.x) + self.get(x + 1, z) * part.x;
            *height += row(z) * (1.0 - part.y) + row(z + 1) * part.y;
        }
    }

    /// With everything that changed between two states of the ground, in the box between two points. Only
    /// the tiles there are new.
    pub fn with(&self, before: &[f32], after: &[f32], [low, high]: [IVec2; 2]) -> Self {
        let mut new = self.fitted(self.side);
        let (side, across) = (self.side, self.side.div_ceil(TILE));
        let (low, high) = (low.as_usizevec2(), high.as_usizevec2());
        for tile_z in low.y / TILE..=high.y / TILE {
            for tile_x in low.x / TILE..=high.x / TILE {
                let known = &mut new.tiles[tile_z * across + tile_x];
                let mut tile = match known {
                    Some(tile) => tile.to_vec(),
                    None => vec![0.0; TILE * TILE],
                };
                let mut is_new = false;
                for z in 0..TILE.min(side - tile_z * TILE) {
                    for x in 0..TILE.min(side - tile_x * TILE) {
                        let index = (tile_z * TILE + z) * side + tile_x * TILE + x;
                        let change = after[index] - before[index];
                        is_new |= change != 0.0;
                        tile[z * TILE + x] += change;
                    }
                }
                if is_new {
                    *known = Some(tile.into());
                }
            }
        }
        new
    }

    /// As exact as it is saved.
    pub fn rounded(&self) -> Self {
        let round = |tile: &Tile| {
            let is_round = |height: &f32| (height * EXACT).fract() == 0.0;
            match tile.iter().all(is_round) {
                true => tile.clone(),
                false => (tile.iter().map(|height| (height * EXACT).round() / EXACT)).collect(),
            }
        };
        Self {
            side: self.side,
            tiles: self
                .tiles
                .iter()
                .map(|tile| tile.as_ref().map(round))
                .collect(),
        }
    }

    /// How many points aren't shared with another one, to know how much memory undo takes.
    pub fn points_changed_in(&self, other: &Self) -> usize {
        let is_shared = |index: usize, tile: &Tile| {
            let other = other.tiles.get(index).and_then(Option::as_ref);
            other.is_some_and(|other| Arc::ptr_eq(tile, other))
        };
        let tiles = self.tiles.iter().enumerate();
        let own = tiles.filter_map(|(index, tile)| Some((index, tile.as_ref()?)));
        own.filter(|(index, tile)| !is_shared(*index, tile)).count() * TILE * TILE
    }

    pub fn check(&self) -> Result<(), String> {
        let is_right = self.tiles.iter().flatten().flat_map(|tile| tile.iter());
        match is_right.into_iter().all(|height| height.abs() < 1e5) {
            true => Ok(()),
            false => Err("has sculpted ground that is too high or too deep".into()),
        }
    }
}

/// How it is in a file: which tiles there are, and then their heights. Each is what it is more than the
/// one before it, its lowest bytes first, as that gets smallest.
#[derive(Serialize, Deserialize)]
struct Saved {
    side: usize,
    tiles: Vec<u32>,
    heights: String,
}

impl From<Sculpted> for Saved {
    fn from(sculpted: Sculpted) -> Self {
        let known = sculpted.tiles.iter().enumerate();
        let known: Vec<_> = known
            .filter_map(|(index, tile)| Some((index, tile.as_ref()?)))
            .collect();
        let mut changes = Vec::new();
        for (_, tile) in &known {
            let mut last = 0i32;
            for height in tile.iter() {
                let height = (height * EXACT).round() as i32;
                let change = height.wrapping_sub(last);
                // Small ones have only zeros in their upper bytes, also if they are negative.
                changes.push(((change << 1) ^ (change >> 31)) as u32);
                last = height;
            }
        }
        let bytes = (0..4).flat_map(|byte| changes.iter().map(move |one| one.to_le_bytes()[byte]));
        let bytes: Vec<u8> = bytes.collect();
        let mut packed =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        // Writing into memory can't fail.
        let _ = packed.write_all(&bytes);
        Self {
            side: sculpted.side,
            tiles: known.iter().map(|(index, _)| *index as u32).collect(),
            heights: STANDARD.encode(packed.finish().unwrap_or_default()),
        }
    }
}

impl TryFrom<Saved> for Sculpted {
    type Error = String;

    fn try_from(saved: Saved) -> Result<Self, String> {
        let wrong = || String::from("the sculpted ground of a terrain can't be read");
        if saved.side < 2 || saved.side > MOST {
            return Err(wrong());
        }
        let mut new = Self::new(saved.side);
        let count = saved.tiles.len() * TILE * TILE;
        if saved.tiles.len() > new.tiles.len() {
            return Err(wrong());
        }
        let packed = STANDARD.decode(&saved.heights).map_err(|_| wrong())?;
        let mut bytes = Vec::new();
        let reader = flate2::read::ZlibDecoder::new(&packed[..]);
        let read = reader.take(count as u64 * 4 + 1).read_to_end(&mut bytes);
        if read.is_err() || bytes.len() != count * 4 {
            return Err(wrong());
        }
        for (number, index) in saved.tiles.iter().enumerate() {
            let tile = new.tiles.get_mut(*index as usize).ok_or_else(wrong)?;
            let mut last = 0i32;
            let heights = (0..TILE * TILE).map(|point| {
                let at = |byte: usize| bytes[byte * count + number * TILE * TILE + point];
                let change = u32::from_le_bytes([at(0), at(1), at(2), at(3)]);
                let change = (change >> 1) as i32 ^ -((change & 1) as i32);
                last = last.wrapping_add(change);
                last as f32 / EXACT
            });
            *tile = Some(heights.collect());
        }
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use glam::vec3;

    use super::*;

    const SIDE: usize = 129;

    fn stroke(tool: Tool, amount: f32) -> Stroke {
        Stroke {
            tool,
            path: vec![vec3(0.0, 3.0, 0.0)],
            radius: 20.0,
            softness: 0.5,
            amount,
            seed: 1,
        }
    }

    fn after(heights: &[f32], stroke: &Stroke) -> Vec<f32> {
        let mut new = heights.to_vec();
        let mut ground = Ground {
            heights: &mut new,
            side: SIDE,
            step: 1.0,
        };
        ground.sculpt(stroke).unwrap();
        new
    }

    /// How uneven the middle is.
    fn rough(heights: &[f32]) -> f32 {
        let at = |x: usize, z: usize| heights[z * SIDE + x];
        let points = (55..75).flat_map(|z| (55..75).map(move |x| (x, z)));
        let bends = points.map(|(x, z)| (at(x - 1, z) + at(x + 1, z) - 2.0 * at(x, z)).abs());
        bends.sum()
    }

    #[test]
    fn each_tool_does_what_it_says() {
        let flat = vec![0.0; SIDE * SIDE];
        let (middle, outside) = (64 * SIDE + 64, 64 * SIDE + 90);
        let raised = after(&flat, &stroke(Tool::Raise, 2.0));
        assert_eq!((raised[middle], raised[outside]), (2.0, 0.0));
        assert_eq!(after(&raised, &stroke(Tool::Lower, 2.0))[middle], 0.0);
        assert_eq!(after(&flat, &stroke(Tool::Flatten, 1.0))[middle], 3.0);
        let bumpy = after(&flat, &stroke(Tool::Noise, 5.0));
        assert!(rough(&bumpy) > 5.0);
        assert!(rough(&after(&bumpy, &stroke(Tool::Smooth, 1.0))) < rough(&bumpy) * 0.3);
        // A road between two heights.
        let road = Stroke {
            path: vec![vec3(-20.0, 0.0, 0.0), vec3(20.0, 10.0, 0.0)],
            radius: 5.0,
            ..stroke(Tool::Flatten, 1.0)
        };
        let road = after(&flat, &road);
        assert!((road[64 * SIDE + 74] - 7.5).abs() < 0.01);
    }

    #[test]
    fn rain_carves_a_slope_and_leaves_no_spikes() {
        let slope = |index: usize| {
            (index % SIDE) as f32 * 0.5
                + bumps(
                    vec2((index % SIDE) as f32, (index / SIDE) as f32),
                    20.0,
                    1.0,
                ) * 4.0
        };
        let slope: Vec<f32> = (0..SIDE * SIDE).map(slope).collect();
        let carved = after(&slope, &stroke(Tool::Erode, 1.0));
        let changes = carved.iter().zip(&slope).map(|(a, b)| a - b);
        let (low, high) = changes.fold((0.0f32, 0.0f32), |(low, high), change| {
            (low.min(change), high.max(change))
        });
        println!("{low} {high}");
        assert!(low < -0.1 && low > -8.0 && high < 8.0, "{low} {high}");
        assert_eq!(carved[0], slope[0]);
    }

    #[test]
    fn it_is_the_same_after_saving_and_small() {
        let flat = vec![0.0; SIDE * SIDE];
        let raised = after(&flat, &stroke(Tool::Raise, 2.0));
        let last = IVec2::splat(SIDE as i32 - 1);
        let sculpted = Sculpted::new(SIDE).with(&flat, &raised, [IVec2::ZERO, last]);
        let sculpted = sculpted.rounded();
        assert_eq!(sculpted.tiles.iter().flatten().count(), 4);
        let text = serde_json::to_string(&sculpted).unwrap();
        assert!(text.len() < 5_000, "{}", text.len());
        let again: Sculpted = serde_json::from_str(&text).unwrap();
        assert!(again == sculpted);
        // With half and with twice as many points it is as high in the same places.
        for side in [65, 257] {
            let mut heights = vec![0.0; side * side];
            again.fitted(side).add_to(&mut heights, side);
            assert!((heights[side * side / 2] - 2.0).abs() < 0.01);
        }
        for wrong in [
            text.replace("\"side\":129", "\"side\":1000000"),
            text.replace("\"side\":129", "\"side\":65"),
            text.replace("\"heights\":\"", "\"heights\":\"AAAA"),
        ] {
            assert!(serde_json::from_str::<Sculpted>(&wrong).is_err());
        }
    }
}
