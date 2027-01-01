//! Virtual texturing: images are cut into tiles, and only the tiles that can be seen are on the
//! graphics card. See docs/virtual-texturing.md.
//!
//! Every pixel of the G-buffer names a tile it needs. A list of them comes back a few frames later,
//! and what is missing is copied to the graphics card, in the place of what wasn't seen for the
//! longest time. Until then, a coarser version is shown. The smallest versions of every image are
//! always there, in the usual array of images.

use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
};

use wgpu::{BufferUsages as Usage, TextureFormat as Format};

use crate::{
    gfx::{self, view},
    model::{Image, decompress},
    profiler::Profiler,
};

/// The pixels on each side of a tile. Images up to this size have no tiles. Must match read.wgsl.
pub const TILE: u32 = 128;
/// The pixels around a tile that belong to its neighbours, so that filtering finds the right ones.
/// Whole blocks of 4, which can be copied without compressing them again.
const BORDER: u32 = 8;
const STORED: u32 = TILE + 2 * BORDER;
/// Each tile comes with the same place at half the size, so that the sampler can blend the two.
const MIPS: u32 = 2;
/// How many samples the sampler of images takes in a row on slanted surfaces, at most. `BORDER` is
/// wide enough for these.
pub const ANISOTROPY: u16 = 8;
/// How many tiles are next to each other in a full layer of the texture that holds them.
const PER_LAYER_SIDE: u32 = 28;
const PER_LAYER: u32 = PER_LAYER_SIDE * PER_LAYER_SIDE;
/// The most memory that tiles take on the graphics card, in bytes.
const MEMORY: u64 = 256 << 20;
/// The most tiles to copy in a frame. With 25 KiB each, this takes about a millisecond.
const MOST_LOADED: usize = 128;
/// A tile that was asked for in one of this many last lists is still in use. Not every list has all
/// tiles in view, because a pixel only asks for one of those that it reads.
const IN_USE: u32 = 30;
/// Numbers at the start of the table. Must match read.wgsl.
const HEADER: u32 = 4;
/// The number of this maker of graphics cards.
const NVIDIA: u32 = 0x10de;
/// Lists that can be on their way at once. A graphics card is up to this many frames behind.
const READBACKS: usize = 3;
/// What the pixels of the G-buffer ask for.
pub const WANTED_FORMAT: Format = Format::R32Uint;

/// The states of a `Readback`.
const FREE: usize = 0;
const COPIED: usize = 1;
const MAPPING: usize = 2;
const MAPPED: usize = 3;

/// A version of a shader that reads tiles. `source` includes graph.wgsl.
pub fn with_tiles(source: &str) -> String {
    source.replace("//#virtual ", "") + include_str!("virtual_textures/read.wgsl")
}

/// A tile's level, column and row.
type Place = (u32, u32, u32);

/// Where the tiles of each image are in the table, as in read.wgsl.
struct Table {
    /// The number of the first tile, and how many levels have tiles.
    images: Vec<(u32, u32)>,
    length: u32,
}

impl Table {
    fn new(sizes: impl Iterator<Item = u32>) -> Self {
        let mut images: Vec<_> = sizes
            .map(|size| (0, (size / TILE).max(1).ilog2()))
            .collect();
        // Never empty, because shaders look at the first image even if there is none.
        let mut length = HEADER + images.len().max(1) as u32 * 2;
        for (first, levels) in &mut images {
            *first = length;
            length += Self::before(*levels, *levels);
        }
        Self { images, length }
    }

    /// The tiles of an image in the levels before this one.
    fn before(levels: u32, level: u32) -> u32 {
        ((4 << (2 * levels)) - (4 << (2 * (levels - level)))) / 3
    }

    fn tiles(&self) -> u32 {
        self.length - HEADER - self.images.len().max(1) as u32 * 2
    }

    /// The image that a tile belongs to, and where it is in it. `None` for a number that is no tile.
    fn find(&self, tile: u32) -> Option<(usize, Place)> {
        // Small images have no tiles, and start where the next one does.
        let image = self.images.partition_point(|(first, _)| *first <= tile);
        let image = image.checked_sub(1)?;
        let (first, levels) = self.images[image];
        let index = tile - first;
        let level = (0..levels).find(|level| index < Self::before(levels, level + 1))?;
        let index = index - Self::before(levels, level);
        let side = 1 << (levels - level);
        Some((image, (level, index % side, index / side)))
    }

