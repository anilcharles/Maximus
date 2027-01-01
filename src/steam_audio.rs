//! Steam Audio, a library by Valve that works out how sounds reach both ears and come back from walls:
//! https://valvesoftware.github.io/steam-audio
//!
//! The library is large and not part of the program. `get-steam-audio.sh` fetches it, and releases
//! come with it. Without it, sounds only come from the left or the right. Here are the parts of it that
//! space.rs and sound_walls.rs use.

use std::{
    ffi::{c_char, c_int, c_void},
    path::PathBuf,
    ptr,
    sync::OnceLock,
};

use glam::{Quat, Vec3};
use kira::Frame;
use libloading::Library;

use crate::install;

const FILE: &str = if cfg!(target_os = "macos") {
    "libphonon.dylib"
} else if cfg!(windows) {
    "phonon.dll"
} else {
    "libphonon.so"
};
/// 4.8.1, the version of the functions and types below.
const VERSION: u32 = 4 << 16 | 8 << 8 | 1;
/// Sound from all directions in four parts: from everywhere, and along each axis.
pub const PARTS: usize = 4;
const ORDER: c_int = 1;

type Handle = *mut c_void;
type Point = [f32; 3];

#[repr(C)]
struct ContextSettings {
    version: u32,
    log: Handle,
    allocate: Handle,
    free: Handle,
    /// Of the instructions of the processor, the newest that may be used.
    level: c_int,
    flags: c_int,
}

/// Which way somebody or something looks.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stand {
    pub right: Point,
    pub up: Point,
    pub ahead: Point,
    pub place: Point,
}

