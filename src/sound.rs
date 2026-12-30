//! Playing sounds, louder the closer the camera is to them.
//!
//! In every frame, `Speakers` is told what should be heard, and starts, changes and stops sounds to
//! match. Opening the sound device and reading files happens on other threads, so that no frame
//! waits for it.

use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, SystemTime},
};

use glam::Vec3;
use kira::{
    AudioManager, AudioManagerSettings, Decibels, DefaultBackend, Easing, Panning, StartTime,
    Tween,
    backend::Backend,
    sound::{
        PlaybackState, Region,
        static_sound::{StaticSoundData, StaticSoundHandle},
    },
    track::MainTrackBuilder,
};
use serde::{Deserialize, Serialize};

use crate::camera::Camera;

/// The files that can be played.
pub const ENDINGS: &[&str] = &["wav", "ogg"];
/// How many sounds can play at once.
const MOST: usize = 256;
/// Sudden changes would click.
const SMOOTH: Tween = Tween {
    start_time: StartTime::Immediate,
    duration: Duration::from_millis(30),
    easing: Easing::Linear,
};

/// The sound of an object in a scene.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub file: PathBuf,
    /// From 0 to 1, as loud as the file.
    pub volume: f32,
    /// How far away it can still be heard, in meters.
    pub reach: f32,
    pub repeats: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            volume: 1.0,
            reach: 20.0,
            repeats: true,
        }
    }
}

/// Something that should be heard now.
#[derive(Clone, Copy, Debug)]
pub struct Heard<'a> {
    /// A sound starts when its number is new, and stops when it is no longer there.
    pub number: u64,
    pub file: &'a Path,
    pub volume: f32,
    /// Infinite for a sound that is equally loud everywhere.
    pub reach: f32,
    pub repeats: bool,
    pub place: Vec3,
}

impl Heard<'_> {
    fn is_out_of_reach(&self, camera: &Camera) -> bool {
        self.place.distance(camera.position) >= self.reach
    }

    /// How loud it is, and how far to the right, from -1 to 1.
    fn from(&self, camera: &Camera) -> (f32, f32) {
        if self.reach.is_infinite() {
            return (self.volume.max(0.0), 0.0);
        }
        let way = self.place - camera.position;
        let distance = way.length();
        let left = (1.0 - distance / self.reach.max(1e-3)).max(0.0);
        // Next to the ear it doesn't jump from side to side, and one ear never hears nothing.
        let side = way.dot(camera.sides()[0]) / distance.max(1.0) * 0.8;
        // `Panning` makes the nearer side louder than the file, which would distort. This way the
        // other side is quieter instead.
        let most = (1.0 + side.abs()).sqrt();
        (self.volume.max(0.0) * left * left / most, side)
    }
}

/// Reads a whole file. A minute in stereo takes about 20 MB of memory.
pub fn read(path: &Path) -> Result<StaticSoundData, String> {
    let failed = |error: &dyn Display| format!("Could not read {}: {error}", path.display());
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    if !ENDINGS.contains(&ending.to_lowercase().as_str()) {
        return Err(failed(&"only .wav and .ogg files can be played"));
    }
    let sound = StaticSoundData::from_file(path).map_err(|error| failed(&error))?;
    if sound.num_frames() == 0 {
        return Err(failed(&"it is empty"));
    }
    Ok(sound)
}

enum Device<B: Backend> {
    /// Until the first sound.
    Closed,
    Opening(JoinHandle<Result<AudioManager<B>, String>>),
    Open(Box<AudioManager<B>>),
    Missing,
}

enum File {
    Reading(JoinHandle<Result<StaticSoundData, String>>),
    Known(Box<StaticSoundData>),
    Broken,
}

enum Voice {
    Playing(StaticSoundHandle, (f32, f32)),
    /// It came to its end, or can't be played.
    Over,
}

pub struct Speakers<B: Backend = DefaultBackend> {
    device: Device<B>,
    /// With when each was changed, to notice when it is exported again.
    files: HashMap<PathBuf, (Option<SystemTime>, File)>,
    voices: HashMap<u64, Voice>,
    paused: bool,
    said: HashSet<String>,
    problems: Vec<String>,
}

impl<B: Backend> Default for Speakers<B> {
    fn default() -> Self {
        Self {
            device: Device::Closed,
            files: HashMap::new(),
            voices: HashMap::new(),
            paused: false,
            said: HashSet::new(),
            problems: Vec::new(),
        }
    }
}