    fn number(&self, image: usize, (level, x, y): Place) -> u32 {
        let (first, levels) = self.images[image];
        first + Self::before(levels, level) + (y << (levels - level)) + x
    }

    /// The tile that shows the same place in the next smaller version, if that has tiles.
    fn coarser(&self, tile: u32) -> Option<u32> {
        let (image, (level, x, y)) = self.find(tile)?;
        let place = (level + 1, x / 2, y / 2);
        (level + 1 < self.images[image].1).then(|| self.number(image, place))
    }
}

/// A place for a tile on the graphics card.
#[derive(Clone, Copy, Default)]
struct Slot {
    /// 0 if it is empty.
    tile: u32,
    /// The number of the last list that had it.
    used: u32,
}

/// Decides which tiles are on the graphics card.
struct Residents {
    table: Table,
    slots: Vec<Slot>,
    /// The slot of each tile, counted from 1. The same as on the graphics card, after the header.
    places: Vec<u32>,
    /// How many lists there were.
    lists: u32,
    /// How many levels coarser everything is than it should be, because there is too little room.
    coarser: f32,
    /// When that changed.
    changed: u32,
    /// How many slots there can be. They are only made when they are needed.
    most_slots: usize,
    /// There is too little room, but there could be more.
    is_short: bool,
}

impl Residents {
    fn new(table: Table, room: u32, most: u32) -> Self {
        Self {
            most_slots: most as usize,
            is_short: false,
            places: vec![0; table.length as usize],
            slots: vec![Slot::default(); room as usize],
            table,
            lists: IN_USE + 1,
            coarser: 0.0,
            changed: 0,
        }
    }

    /// Takes a list of tiles, and returns those to copy and their slots. `places` is already changed.
    /// Also says whether every tile of the list is there now.
    fn ask(&mut self, wanted: impl Iterator<Item = u32>, most: usize) -> (Vec<(u32, u32)>, bool) {
        self.lists += 1;
        let mut missing = Vec::new();
        for tile in wanted {
            // Coarser versions stay as long as finer ones, to have something to show.
            let mut next = Some(tile).filter(|tile| self.table.find(*tile).is_some());
            while let Some(tile) = next {
                match self.places[tile as usize] {
                    0 => missing.push(tile),
                    place => {
                        let slot = &mut self.slots[place as usize - 1];
                        if slot.used == self.lists {
                            break;
                        }
                        slot.used = self.lists;
                    }
                }
                next = self.table.coarser(tile);
            }
        }
        // The coarsest first: they help the most pixels.
        missing.sort_unstable_by_key(|tile| {
            let level = self.table.find(*tile).map_or(0, |(_, (level, ..))| level);
            (std::cmp::Reverse(level), *tile)
        });
        missing.dedup();

        let count = missing.len();
        let mut free: Vec<_> = (0..self.slots.len() as u32)
            .filter(|index| {
                let slot = &self.slots[*index as usize];
                slot.tile == 0 || slot.used + IN_USE < self.lists
            })
            .collect();
        let in_use = self.slots.len() - free.len();
        missing.truncate(most.min(free.len()));
        // The ones that weren't used for the longest time go first. Empty ones never were.
        if missing.len() < free.len() && !missing.is_empty() {
            free.select_nth_unstable_by_key(missing.len(), |index| {
                self.slots[*index as usize].used
            });
        }
        let loaded: Vec<_> = missing.into_iter().zip(free).collect();
        for &(tile, slot) in &loaded {
            self.put(tile, slot);
        }
        self.adjust(count > loaded.len() && loaded.len() < most, in_use);
        let all = loaded.len() == count;
        (loaded, all)
    }

    fn put(&mut self, tile: u32, slot: u32) {
        let used = self.lists;
        let old = std::mem::replace(&mut self.slots[slot as usize], Slot { tile, used });
        if old.tile != 0 {
            self.places[old.tile as usize] = 0;
        }
        self.places[tile as usize] = slot + 1;
    }

