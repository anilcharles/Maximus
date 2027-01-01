//! Follows sounds on their way from wall to wall until they reach the ear.
//!
//! That takes longer than a frame, so it happens on a thread of its own. It starts again with the newest
//! places whenever it is done. What it finds goes straight to the effects in space.rs.

use std::{
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use glam::{Quat, Vec3};
use rapier3d::prelude::{Pose, RigidBodyHandle, SharedShape};

use crate::{
    physics::Physics,
    steam_audio::{
        Care, Head, Reflected, Simulator, Source, Stand, SteamAudio, Surface, Triangles, Walls,
    },
};

/// How many sounds have an echo of their own at once, with those that are over and still ring. Each is work for
/// the thread of the sound device.
pub const MOST: usize = 10;
/// How many frames an effect takes at once. Longer blocks are much less work, and nobody hears that an
/// echo is a hundredth of a second late.
pub const FRAMES: usize = 512;
/// How long the longest echo is.
pub const SECONDS: f32 = 2.0;
/// Walls are only compared this often.
const LOOKS: Duration = Duration::from_millis(300);
/// More would take too long to follow.
const MOST_MOVERS: usize = 64;
/// Making an effect takes longer than a frame has to spare, so some wait for the next sounds.
const STOCK: usize = 4;
/// The shortest and the longest rest after all sounds were followed.
const RESTS: [Duration; 2] = [Duration::from_millis(30), Duration::from_millis(150)];
/// What is smaller, in meters, sends nothing back that somebody would hear.
const SMALL: f32 = 0.3;

/// Where a sound is, and how it comes back from there.
#[derive(Default)]
pub struct Spot {
    source: OnceLock<Source>,
    is_known: AtomicBool,
}

impl Spot {
    /// Nothing until it was followed once.
    pub fn source(&self) -> Option<&Source> {
        let source = self.source.get()?;
        self.is_known.load(Ordering::Acquire).then_some(source)
    }
}

/// A part of something solid.
#[derive(Clone)]
pub struct Piece {
    pub shape: SharedShape,
    /// Within what moves, or in the world if nothing does.
    pub pose: Pose,
    pub surface: Surface,
}

/// Everything solid in a scene.
#[derive(Clone, Default)]
pub struct Solids {
    pub still: Vec<Piece>,
    pub moving: Vec<(RigidBodyHandle, Vec<Piece>)>,
}

/// What the thread should do next.
#[derive(Default)]
struct Ask {
    ear: Option<Stand>,
    spots: Vec<(Arc<Spot>, Vec3)>,
    solids: Option<Solids>,
    /// Where each of `Solids::moving` is.
    places: Vec<(Vec3, Quat)>,
    ends: bool,
}

#[derive(Default)]
struct Shared {
    ask: Mutex<Ask>,
    news: Condvar,
    stock: Mutex<Vec<Reflected>>,
}

pub struct Reflections {
    shared: Arc<Shared>,
    /// At the ear itself. Sounds that just started come back like this.
    common: Arc<Spot>,
    movers: Vec<RigidBodyHandle>,
    /// What the walls were like when they were handed over.
    known: Option<u64>,
    looks: Option<Instant>,
}

impl Drop for Reflections {
    fn drop(&mut self) {
        self.tell(|ask| ask.ends = true);
    }
}

impl Reflections {
    /// `head` is for blocks of `FRAMES`.
    pub fn new(audio: &'static SteamAudio, head: Arc<Head>, rate: u32) -> Self {
        let shared = Arc::<Shared>::default();
        let care = Care {
            rate,
            frames: FRAMES,
            sources: MOST + 1,
            rays: 2048,
            bounces: 64,
            seconds: SECONDS,
            // Everything else needs the processor too.
            threads: std::thread::available_parallelism().map_or(1, |all| (all.get() / 4).max(1)),
        };
        let own = shared.clone();
        std::thread::spawn(move || match Simulator::new(audio, care) {
            Ok(simulator) => work(audio, simulator, &head, &own),
            Err(error) => log::warn!("sounds do not come back from walls: {error}"),
        });
        Self {
            shared,
            common: Arc::default(),
            movers: Vec::new(),
            known: None,
            looks: None,
        }
    }

    pub fn common(&self) -> Arc<Spot> {
        self.common.clone()
    }

    /// For another scene, where nothing is known of it.
    pub fn forget(&self) {
        self.common.is_known.store(false, Ordering::Release);
    }

    /// An effect that was made before, if there is still one.
    pub fn effect(&self) -> Option<Reflected> {
        let stock = self.shared.stock.lock();
        stock.unwrap_or_else(|stock| stock.into_inner()).pop()
    }

    fn tell(&self, change: impl FnOnce(&mut Ask)) {
        let mut ask = self
            .shared
            .ask
            .lock()
            .unwrap_or_else(|ask| ask.into_inner());
        change(&mut ask);
        self.shared.news.notify_one();
    }

    /// Says where everything is now. `without` is an object that sounds go through, such as the player whose
    /// ears these are.
    pub fn follow(
        &mut self,
        physics: &Physics,
        without: Option<usize>,
        ear: Stand,
        mut spots: Vec<(Arc<Spot>, Vec3)>,
    ) {
        debug_assert!(spots.len() <= MOST);
        let mut solids = None;
        if self.looks.is_none_or(|time| time.elapsed() > LOOKS) {
            self.looks = Some(Instant::now());
            let now = physics.looks_of_solids(without);
            if self.known != Some(now) {
                self.known = Some(now);
                let all = physics.solids(without, MOST_MOVERS);
                self.movers = all.moving.iter().map(|(handle, _)| *handle).collect();
                solids = Some(all);
            }
        }
        let places = physics.places(&self.movers);
        spots.push((self.common.clone(), Vec3::from_array(ear.place)));
        self.tell(|ask| {
            ask.ear = Some(ear);
            ask.spots = spots;
            ask.places = places;
            // Those from before may not be there yet.
            if solids.is_some() {
                ask.solids = solids;
            }
        });
    }
}

fn work(audio: &'static SteamAudio, mut simulator: Simulator, head: &Arc<Head>, shared: &Shared) {
    let mut known: Vec<Arc<Spot>> = Vec::new();
    loop {
        let stock = || {
            shared
                .stock
                .lock()
                .unwrap_or_else(|stock| stock.into_inner())
        };
        while stock().len() < STOCK
            && let Ok(effect) = Reflected::new(head.clone(), SECONDS)
        {
            stock().push(effect);
        }
        let ask = {
            let ask = shared.ask.lock().unwrap_or_else(|ask| ask.into_inner());
            let waits = |ask: &mut Ask| ask.ear.is_none() && !ask.ends;
            let ask = shared.news.wait_while(ask, waits);
            std::mem::take(&mut *ask.unwrap_or_else(|ask| ask.into_inner()))
        };
        let (Some(ear), false) = (ask.ear, ask.ends) else {
            return;
        };
        if let Some(solids) = ask.solids {
            let moving = solids.moving.iter().map(|(_, pieces)| triangles(pieces));
            let moving: Vec<_> = moving.zip(ask.places.iter().copied()).collect();
            match Walls::new(audio, &triangles(&solids.still), &moving) {
                Ok(walls) => simulator.set_walls(walls),
                Err(error) => log::warn!("sounds do not come back from walls: {error}"),
            }
        } else if let Some(walls) = simulator.walls() {
            walls.go_on(&ask.places);
        }
        known.retain(|old| {
            let stays = ask.spots.iter().any(|(spot, _)| Arc::ptr_eq(spot, old));
            if let (false, Some(source)) = (stays, old.source.get()) {
                simulator.remove(source);
            }
            stays
        });
        for (spot, place) in &ask.spots {
            if !known.iter().any(|old| Arc::ptr_eq(old, spot)) {
                if spot.source.get().is_none() {
                    match simulator.source() {
                        Ok(source) => drop(spot.source.set(source)),
                        Err(_) => continue,
                    }
                }
                if let Some(source) = spot.source.get() {
                    simulator.add(source);
                }
                known.push(spot.clone());
            }
            if let Some(source) = spot.source.get() {
                simulator.put(source, *place);
            }
        }
        simulator.commit();
        if simulator.walls().is_none() {
            continue;
        }
        let start = Instant::now();
        simulator.run(&ear);
        for spot in &known {
            spot.is_known.store(true, Ordering::Release);
        }
        // The rest of the game needs the processor too.
        std::thread::sleep(start.elapsed().clamp(RESTS[0], RESTS[1]));
    }
}

/// The triangles of some pieces, without what is too small.
fn triangles(pieces: &[Piece]) -> Triangles {
    let mut all = Triangles::default();
    for piece in pieces {
        if piece.shape.compute_local_bounding_sphere().radius < SMALL {
            continue;
        }
        let known = all
            .surfaces
            .iter()
            .position(|known| *known == piece.surface);
        let surface = known.unwrap_or_else(|| {
            all.surfaces.push(piece.surface);
            all.surfaces.len() - 1
        });
        add(&mut all, &piece.shape, &piece.pose, surface as i32);
    }
    all
}

fn add(all: &mut Triangles, shape: &SharedShape, pose: &Pose, surface: i32) {
    use rapier3d::parry::shape::TypedShape;
    let (points, triangles) = match shape.as_typed_shape() {
        TypedShape::Cuboid(cuboid) => cuboid.to_trimesh(),
        TypedShape::Ball(ball) => ball.to_trimesh(12, 6),
        TypedShape::TriMesh(mesh) => (mesh.vertices().to_vec(), mesh.indices().to_vec()),
        TypedShape::ConvexPolyhedron(hull) => hull.to_trimesh(),
        TypedShape::Compound(parts) => {
            for (own, shape) in parts.shapes() {
                add(all, shape, &(*pose * *own), surface);
            }
            return;
        }
        // Somebody who stands there.
        _ => return,
    };
    let first = all.points.len() as u32;
    let points = points.into_iter().map(|point| (*pose * point).to_array());
    all.points.extend(points);
    all.surface_of.extend(triangles.iter().map(|_| surface));
    let triangles = triangles.into_iter();
    all.triangles
        .extend(triangles.map(|corners| corners.map(|corner| corner + first)));
}