impl<B> Speakers<B>
where
    B: Backend<Settings: Default, Error: Display> + Send + 'static,
{
    /// Makes what is heard match `sounds`, as heard from the camera. Returns what went wrong, and
    /// each problem only once.
    pub fn update(&mut self, camera: &Camera, sounds: &[Heard], paused: bool) -> Vec<String> {
        if sounds.is_empty() && self.voices.is_empty() {
            return Vec::new();
        }
        self.voices.retain(|number, voice| {
            let stays = sounds.iter().any(|sound| sound.number == *number);
            if let (false, Voice::Playing(handle, _)) = (stays, voice) {
                handle.stop(SMOOTH);
            }
            stays
        });
        if paused != self.paused {
            self.paused = paused;
            for voice in self.voices.values_mut() {
                match voice {
                    Voice::Playing(handle, _) if paused => handle.pause(SMOOTH),
                    Voice::Playing(handle, _) => handle.resume(SMOOTH),
                    Voice::Over => {}
                }
            }
        }
        for sound in sounds {
            let now = sound.from(camera);
            match self.voices.get_mut(&sound.number) {
                Some(Voice::Over) => {}
                Some(voice) => voice.change(now),
                // What starts during a pause would be heard. What repeats out of reach can wait, and
                // leaves its place to others.
                None if !paused && !(sound.repeats && sound.is_out_of_reach(camera)) => {
                    self.start(sound, now)
                }
                None => {}
            }
        }
        std::mem::take(&mut self.problems)
    }

    /// Starts a sound, if the device is open and the file is read. Otherwise the next frame tries
    /// it again.
    fn start(&mut self, sound: &Heard, (volume, side): (f32, f32)) {
        self.open();
        // Also while the device is opening, so that both take their time together.
        if matches!(self.device, Device::Missing) {
            return;
        }
        let data = match self.file(sound.file) {
            File::Known(data) => data
                .volume(decibels(volume))
                .panning(Panning(side))
                .loop_region(sound.repeats.then_some(Region::from(..))),
            File::Reading(_) => return,
            File::Broken => {
                self.voices.insert(sound.number, Voice::Over);
                return;
            }
        };
        let Device::Open(device) = &mut self.device else {
            return;
        };
        let voice = match device.play(data) {
            Ok(handle) => Voice::Playing(handle, (volume, side)),
            Err(_) => {
                self.say(format!("Only {MOST} sounds can play at once."));
                // One that repeats gets its turn when another ends.
                if sound.repeats {
                    return;
                }
                Voice::Over
            }
        };
        self.voices.insert(sound.number, voice);
    }

    fn open(&mut self) {
        self.device = match std::mem::replace(&mut self.device, Device::Missing) {
            Device::Closed => Device::Opening(std::thread::spawn(|| {
                AudioManager::new(AudioManagerSettings {
                    main_track_builder: MainTrackBuilder::new().sound_capacity(MOST),
                    ..Default::default()
                })
                .map_err(|error: B::Error| error.to_string())
            })),
            Device::Opening(thread) if thread.is_finished() => {
                match thread.join().unwrap_or(Err("it stopped working".into())) {
                    Ok(device) => Device::Open(device.into()),
                    Err(error) => {
                        let error = error.trim_end_matches('.');
                        self.say(format!(
                            "There is no sound, because no sound device could be opened: {error}. \
                             After connecting one, start again."
                        ));
                        Device::Missing
                    }
                }
            }
            same => same,
        };
    }

    /// The file as far as it is read by now.
    fn file(&mut self, path: &Path) -> &File {
        let changed = path.metadata().and_then(|data| data.modified()).ok();
        let known = self.files.remove(path).filter(|(time, _)| *time == changed);
        let file = match known {
            None => {
                let path = path.to_path_buf();
                File::Reading(std::thread::spawn(move || read(&path)))
            }
            Some((_, File::Reading(thread))) if thread.is_finished() => {
                let result = thread.join().unwrap_or_else(|_| {
                    let name = path.display();
                    Err(format!("Could not read {name}: it is broken"))
                });
                match result {
                    Ok(data) => File::Known(data.into()),
                    Err(error) => {
                        self.say(error);
                        File::Broken
                    }
                }
            }
            Some((_, file)) => file,
        };
        let entry = self.files.entry(path.into());
        &entry.insert_entry((changed, file)).into_mut().1
    }

    fn say(&mut self, problem: String) {
        if self.said.insert(problem.clone()) {
            self.problems.push(problem);
        }
    }
}