    /// Without enough room, and none to add, everything gets coarser until it fits, instead of tiles
    /// taking turns.
    fn adjust(&mut self, is_full: bool, in_use: usize) {
        self.is_short = is_full && self.slots.len() < self.most_slots;
        if self.is_short {
            return;
        }
        // What a change does is only known once the tiles from before it aren't in use any more.
        if self.lists - self.changed <= IN_USE {
            return;
        }
        let step = if is_full {
            0.5
        } else if self.coarser > 0.0 && in_use * 5 < self.slots.len() * 2 {
            // Half a level finer takes twice as many tiles.
            -0.5
        } else {
            return;
        };
        self.coarser = (self.coarser + step).clamp(0.0, 8.0);
        self.changed = self.lists;
    }
}

/// A list on its way back from the graphics card.
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicUsize>,
}

/// Tells one `VirtualTextures` from the next.
static MADE: AtomicU32 = AtomicU32::new(1);

pub struct VirtualTextures {
    number: u32,
    images: Vec<Arc<Image>>,
    residents: Residents,
    compressed: bool,
    table: wgpu::Buffer,
    /// The tiles, read as colors and as plain numbers.
    colors: wgpu::TextureView,
    values: wgpu::TextureView,
    /// How many tiles are next to each other.
    per_row: u32,
    pipeline: wgpu::ComputePipeline,
    asked: wgpu::Buffer,
    readbacks: [Readback; READBACKS],
    /// The readbacks whose lists were not looked at yet, the oldest first.
    waiting: Vec<usize>,
    /// There is a new texture since the last call of `take_grown`.
    grown: bool,
    /// Tiles came or went since the last call of `take_moved`.
    moved: bool,
}

/// What one picture asks for.
pub struct Wanted {
    /// The `VirtualTextures` that it is for.
    number: u32,
    pub view: wgpu::TextureView,
    bindings: wgpu::BindGroup,
}