impl Stand {
    /// For what sounds the same in all directions.
    pub fn at(place: Vec3) -> Self {
        Self {
            right: Vec3::X.to_array(),
            up: Vec3::Y.to_array(),
            ahead: Vec3::NEG_Z.to_array(),
            place: place.to_array(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioSettings {
    rate: c_int,
    frames: c_int,
}

#[repr(C)]
struct AudioBuffer {
    channels: c_int,
    frames: c_int,
    data: *const *mut f32,
}

#[repr(C)]
struct HrtfSettings {
    kind: c_int,
    file: *const c_char,
    data: *const u8,
    size: c_int,
    volume: f32,
    norm: c_int,
}

#[repr(C)]
struct BinauralParams {
    direction: Point,
    interpolation: c_int,
    blend: f32,
    hrtf: Handle,
    delays: *mut f32,
}

#[repr(C)]
struct SpeakerLayout {
    kind: c_int,
    count: c_int,
    places: *const Point,
}

#[repr(C)]
struct DecodeSettings {
    layout: SpeakerLayout,
    hrtf: Handle,
    order: c_int,
}

#[repr(C)]
struct DecodeParams {
    order: c_int,
    hrtf: Handle,
    stand: Stand,
    binaural: c_int,
}

#[repr(C)]
struct ReflectionSettings {
    kind: c_int,
    length: c_int,
    channels: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ReflectionParams {
    kind: c_int,
    response: Handle,
    times: [f32; 3],
    tones: [f32; 3],
    delay: c_int,
    channels: c_int,
    length: c_int,
    device: Handle,
    slot: c_int,
}

#[repr(C)]
struct SceneSettings {
    kind: c_int,
    callbacks: [Handle; 4],
    user: Handle,
    devices: [Handle; 2],
}

/// How much of a sound a surface swallows, and how much it lets through, of low, middle and high tones.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Surface {
    pub swallows: [f32; 3],
    /// From 0 for a mirror to 1 for one that sends sounds everywhere.
    pub scatters: f32,
    pub lets_through: [f32; 3],
}

#[repr(C)]
struct MeshSettings {
    points: c_int,
    triangles: c_int,
    surfaces: c_int,
    point: *const Point,
    triangle: *const [u32; 3],
    surface_of: *const c_int,
    surface: *const Surface,
}

/// The rows of a matrix.
type Transform = [[f32; 4]; 4];

#[repr(C)]
struct InstanceSettings {
    scene: Handle,
    transform: Transform,
}

#[repr(C)]
struct SimulationSettings {
    flags: c_int,
    scene: c_int,
    reflections: c_int,
    occlusion: c_int,
    rays: c_int,
    directions: c_int,
    seconds: f32,
    order: c_int,
    sources: c_int,
    threads: c_int,
    batch: c_int,
    paths: c_int,
    rate: c_int,
    frames: c_int,
    devices: [Handle; 3],
}

#[repr(C)]
struct AttenuationModel {
    kind: c_int,
    nearest: f32,
    callback: Handle,
    user: Handle,
    dirty: c_int,
}

#[repr(C)]
struct AirModel {
    kind: c_int,
    amounts: [f32; 3],
    callback: Handle,
    user: Handle,
    dirty: c_int,
}

#[repr(C)]
struct Directivity {
    weight: f32,
    power: f32,
    callback: Handle,
    user: Handle,
}

#[repr(C)]
struct SourceInputs {
    flags: c_int,
    direct: c_int,
    source: Stand,
    attenuation: AttenuationModel,
    air: AirModel,
    directivity: Directivity,
    occlusion: c_int,
    radius: f32,
    samples: c_int,
    times: [f32; 3],
    transition: f32,
    overlap: f32,
    baked: c_int,
    /// Which baked data, which isn't used.
    baked_kind: [c_int; 2],
    baked_place: [f32; 4],
    probes: Handle,
    visible: [f32; 3],
    path_order: c_int,
    checks: c_int,
    finds: c_int,
    walls: c_int,
    deviation: Handle,
}

#[repr(C)]
struct SharedInputs {
    ear: Stand,
    rays: c_int,
    bounces: c_int,
    seconds: f32,
    order: c_int,
    nearest: f32,
    callback: Handle,
    user: Handle,
}

#[repr(C)]
struct Outputs {
    /// Of the way without walls.
    direct: [u32; 12],
    reflections: ReflectionParams,
    paths: PathParams,
}

#[repr(C)]
struct PathParams {
    tones: [f32; 3],
    parts: Handle,
    order: c_int,
    binaural: c_int,
    hrtf: Handle,
    ear: Stand,
    normal: c_int,
}

const CONVOLUTION: c_int = 0;
const REFLECTIONS: c_int = 1 << 1;
const SUCCESS: c_int = 0;

/// Declares the functions of the library that are used, as in its phonon.h.
macro_rules! functions {
    ($($name:ident = $symbol:literal: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        struct Call {
            $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
            _library: Library,
        }

        impl Call {
            /// # Safety
            /// The library has to be Steam Audio, with the version above.
            unsafe fn load(library: Library) -> Result<Self, libloading::Error> {
                // SAFETY: the types are those of phonon.h.
                unsafe {
                    Ok(Self {
                        $($name: *library.get($symbol)?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}

functions! {
    context_create = b"iplContextCreate": fn(*const ContextSettings, *mut Handle) -> c_int;
    hrtf_create = b"iplHRTFCreate": fn(Handle, *const AudioSettings, *const HrtfSettings, *mut Handle) -> c_int;
    hrtf_release = b"iplHRTFRelease": fn(*mut Handle);
    binaural_create = b"iplBinauralEffectCreate": fn(Handle, *const AudioSettings, *const Handle, *mut Handle) -> c_int;
    binaural_release = b"iplBinauralEffectRelease": fn(*mut Handle);
    binaural_apply = b"iplBinauralEffectApply":
        fn(Handle, *const BinauralParams, *const AudioBuffer, *const AudioBuffer) -> c_int;
    decode_create = b"iplAmbisonicsDecodeEffectCreate":
        fn(Handle, *const AudioSettings, *const DecodeSettings, *mut Handle) -> c_int;
    decode_release = b"iplAmbisonicsDecodeEffectRelease": fn(*mut Handle);
    decode_apply = b"iplAmbisonicsDecodeEffectApply":
        fn(Handle, *const DecodeParams, *const AudioBuffer, *const AudioBuffer) -> c_int;
    reflection_create = b"iplReflectionEffectCreate":
        fn(Handle, *const AudioSettings, *const ReflectionSettings, *mut Handle) -> c_int;
    reflection_release = b"iplReflectionEffectRelease": fn(*mut Handle);
    reflection_apply = b"iplReflectionEffectApply":
        fn(Handle, *const ReflectionParams, *const AudioBuffer, *const AudioBuffer, Handle) -> c_int;
    scene_create = b"iplSceneCreate": fn(Handle, *const SceneSettings, *mut Handle) -> c_int;
    scene_release = b"iplSceneRelease": fn(*mut Handle);
    scene_commit = b"iplSceneCommit": fn(Handle);
    mesh_create = b"iplStaticMeshCreate": fn(Handle, *const MeshSettings, *mut Handle) -> c_int;
    mesh_release = b"iplStaticMeshRelease": fn(*mut Handle);
    mesh_add = b"iplStaticMeshAdd": fn(Handle, Handle);
    instance_create = b"iplInstancedMeshCreate": fn(Handle, *const InstanceSettings, *mut Handle) -> c_int;
    instance_release = b"iplInstancedMeshRelease": fn(*mut Handle);
    instance_add = b"iplInstancedMeshAdd": fn(Handle, Handle);
    instance_move = b"iplInstancedMeshUpdateTransform": fn(Handle, Handle, Transform);
    simulator_create = b"iplSimulatorCreate": fn(Handle, *const SimulationSettings, *mut Handle) -> c_int;
    simulator_release = b"iplSimulatorRelease": fn(*mut Handle);
    simulator_scene = b"iplSimulatorSetScene": fn(Handle, Handle);
    simulator_inputs = b"iplSimulatorSetSharedInputs": fn(Handle, c_int, *const SharedInputs);
    simulator_commit = b"iplSimulatorCommit": fn(Handle);
    simulator_run = b"iplSimulatorRunReflections": fn(Handle);
    source_create = b"iplSourceCreate": fn(Handle, *const c_int, *mut Handle) -> c_int;
    source_release = b"iplSourceRelease": fn(*mut Handle);
    source_add = b"iplSourceAdd": fn(Handle, Handle);
    source_remove = b"iplSourceRemove": fn(Handle, Handle);
    source_inputs = b"iplSourceSetInputs": fn(Handle, c_int, *const SourceInputs);
    source_outputs = b"iplSourceGetOutputs": fn(Handle, c_int, *mut Outputs);
}

/// The library with its one context, which stay until Maximus ends.
pub struct SteamAudio {
    call: Call,
    context: Handle,
}

// SAFETY: the context can be used by all threads at once. It is only handed to functions that make
// something new.
unsafe impl Send for SteamAudio {}
// SAFETY: as above.
unsafe impl Sync for SteamAudio {}

/// Where the library is, if it is installed. Only looks in places that come with the program.
fn library() -> Option<PathBuf> {
    install::beside("steam-audio", FILE)
}

/// Nothing if the library isn't installed or doesn't work. Reading it takes a moment the first time.
pub fn steam_audio() -> Result<&'static SteamAudio, &'static str> {
    static FOUND: OnceLock<Result<SteamAudio, String>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let path = library().ok_or("it is not installed")?;
        SteamAudio::open(&path)
    });
    found.as_ref().map_err(String::as_str)
}

impl SteamAudio {
    fn open(path: &std::path::Path) -> Result<Self, String> {
        // SAFETY: this is the file that `get-steam-audio.sh` puts there. It has nothing that runs on its
        // own except for what every C++ library does.
        let call = unsafe { Library::new(path).and_then(|library| Call::load(library)) };
        let call = call.map_err(|error| error.to_string())?;
        let settings = ContextSettings {
            version: VERSION,
            log: ptr::null_mut(),
            allocate: ptr::null_mut(),
            free: ptr::null_mut(),
            // AVX2. The library looks which of them there are.
            level: if cfg!(target_arch = "x86_64") { 3 } else { 0 },
            flags: 0,
        };
        let context = made(|context| {
            // SAFETY: the settings are as in phonon.h.
            unsafe { (call.context_create)(&settings, context) }
        })?;
        Ok(Self { call, context })
    }
}

/// Gives what a function of the library made, if it worked.
fn made(make: impl FnOnce(*mut Handle) -> c_int) -> Result<Handle, String> {
    let mut handle = ptr::null_mut();
    match make(&mut handle) {
        SUCCESS if !handle.is_null() => Ok(handle),
        error => Err(format!("it stopped with error {error}")),
    }
}

/// Something of the library that is given back when it is dropped.
struct Owned {
    handle: Handle,
    release: unsafe extern "C" fn(*mut Handle),
}

// SAFETY: nothing of it belongs to a thread. Who uses it makes sure that only one does so at a time.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: it was made by the library, which is never closed, and is given back once.
        unsafe { (self.release)(&mut self.handle) };
    }
}

/// How a head changes a sound on its way to each ear, for blocks of one length.
pub struct Head {
    audio: &'static SteamAudio,
    settings: AudioSettings,
    hrtf: Owned,
}

// SAFETY: it never changes after it was made.
unsafe impl Sync for Head {}

impl Head {
    pub fn new(
        audio: &'static SteamAudio,
        rate: u32,
        frames: usize,
    ) -> Result<std::sync::Arc<Self>, String> {
        let settings = AudioSettings {
            rate: rate as c_int,
            frames: frames as c_int,
        };
        let hrtf = HrtfSettings {
            kind: 0,
            file: ptr::null(),
            data: ptr::null(),
            size: 0,
            volume: 1.0,
            norm: 0,
        };
        // SAFETY: the settings are as in phonon.h.
        let handle = made(|made| unsafe {
            (audio.call.hrtf_create)(audio.context, &settings, &hrtf, made)
        })?;
        let release = audio.call.hrtf_release;
        let hrtf = Owned { handle, release };
        Ok(std::sync::Arc::new(Self {
            audio,
            settings,
            hrtf,
        }))
    }
}

/// Frames as the library wants them: each channel on its own.
struct Channels<const COUNT: usize>([Vec<f32>; COUNT]);

impl<const COUNT: usize> Channels<COUNT> {
    fn new(frames: usize) -> Self {
        Self(std::array::from_fn(|_| vec![0.0; frames]))
    }

    /// Lets the library use them.
    fn lend<T>(&mut self, lend: impl FnOnce(*const AudioBuffer) -> T) -> T {
        let frames = self.0[0].len() as c_int;
        let data: [*mut f32; COUNT] = self.0.each_mut().map(|channel| channel.as_mut_ptr());
        lend(&AudioBuffer {
            channels: COUNT as c_int,
            frames,
            data: data.as_ptr(),
        })
    }
}

/// Lets a sound come from a direction, as it is heard with headphones.
pub struct Binaural {
    head: std::sync::Arc<Head>,
    effect: Owned,
    sound: Channels<2>,
    heard: Channels<2>,
}

impl Binaural {
    pub fn new(head: std::sync::Arc<Head>) -> Result<Self, String> {
        let (audio, settings) = (head.audio, head.settings);
        // SAFETY: its settings are only the head.
        let handle = made(|made| unsafe {
            (audio.call.binaural_create)(audio.context, &settings, &head.hrtf.handle, made)
        })?;
        let release = audio.call.binaural_release;
        let frames = settings.frames as usize;
        Ok(Self {
            head,
            effect: Owned { handle, release },
            sound: Channels::new(frames),
            heard: Channels::new(frames),
        })
    }

    /// Changes one block. `way` is to the right, up and back, and with a `part` of 0 it comes from nowhere.
    pub fn apply(&mut self, frames: &mut [Frame], way: Vec3, part: f32) {
        let [left, right] = &mut self.sound.0;
        for (index, frame) in frames.iter().enumerate() {
            (left[index], right[index]) = (frame.left, frame.right);
        }
        let params = BinauralParams {
            direction: way.to_array(),
            interpolation: 1,
            blend: part,
            hrtf: self.head.hrtf.handle,
            delays: ptr::null_mut(),
        };
        let (call, effect) = (&self.head.audio.call, self.effect.handle);
        self.sound.lend(|sound| {
            self.heard.lend(|heard| {
                // SAFETY: both have as many frames as the effect was made for, and two channels.
                unsafe { (call.binaural_apply)(effect, &params, sound, heard) }
            })
        });
        let [left, right] = &self.heard.0;
        for (index, frame) in frames.iter_mut().enumerate() {
            *frame = Frame::new(left[index], right[index]);
        }
    }
}

/// Lets a sound come back from walls.
pub struct Reflected {
    head: std::sync::Arc<Head>,
    effect: Owned,
    decode: Owned,
    sound: Channels<1>,
    parts: Channels<PARTS>,
    heard: Channels<2>,
}

impl Reflected {
    /// With how long the longest echo is.
    pub fn new(head: std::sync::Arc<Head>, seconds: f32) -> Result<Self, String> {
        let (audio, settings) = (head.audio, head.settings);
        let reflection = ReflectionSettings {
            kind: CONVOLUTION,
            length: (seconds * settings.rate as f32).ceil() as c_int,
            channels: PARTS as c_int,
        };
        // SAFETY: the settings are as in phonon.h.
        let handle = made(|made| unsafe {
            (audio.call.reflection_create)(audio.context, &settings, &reflection, made)
        })?;
        let release = audio.call.reflection_release;
        let effect = Owned { handle, release };
        let decode = DecodeSettings {
            layout: SpeakerLayout {
                // Stereo.
                kind: 1,
                count: 2,
                places: ptr::null(),
            },
            hrtf: head.hrtf.handle,
            order: ORDER,
        };
        // SAFETY: as above.
        let handle = made(|made| unsafe {
            (audio.call.decode_create)(audio.context, &settings, &decode, made)
        })?;
        let release = audio.call.decode_release;
        let frames = settings.frames as usize;
        Ok(Self {
            head,
            effect,
            decode: Owned { handle, release },
            sound: Channels::new(frames),
            parts: Channels::new(frames),
            heard: Channels::new(frames),
        })
    }

    /// Makes a block of a sound what comes back of it. Nothing does without a source.
    pub fn apply(
        &mut self,
        frames: &mut [Frame],
        source: Option<&Source>,
        ear: &Stand,
        binaural: bool,
    ) {
        let Some(params) = source.and_then(Source::response) else {
            frames.fill(Frame::ZERO);
            return;
        };
        for (sound, frame) in self.sound.0[0].iter_mut().zip(frames.iter()) {
            *sound = (frame.left + frame.right) / 2.0;
        }
        let call = &self.head.audio.call;
        let (effect, decode) = (self.effect.handle, self.decode.handle);
        self.sound.lend(|sound| {
            self.parts.lend(|parts| {
                // SAFETY: both have as many frames and channels as the effect was made for. The source
                // stays until the block is done.
                unsafe { (call.reflection_apply)(effect, &params, sound, parts, ptr::null_mut()) }
            })
        });
        let params = DecodeParams {
            order: ORDER,
            hrtf: self.head.hrtf.handle,
            stand: *ear,
            binaural: binaural.into(),
        };
        self.parts.lend(|parts| {
            self.heard.lend(|heard| {
                // SAFETY: as above.
                unsafe { (call.decode_apply)(decode, &params, parts, heard) }
            })
        });
        let [left, right] = &self.heard.0;
        for (index, frame) in frames.iter_mut().enumerate() {
            *frame = Frame::new(left[index], right[index]);
        }
    }
}

/// The triangles of something, in the order of `Surface`s that they have.
#[derive(Clone, Default, Debug)]
pub struct Triangles {
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
    /// For each triangle, which of `surfaces`.
    pub surface_of: Vec<c_int>,
    pub surfaces: Vec<Surface>,
}

/// Something in a scene that can move.
struct Mover {
    instance: Owned,
    _scene: Owned,
}

/// The walls of a scene.
pub struct Walls {
    audio: &'static SteamAudio,
    movers: Vec<Mover>,
    scene: Owned,
}

fn transform((place, turn): (Vec3, Quat)) -> Transform {
    glam::Mat4::from_rotation_translation(turn, place)
        .transpose()
        .to_cols_array_2d()
}

impl Walls {
    /// What stands still, and what moves with where it is.
    pub fn new(
        audio: &'static SteamAudio,
        still: &Triangles,
        moving: &[(Triangles, (Vec3, Quat))],
    ) -> Result<Self, String> {
        let scene = Self::scene(audio, still)?;
        let mut movers = Vec::new();
        for (triangles, place) in moving {
            let own = Self::scene(audio, triangles)?;
            // SAFETY: what an instance shows has to be ready.
            unsafe { (audio.call.scene_commit)(own.handle) };
            let settings = InstanceSettings {
                scene: own.handle,
                transform: transform(*place),
            };
            // SAFETY: the settings are as in phonon.h.
            let handle = made(|made| unsafe {
                (audio.call.instance_create)(scene.handle, &settings, made)
            })?;
            let release = audio.call.instance_release;
            // SAFETY: both were just made.
            unsafe { (audio.call.instance_add)(handle, scene.handle) };
            movers.push(Mover {
                instance: Owned { handle, release },
                _scene: own,
            });
        }
        // SAFETY: nothing else uses it yet.
        unsafe { (audio.call.scene_commit)(scene.handle) };
        Ok(Self {
            audio,
            movers,
            scene,
        })
    }

    /// A scene of its own for some triangles, or an empty one without any.
    fn scene(audio: &'static SteamAudio, all: &Triangles) -> Result<Owned, String> {
        let settings = SceneSettings {
            kind: 0,
            callbacks: [ptr::null_mut(); 4],
            user: ptr::null_mut(),
            devices: [ptr::null_mut(); 2],
        };
        // SAFETY: the settings are as in phonon.h.
        let handle =
            made(|made| unsafe { (audio.call.scene_create)(audio.context, &settings, made) })?;
        let release = audio.call.scene_release;
        let scene = Owned { handle, release };
        if !all.triangles.is_empty() {
            let settings = MeshSettings {
                points: all.points.len() as c_int,
                triangles: all.triangles.len() as c_int,
                surfaces: all.surfaces.len() as c_int,
                point: all.points.as_ptr(),
                triangle: all.triangles.as_ptr(),
                surface_of: all.surface_of.as_ptr(),
                surface: all.surfaces.as_ptr(),
            };
            // SAFETY: as above. The library copies all of it.
            let handle =
                made(|made| unsafe { (audio.call.mesh_create)(scene.handle, &settings, made) })?;
            let mesh = Owned {
                handle,
                release: audio.call.mesh_release,
            };
            // SAFETY: both were just made. The scene keeps the mesh.
            unsafe { (audio.call.mesh_add)(mesh.handle, scene.handle) };
        }
        Ok(scene)
    }

    /// Moves what can move, in the same order. Not while sounds are followed.
    pub fn go_on(&mut self, places: &[(Vec3, Quat)]) {
        let call = &self.audio.call;
        for (mover, place) in self.movers.iter().zip(places) {
            // SAFETY: the instance is one of this scene.
            unsafe {
                (call.instance_move)(mover.instance.handle, self.scene.handle, transform(*place));
            }
        }
        // SAFETY: only this thread uses the scene.
        unsafe { (call.scene_commit)(self.scene.handle) };
    }
}

/// How carefully sounds are followed.
#[derive(Clone, Copy, Debug)]
pub struct Care {
    pub rate: u32,
    pub frames: usize,
    pub sources: usize,
    pub rays: usize,
    pub bounces: usize,
    /// The longest echo.
    pub seconds: f32,
    pub threads: usize,
}

/// Follows sounds from where they are to the ear.
pub struct Simulator {
    audio: &'static SteamAudio,
    care: Care,
    walls: Option<Walls>,
    handle: std::sync::Arc<Owned>,
}

// SAFETY: only for sources, which keep it until they are gone and do nothing with it.
unsafe impl Sync for Owned {}

/// A place that sounds come from.
pub struct Source {
    audio: &'static SteamAudio,
    source: Owned,
    _simulator: std::sync::Arc<Owned>,
}

impl Simulator {
    pub fn new(audio: &'static SteamAudio, care: Care) -> Result<Self, String> {
        let settings = SimulationSettings {
            flags: REFLECTIONS,
            scene: 0,
            reflections: CONVOLUTION,
            occlusion: 1,
            rays: care.rays as c_int,
            directions: 1024,
            seconds: care.seconds,
            order: ORDER,
            sources: care.sources as c_int,
            threads: care.threads as c_int,
            batch: 1,
            paths: 1,
            rate: care.rate as c_int,
            frames: care.frames as c_int,
            devices: [ptr::null_mut(); 3],
        };
        // SAFETY: the settings are as in phonon.h.
        let handle =
            made(|made| unsafe { (audio.call.simulator_create)(audio.context, &settings, made) })?;
        let release = audio.call.simulator_release;
        Ok(Self {
            audio,
            care,
            walls: None,
            handle: std::sync::Arc::new(Owned { handle, release }),
        })
    }

    pub fn set_walls(&mut self, walls: Walls) {
        // SAFETY: both are only used by this thread.
        unsafe { (self.audio.call.simulator_scene)(self.handle.handle, walls.scene.handle) };
        self.commit();
        // The ones before are needed until then.
        self.walls = Some(walls);
    }

    pub fn walls(&mut self) -> Option<&mut Walls> {
        self.walls.as_mut()
    }

    /// Makes changes of walls and sources count.
    pub fn commit(&self) {
        // SAFETY: nothing is followed at the moment.
        unsafe { (self.audio.call.simulator_commit)(self.handle.handle) };
    }

    pub fn source(&self) -> Result<Source, String> {
        let call = &self.audio.call;
        // SAFETY: its settings are only the flags.
        let handle =
            made(|made| unsafe { (call.source_create)(self.handle.handle, &REFLECTIONS, made) })?;
        Ok(Source {
            audio: self.audio,
            source: Owned {
                handle,
                release: call.source_release,
            },
            _simulator: self.handle.clone(),
        })
    }

    /// Its sound is followed from now on.
    pub fn add(&self, source: &Source) {
        // SAFETY: both are there.
        unsafe { (self.audio.call.source_add)(source.source.handle, self.handle.handle) };
    }

    /// Its sound is not followed any longer.
    pub fn remove(&self, source: &Source) {
        // SAFETY: both are there.
        unsafe { (self.audio.call.source_remove)(source.source.handle, self.handle.handle) };
    }

    pub fn put(&self, source: &Source, place: Vec3) {
        let none = ptr::null_mut;
        let inputs = SourceInputs {
            flags: REFLECTIONS,
            direct: 0,
            source: Stand::at(place),
            attenuation: AttenuationModel {
                kind: 0,
                nearest: 1.0,
                callback: none(),
                user: none(),
                dirty: 0,
            },
            air: AirModel {
                kind: 0,
                amounts: [0.0; 3],
                callback: none(),
                user: none(),
                dirty: 0,
            },
            directivity: Directivity {
                weight: 0.0,
                power: 0.0,
                callback: none(),
                user: none(),
            },
            occlusion: 0,
            radius: 1.0,
            samples: 1,
            times: [1.0; 3],
            transition: 1.0,
            overlap: 0.25,
            baked: 0,
            baked_kind: [0; 2],
            baked_place: [0.0; 4],
            probes: none(),
            visible: [0.0; 3],
            path_order: 0,
            checks: 0,
            finds: 0,
            walls: 1,
            deviation: none(),
        };
        // SAFETY: the inputs are as in phonon.h.
        unsafe {
            (self.audio.call.source_inputs)(source.source.handle, REFLECTIONS, &inputs);
        }
    }

    /// Follows all sources to the ear. Takes a while.
    pub fn run(&self, ear: &Stand) {
        let inputs = SharedInputs {
            ear: *ear,
            rays: self.care.rays as c_int,
            bounces: self.care.bounces as c_int,
            seconds: self.care.seconds,
            order: ORDER,
            nearest: 1.0,
            callback: ptr::null_mut(),
            user: ptr::null_mut(),
        };
        let call = &self.audio.call;
        // SAFETY: there are walls, and only this thread uses the simulator.
        unsafe {
            (call.simulator_inputs)(self.handle.handle, REFLECTIONS, &inputs);
            if self.walls.is_some() {
                (call.simulator_run)(self.handle.handle);
            }
        }
    }
}

// SAFETY: the library lets one thread follow a source while another asks for the last result.
unsafe impl Sync for Source {}

impl Source {
    /// How it comes back from everywhere, once it was followed.
    fn response(&self) -> Option<ReflectionParams> {
        // SAFETY: they are only numbers and pointers, which can all be zero.
        let mut outputs: Outputs = unsafe { std::mem::zeroed() };
        // SAFETY: the outputs are as in phonon.h.
        unsafe {
            (self.audio.call.source_outputs)(self.source.handle, REFLECTIONS, &mut outputs);
        }
        let mut params = outputs.reflections;
        params.kind = CONVOLUTION;
        params.channels = PARTS as c_int;
        (!params.response.is_null()).then_some(params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_as_long_as_those_of_the_library() {
        // As a C compiler says for phonon.h of 4.8.1.
        let sizes = [
            (size_of::<ContextSettings>(), 40),
            (size_of::<Stand>(), 48),
            (size_of::<AudioBuffer>(), 16),
            (size_of::<HrtfSettings>(), 40),
            (size_of::<BinauralParams>(), 40),
            (size_of::<DecodeSettings>(), 32),
            (size_of::<DecodeParams>(), 72),
            (size_of::<ReflectionParams>(), 72),
            (size_of::<SceneSettings>(), 64),
            (size_of::<Surface>(), 28),
            (size_of::<MeshSettings>(), 48),
            (size_of::<InstanceSettings>(), 72),
            (size_of::<SimulationSettings>(), 80),
            (size_of::<SourceInputs>(), 264),
            (size_of::<SharedInputs>(), 88),
            (size_of::<Outputs>(), 216),
        ];
        for (index, (own, theirs)) in sizes.into_iter().enumerate() {
            assert_eq!(own, theirs, "number {index}");
        }
        assert_eq!(std::mem::offset_of!(SourceInputs, probes), 216);
        assert_eq!(std::mem::offset_of!(Outputs, paths), 120);
        assert_eq!(VERSION, 0x40801);
    }
}