impl Voice {
    fn change(&mut self, now: (f32, f32)) {
        let Self::Playing(handle, before) = self else {
            return;
        };
        if handle.state() == PlaybackState::Stopped {
            *self = Self::Over;
        } else if now != *before {
            *before = now;
            handle.set_volume(decibels(now.0), SMOOTH);
            handle.set_panning(Panning(now.1), SMOOTH);
        }
    }
}

fn decibels(volume: f32) -> Decibels {
    Decibels((20.0 * volume.log10()).max(Decibels::SILENCE.0))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use kira::backend::Renderer;

    const RATE: u32 = 48_000;

    /// A sound device that keeps what it is given.
    #[derive(Default)]
    struct Recorder(Option<Renderer>);

    impl Backend for Recorder {
        type Settings = ();
        type Error = String;

        fn setup((): (), _: usize) -> Result<(Self, u32), String> {
            Ok((Self::default(), RATE))
        }

        fn start(&mut self, renderer: Renderer) -> Result<(), String> {
            self.0 = Some(renderer);
            Ok(())
        }
    }

    /// A computer without a sound device.
    struct Nothing;

    impl Backend for Nothing {
        type Settings = ();
        type Error = String;

        fn setup((): (), _: usize) -> Result<(Self, u32), String> {
            Err("none".into())
        }

        fn start(&mut self, _: Renderer) -> Result<(), String> {
            Ok(())
        }
    }

    /// Writes a tone of 480 Hz, half as loud as possible, and returns where. In 16 bits and mono.
    pub fn write_tone(name: &str, seconds: f32) -> PathBuf {
        let path = std::env::temp_dir().join(format!("maximus-{}-{name}", std::process::id()));
        let count = (seconds * RATE as f32) as u32;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + count * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend(RATE.to_le_bytes());
        bytes.extend((RATE * 2).to_le_bytes());
        bytes.extend(b"\x02\0\x10\0data");
        bytes.extend((count * 2).to_le_bytes());
        for index in 0..count {
            let angle = index as f32 / 100.0 * std::f32::consts::TAU;
            bytes.extend(((angle.sin() * 16_384.0) as i16).to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn at(file: &Path, x: f32) -> Heard<'_> {
        Heard {
            number: 1,
            file,
            volume: 1.0,
            reach: 20.0,
            repeats: true,
            place: Vec3::new(x, 0.0, 0.0),
        }
    }

    /// Looks along -z, so x is to the right.
    fn camera() -> Camera {
        Camera::new(Vec3::ZERO, Vec3::NEG_Z)
    }

    impl Speakers<Recorder> {
        /// Tells it the same until the device and the files are there.
        fn settle(&mut self, sounds: &[Heard]) {
            for _ in 0..2000 {
                assert_eq!(self.update(&camera(), sounds, false), [""; 0]);
                if sounds.iter().all(|s| self.voices.contains_key(&s.number)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("it never started");
        }

        /// Plays a tenth of a second, and returns how loud each side was at the end of it.
        fn listen(&mut self) -> [f32; 2] {
            let Device::Open(device) = &mut self.device else {
                panic!("the device is not open")
            };
            let renderer = device.backend_mut().0.as_mut().unwrap();
            let mut out = vec![0.0; RATE as usize / 5];
            for part in out.chunks_mut(960) {
                renderer.on_start_processing();
                renderer.process(part, 2);
            }
            let end = &out[out.len() / 2..];
            [0, 1].map(|side| {
                let one = end.iter().skip(side).step_by(2);
                one.fold(0.0, |most, value| value.abs().max(most))
            })
        }
    }

    #[test]
    fn the_sounds_that_come_with_maximus_can_be_played() {
        for (file, frames) in [
            // Exactly two seconds, so that it repeats without a gap.
            ("scenes/hum.ogg", 96_000),
            ("examples/assets/shot.ogg", 10_560),
            ("examples/assets/bang.ogg", 38_400),
        ] {
            assert_eq!(read(Path::new(file)).unwrap().num_frames(), frames);
        }
    }

    #[test]
    fn it_gets_louder_as_the_camera_comes_near() {
        let file = write_tone("near.wav", 1.0);
        let mut speakers = Speakers::<Recorder>::default();
        let ahead = |far: f32| Heard {
            place: Vec3::new(0.0, 0.0, -far),
            ..at(&file, 0.0)
        };
        assert!(speakers.update(&camera(), &[ahead(20.0)], false).is_empty());
        assert!(
            matches!(speakers.device, Device::Closed),
            "it is out of reach"
        );
        speakers.settle(&[ahead(19.0)]);
        // It is half as loud as possible at the ear, and out of reach it is silent.
        for (far, loud) in [(20.0, 0.0), (15.0, 0.031), (10.0, 0.125), (0.0, 0.5)] {
            speakers.update(&camera(), &[ahead(far)], false);
            let [left, right] = speakers.listen();
            assert!((left - loud).abs() < 0.003, "{far} m: {left}, not {loud}");
            assert!((left - right).abs() < 1e-3);
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn it_comes_from_the_side_where_it_is() {
        let file = write_tone("side.wav", 1.0);
        let mut speakers = Speakers::<Recorder>::default();
        speakers.settle(&[at(&file, 5.0)]);
        let [left, right] = speakers.listen();
        assert!(right > 2.0 * left && left > 0.0, "{left} {right}");
        // As loud as straight ahead, and no louder.
        assert!((right - 0.5 * 0.75 * 0.75).abs() < 0.003, "{right}");
        speakers.update(&camera(), &[at(&file, -5.0)], false);
        let [left, right] = speakers.listen();
        assert!(left > 2.0 * right && right > 0.0, "{left} {right}");
        let everywhere = Heard {
            reach: f32::INFINITY,
            ..at(&file, 900.0)
        };
        speakers.update(&camera(), &[everywhere], false);
        let [left, right] = speakers.listen();
        assert!((left - 0.5).abs() < 0.003 && (left - right).abs() < 1e-3);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn it_pauses_goes_on_and_stops() {
        let file = write_tone("pause.wav", 0.05);
        let mut speakers = Speakers::<Recorder>::default();
        let sounds = [at(&file, 0.0)];
        speakers.settle(&sounds);
        assert!(speakers.listen()[0] > 0.4, "it repeats");
        speakers.update(&camera(), &sounds, true);
        speakers.listen();
        assert_eq!(speakers.listen(), [0.0; 2]);
        speakers.update(&camera(), &sounds, false);
        assert!(speakers.listen()[0] > 0.4);
        speakers.update(&camera(), &[], false);
        speakers.listen();
        assert_eq!(speakers.listen(), [0.0; 2]);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn it_plays_once_until_it_has_a_new_number() {
        let file = write_tone("once.wav", 0.08);
        let mut speakers = Speakers::<Recorder>::default();
        let mut sound = Heard {
            repeats: false,
            ..at(&file, 0.0)
        };
        speakers.settle(&[sound]);
        assert!(speakers.listen()[0] > 0.4);
        for _ in 0..3 {
            speakers.update(&camera(), &[sound], false);
            assert_eq!(speakers.listen(), [0.0; 2]);
        }
        sound.number = 2;
        speakers.settle(&[sound]);
        assert!(speakers.listen()[0] > 0.4);
        std::fs::remove_file(file).unwrap();
    }

    /// Everything that is said within a while.
    fn said<B>(speakers: &mut Speakers<B>, sounds: &[Heard]) -> Vec<String>
    where
        B: Backend<Settings: Default, Error: Display> + Send + 'static,
    {
        let mut said = Vec::new();
        for _ in 0..100 {
            said.extend(speakers.update(&camera(), sounds, false));
            std::thread::sleep(Duration::from_millis(2));
        }
        said
    }

    #[test]
    fn what_is_missing_is_said_once() {
        let nowhere = Path::new("nowhere.ogg");
        let said_without_device = said(&mut Speakers::<Nothing>::default(), &[at(nowhere, 0.0)]);
        assert_eq!(said_without_device.len(), 1, "{said_without_device:?}");
        assert!(said_without_device[0].contains("no sound device"));

        let broken = write_tone("broken.ogg", 0.1);
        let sounds = [
            at(nowhere, 0.0),
            Heard {
                number: 2,
                ..at(&broken, 0.0)
            },
            Heard {
                number: 3,
                ..at(Path::new("song.mp3"), 0.0)
            },
        ];
        let mut found = said(&mut Speakers::<Recorder>::default(), &sounds);
        found.sort();
        assert!(found.iter().any(|text| text.contains("nowhere.ogg")));
        assert!(found.iter().any(|text| text.contains("only .wav and .ogg")));
        std::fs::remove_file(broken).unwrap();
    }
}