impl VirtualTextures {
    /// `last` is what there was before the images changed.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        images: &[Arc<Image>],
        last: Option<&Self>,
    ) -> Self {
        Self::with_memory(device, queue, images, last, MEMORY)
    }

    fn with_memory(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        images: &[Arc<Image>],
        last: Option<&Self>,
        memory: u64,
    ) -> Self {
        let compressed = is_compressed(device);
        let pixel_bytes = if compressed { 1 } else { 4 };
        let table = Table::new(images.iter().map(|image| image.size()));
        let pixels: u32 = (0..MIPS).map(|mip| (STORED >> mip).pow(2)).sum();
        let most = memory / (u64::from(pixels) * pixel_bytes);
        let room = table.tiles().clamp(1, (most as u32).max(1));
        // Few tiles are next to each other in one small layer.
        let (per_row, layers) = if room > PER_LAYER {
            let most = device.limits().max_texture_array_layers;
            (PER_LAYER_SIDE, (room / PER_LAYER).clamp(1, most))
        } else {
            (room.isqrt() + u32::from(room.isqrt().pow(2) < room), 1)
        };
        let first = last.map_or(1, |last| last.colors.texture().depth_or_array_layers());
        let first = first.min(layers);
        let [colors, values] = create_tiles(device, per_row, first);
        let mut numbers = vec![0; table.length as usize];
        numbers[1] = per_row;
        // The processor, standing in for a graphics card, ignores this for arrays of textures.
        let is_software = device.adapter_info().device_type == wgpu::DeviceType::Cpu;
        let anisotropy = if is_software { 1 } else { ANISOTROPY };
        numbers[2] = f32::from(anisotropy).to_bits();
        // Seen on an RTX 5070 Ti. With the other way, the test differed there and not on a Mac.
        numbers[3] = u32::from(device.adapter_info().vendor == NVIDIA);
        for (index, (first, levels)) in table.images.iter().enumerate() {
            let start = HEADER as usize + index * 2;
            numbers[start..start + 2].copy_from_slice(&[*first, *levels]);
        }
        let bytes = u64::from(table.length.div_ceil(32)) * 4;
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes,
                usage,
                mapped_at_creation: false,
            })
        };
        let module = gfx::shader(
            device,
            "gather tiles",
            include_str!("virtual_textures/gather.wgsl"),
        );
        let mut new = Self {
            number: MADE.fetch_add(1, Ordering::Relaxed),
            images: images.to_vec(),
            compressed,
            table: gfx::buffer(device, "tiles", &numbers, Usage::STORAGE | Usage::COPY_DST),
            colors,
            values,
            per_row,
            pipeline: gfx::compute_pipeline(device, "gather tiles", &module, "main"),
            asked: buffer(
                "asked tiles",
                Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST,
            ),
            readbacks: std::array::from_fn(|_| Readback {
                buffer: buffer("asked tiles readback", Usage::MAP_READ | Usage::COPY_DST),
                state: Arc::new(AtomicUsize::new(FREE)),
            }),
            waiting: Vec::new(),
            grown: false,
            moved: false,
            residents: {
                let [first, most] = [first, layers].map(|layers| per_row * per_row * layers);
                Residents::new(table, first.min(room), most.min(room))
            },
        };
        if let Some(last) = last {
            new.keep(queue, last);
        }
        new
    }

    /// Loads the tiles that were there before, so that nothing gets blurry when an image is added.
    fn keep(&mut self, queue: &wgpu::Queue, last: &Self) {
        let mut known = std::collections::HashMap::new();
        for (index, image) in self.images.iter().enumerate() {
            known.insert(Arc::as_ptr(image), index);
        }
        let old = &last.residents;
        let mut slots: Vec<_> = old.slots.iter().filter(|slot| slot.tile != 0).collect();
        slots.sort_by_key(|slot| std::cmp::Reverse(slot.used));
        let tiles: Vec<_> = (slots.iter())
            .filter(|slot| slot.used + IN_USE >= old.lists)
            .filter_map(|slot| old.table.find(slot.tile))
            .filter_map(|(image, place)| {
                let image = *known.get(&Arc::as_ptr(&last.images[image]))?;
                Some(self.residents.table.number(image, place))
            })
            .collect();
        self.residents.coarser = old.coarser;
        self.load(queue, tiles.into_iter(), usize::MAX);
        let coarser = self.residents.coarser.to_bits();
        queue.write_buffer(&self.table, 0, bytemuck::bytes_of(&coarser));
    }

    /// Makes room for twice as many tiles, and keeps the ones that are there.
    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let old = self.colors.texture().clone();
        let most = (self.residents.most_slots as u32).div_ceil(PER_LAYER);
        let layers = (old.depth_or_array_layers() * 2).min(most);
        [self.colors, self.values] = create_tiles(device, self.per_row, layers);
        let mut encoder = device.create_command_encoder(&Default::default());
        for mip in 0..MIPS {
            let part = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(
                part(&old),
                part(self.colors.texture()),
                wgpu::Extent3d {
                    width: old.width() >> mip,
                    height: old.height() >> mip,
                    depth_or_array_layers: old.depth_or_array_layers(),
                },
            );
        }
        queue.submit([encoder.finish()]);
        let slots = (layers * PER_LAYER) as usize;
        let slots = slots.min(self.residents.most_slots);
        self.residents.slots.resize(slots, Slot::default());
        self.residents.is_short = false;
        self.grown = true;
    }

    /// True if `bindings` changed since the last call.
    pub fn take_grown(&mut self) -> bool {
        std::mem::take(&mut self.grown)
    }

    /// True if images may look different since the last call.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// How many tiles are on the graphics card, and how many there are.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        let slots = self.residents.slots.iter();
        let loaded = slots.filter(|slot| slot.tile != 0).count();
        (loaded, self.residents.table.tiles() as usize)
    }

    /// For the shaders made by `with_tiles`.
    pub fn bindings(&self) -> [(u32, wgpu::BindingResource<'_>); 3] {
        [
            (30, self.table.as_entire_binding()),
            (31, view(&self.colors)),
            (32, view(&self.values)),
        ]
    }

    /// Makes `wanted` fit for a picture of `size` pixels.
    pub fn fit(&self, device: &wgpu::Device, wanted: &mut Option<Wanted>, size: (u32, u32)) {
        let fits = |wanted: &Wanted| {
            let texture = wanted.view.texture();
            wanted.number == self.number && (texture.width(), texture.height()) == size
        };
        if wanted.as_ref().is_some_and(fits) {
            return;
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let view = gfx::texture(device, "wanted tiles", size, WANTED_FORMAT, usage);
        let bindings = gfx::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            &[(1, gfx::view(&view)), (2, self.asked.as_entire_binding())],
        );
        *wanted = Some(Wanted {
            number: self.number,
            view,
            bindings,
        });
    }

    /// Lists what a picture asks for, after its G-buffer was drawn.
    pub fn gather(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        profiler: &mut Option<&mut Profiler>,
        wanted: &Wanted,
    ) {
        let is_free = |readback: &Readback| readback.state.load(Ordering::Acquire) == FREE;
        // If the graphics card is behind, the next frame asks for the same.
        let Some(index) = self.readbacks.iter().position(is_free) else {
            return;
        };
        encoder.clear_buffer(&self.asked, 0, None);
        let texture = wanted.view.texture();
        gfx::compute(
            encoder,
            profiler,
            "gather tiles",
            &self.pipeline,
            &wanted.bindings,
            (texture.width(), texture.height()),
        );
        let readback = &self.readbacks[index];
        encoder.copy_buffer_to_buffer(&self.asked, 0, &readback.buffer, 0, self.asked.size());
        readback.state.store(COPIED, Ordering::Release);
        self.waiting.push(index);
    }

    /// Call after submitting what `gather` recorded.
    pub fn submitted(&self) {
        for readback in &self.readbacks {
            if readback.state.load(Ordering::Acquire) != COPIED {
                continue;
            }
            readback.state.store(MAPPING, Ordering::Release);
            let state = readback.state.clone();
            (readback.buffer).map_async(wgpu::MapMode::Read, .., move |result| {
                let next = if result.is_ok() { MAPPED } else { FREE };
                state.store(next, Ordering::Release);
            });
        }
    }

    /// Copies missing tiles to the graphics card, for the lists that arrived, but not too many at once
    /// unless something waits for them. Call `take_grown` afterwards. Returns how many lists
    /// there were with nothing missing, or 0 if something still is.
    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, waits: bool) -> u32 {
        let most = if waits { usize::MAX } else { MOST_LOADED };
        let mut complete = 0;
        while let Some(&index) = self.waiting.first() {
            let readback = &self.readbacks[index];
            match readback.state.load(Ordering::Acquire) {
                COPIED | MAPPING => break,
                MAPPED => {
                    let bits: Vec<u32> = (readback.buffer.get_mapped_range(..).ok())
                        .map(|bytes| bytemuck::pod_collect_to_vec(&bytes))
                        .unwrap_or_default();
                    readback.buffer.unmap();
                    readback.state.store(FREE, Ordering::Release);
                    match self.load(queue, tiles_in(&bits), most) {
                        true => complete += 1,
                        false => complete = 0,
                    }
                    if self.residents.is_short {
                        self.grow(device, queue);
                    }
                }
                // It failed.
                _ => {}
            }
            self.waiting.remove(0);
        }
        complete
    }

    /// Returns true if nothing was missing.
    fn load(&mut self, queue: &wgpu::Queue, tiles: impl Iterator<Item = u32>, most: usize) -> bool {
        let coarser = self.residents.coarser;
        let before = self.residents.slots.clone();
        let (loaded, all) = self.residents.ask(tiles, most);
        let mut changed = Vec::new();
        for &(tile, slot) in &loaded {
            self.copy(queue, tile, slot);
            let old = before[slot as usize].tile;
            changed.extend([tile, old].into_iter().filter(|tile| *tile != 0));
        }
        self.write_places(queue, changed);
        let is_same = coarser == self.residents.coarser;
        if !is_same {
            let bits = self.residents.coarser.to_bits();
            queue.write_buffer(&self.table, 0, bytemuck::bytes_of(&bits));
        }
        self.moved |= !loaded.is_empty() || !is_same;
        all && loaded.is_empty() && is_same
    }

    fn write_places(&self, queue: &wgpu::Queue, mut changed: Vec<u32>) {
        changed.sort_unstable();
        // Tiles that are close together in the table go in one write, with what is in between.
        for group in changed.chunk_by(|a, b| b - a < 256) {
            let (first, last) = (group[0], group[group.len() - 1]);
            let places = &self.residents.places[first as usize..=last as usize];
            queue.write_buffer(
                &self.table,
                u64::from(first) * 4,
                bytemuck::cast_slice(places),
            );
        }
    }

    fn copy(&self, queue: &wgpu::Queue, tile: u32, slot: u32) {
        let Some((image, place)) = self.residents.table.find(tile) else {
            return;
        };
        let index = slot % PER_LAYER;
        for mip in 0..MIPS {
            let side = STORED >> mip;
            let blocks = tile_blocks(&self.images[image], place, mip);
            let data: Cow<[u8]> = if self.compressed {
                blocks.into()
            } else {
                decompress(&blocks, side as usize).into()
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: index % self.per_row * side,
                        y: index / self.per_row * side,
                        z: slot / PER_LAYER,
                    },
                    ..self.colors.texture().as_image_copy()
                },
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    // The same for a row of pixels and one of blocks.
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

/// Whether images stay compressed on the graphics card. Those of computers can read that. Others get
/// plain pixels.
pub fn is_compressed(device: &wgpu::Device) -> bool {
    let compression = wgpu::Features::TEXTURE_COMPRESSION_BC;
    device.features().contains(compression)
}

/// A texture with room for tiles, to read as colors and as plain numbers.
fn create_tiles(device: &wgpu::Device, per_row: u32, layers: u32) -> [wgpu::TextureView; 2] {
    let (color_format, value_format) = if is_compressed(device) {
        (Format::Bc7RgbaUnormSrgb, Format::Bc7RgbaUnorm)
    } else {
        (Format::Rgba8UnormSrgb, Format::Rgba8Unorm)
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tiles"),
        size: wgpu::Extent3d {
            width: per_row * STORED,
            height: per_row * STORED,
            depth_or_array_layers: layers,
        },
        mip_level_count: MIPS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: value_format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[color_format],
        texture_binding_view_dimension: None,
    });
    [color_format, value_format].map(|format| {
        texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    })
}

/// The numbers of the bits that are set.
fn tiles_in(bits: &[u32]) -> impl Iterator<Item = u32> {
    bits.iter().enumerate().flat_map(|(index, &word)| {
        let ones = std::iter::successors(Some(word), |word| Some(word & word.wrapping_sub(1)));
        ones.take_while(|word| *word != 0)
            .map(move |word| index as u32 * 32 + word.trailing_zeros())
    })
}

/// The blocks of a tile and its border. Images repeat, so over the edge is the other side.
fn tile_blocks(image: &Image, (level, x, y): Place, mip: u32) -> Vec<u8> {
    let level = level + mip;
    let blocks = image.levels[level as usize].as_chunks::<16>().0;
    let size = (image.size() >> level) as usize / 4;
    let [tile, border, stored] = [TILE, BORDER, STORED].map(|length| (length >> mip) as usize / 4);
    let start = |place: u32| place as usize * tile + size - border;
    let mut out = Vec::with_capacity(stored * stored * 16);
    for row in 0..stored {
        let row = &blocks[(start(y) + row) % size * size..][..size];
        for column in 0..stored {
            out.extend_from_slice(&row[(start(x) + column) % size]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tile_has_a_number_of_its_own() {
        // The second and the last are too small for tiles.
        let table = Table::new([1024, 128, 256, 4].into_iter());
        assert_eq!(table.tiles(), 64 + 16 + 4 + 4);
        let mut expected = HEADER + 4 * 2;
        for (image, levels) in [(0, 3), (2, 1)] {
            for level in 0..levels {
                let side = 1 << (levels - level);
                for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
                    let place = (level, x, y);
                    assert_eq!(table.number(image, place), expected);
                    assert_eq!(table.find(expected), Some((image, place)));
                    expected += 1;
                }
            }
        }
        assert_eq!(expected, table.length);
        for no_tile in [0, HEADER, expected] {
            assert_eq!(table.find(no_tile), None);
        }
        let coarser = table.coarser(table.number(0, (0, 5, 2))).unwrap();
        assert_eq!(table.find(coarser), Some((0, (1, 2, 1))));
        assert_eq!(table.coarser(table.number(0, (2, 1, 1))), None);
    }

    #[test]
    fn bits_become_numbers() {
        let bits = [0b101, 0, 1 << 31 | 2];
        assert_eq!(tiles_in(&bits).collect::<Vec<_>>(), [0, 2, 65, 95]);
    }

    #[test]
    fn the_coarsest_tiles_come_first_and_the_oldest_leave() {
        let table = Table::new([512].into_iter());
        let fine = |x| table.number(0, (0, x, 0));
        let (a, b, c) = (fine(0), fine(1), fine(3));
        let [ab, other] = [0, 1].map(|x| table.number(0, (1, x, 0)));
        let mut residents = Residents::new(table, 4, 4);
        // Only one fits in the first frame, and it is the one that both share.
        let (loaded, all) = residents.ask([a, b].into_iter(), 1);
        assert!(loaded.len() == 1 && loaded[0].0 == ab && !all);
        let (loaded, all) = residents.ask([a, b].into_iter(), 10);
        assert!(loaded.len() == 2 && all);
        assert!(residents.ask([a, b].into_iter(), 10).0.is_empty());
        // One of the two that it needs fits next to those in use.
        let (loaded, all) = residents.ask([c].into_iter(), 10);
        assert!(loaded.len() == 1 && loaded[0].0 == other && !all);
        // Later the old ones are not in use any more.
        for _ in 0..=IN_USE {
            residents.ask([a].into_iter(), 10);
        }
        residents.ask([a, c].into_iter(), 10);
        assert!(
            [a, ab, c, other]
                .map(|tile| residents.places[tile as usize])
                .iter()
                .all(|place| *place > 0)
        );
        assert_eq!(residents.places[b as usize], 0);
    }

    #[test]
    fn too_many_tiles_make_everything_coarser_until_they_fit() {
        let table = Table::new([2048].into_iter());
        let all: Vec<_> = (0..256)
            .map(|index| table.number(0, (0, index % 16, index / 16)))
            .collect();
        let few = all[..2].to_vec();
        let mut residents = Residents::new(table, 20, 40);
        residents.ask(all.iter().copied(), 30);
        assert!(residents.is_short);
        residents.slots.resize(40, Slot::default());
        for _ in 0..IN_USE * 3 {
            residents.ask(all.iter().copied(), 10);
        }
        assert!(residents.coarser >= 1.0 && !residents.is_short);
        for _ in 0..IN_USE * 20 {
            residents.ask(few.iter().copied(), 10);
        }
        assert_eq!(residents.coarser, 0.0);
    }

    #[test]
    fn a_tile_has_the_pixels_around_it() {
        // Every block has a number, so it is easy to see which ones were copied.
        let level = |size: u32| {
            let blocks = (size.max(4) / 4).pow(2);
            (0..blocks)
                .flat_map(|n| u128::from(n).to_le_bytes())
                .collect()
        };
        let image = Image {
            levels: (0..=9).rev().map(|n| level(1 << n)).collect(),
        };
        assert_eq!(image.size(), 512);
        let blocks = tile_blocks(&image, (0, 3, 0), 0);
        let number =
            |x: usize, y: usize| u128::from_le_bytes(blocks.as_chunks::<16>().0[y * 36 + x]);
        assert_eq!(blocks.len(), 36 * 36 * 16);
        // The image has 128 blocks on each side. This tile starts at column 96 of row 0.
        assert_eq!(number(2, 2), 96);
        assert_eq!(number(0, 2), 94);
        // Over the right and the upper edge is the other side.
        assert_eq!(number(34, 2), 0);
        assert_eq!(number(2, 0), 126 * 128 + 96);
        // At half the size, the image has 64 blocks, and this tile starts at 48.
        let half = tile_blocks(&image, (0, 3, 0), 1);
        let number = |x: usize, y: usize| u128::from_le_bytes(half.as_chunks::<16>().0[y * 18 + x]);
        assert_eq!(half.len(), 18 * 18 * 16);
        assert_eq!([number(1, 1), number(0, 1), number(17, 1)], [48, 47, 0]);
    }
}
