//! Gives sounds to the sound device.
//!
//! In every frame, `Speakers` is told what should be heard and how, and starts, changes and stops
//! sounds to match. Opening the sound device and reading files happens on other threads, so that no
//! frame waits for it. hearing.rs works out what it is told.

use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

use glam::Vec3;
use kira::{
    AudioManager, AudioManagerSettings, Capacities, Decibels, DefaultBackend, Easing, Mix, Panning,
    PlaybackRate, StartTime, Tween,
    backend::Backend,
    effect::{
        filter::{FilterBuilder, FilterHandle, FilterMode},
        reverb::{ReverbBuilder, ReverbHandle},
    },
    sound::{
        FromFileError, PlaybackState, Region,
        static_sound::{StaticSoundData, StaticSoundHandle},
        streaming::{Decoder, StreamingSoundData, StreamingSoundHandle},
    },
    track::{MainTrackBuilder, SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle},
};

use crate::{
    breaking_sounds,
    bus::{Board, Bus, Ear, Meter, Number},
    cues::Values,
    document::Document,
    made::{self, AGAIN, MadeHandle},
    mixer::{MASTER, MOST_GROUPS, Mixer, decibels as in_decibels},
    music_player::{MusicEngine, MusicLive, Place},
    packed,
    physics::Physics,
    sound_files::SoundFile,
    sound_walls::{self, Reflections, Spot},
    sounds::{CLEAR, Echo, SOUND_FILES, SoundAsset, is_sound},
    space::{Back, Ears, Space, Together, Way},
    steam_audio::{Head, Reflected, Stand, SteamAudio, steam_audio},
    synth_player::{Clip, Clips, Plan, SynthEngine, SynthLive},
};

/// How many sounds can play at once.
pub const MOST: usize = 256;
/// Sudden changes would click.
const SMOOTH: Tween = Tween {
    start_time: StartTime::Immediate,
    duration: Duration::from_millis(30),
    easing: Easing::Linear,
};
/// For a place that sounds different.
const SLOW: Tween = Tween {
    duration: Duration::from_millis(300),
    ..SMOOTH
};
/// How many parts of a sound its picture shows.
const PEAKS: usize = 512;
/// How long a file stays in memory after it was needed last.
const KEPT: Duration = Duration::from_secs(120);

/// Something that should be heard now.
#[derive(Clone, Copy, Debug)]
pub struct Heard<'a> {
    /// A sound starts when its number is new, and stops when it is no longer there.
    pub number: u64,
    pub file: &'a Path,
    /// It is computed, instead of coming from a file.
    pub made: Option<Made<'a>>,
    /// It is read while it plays.
    pub streams: bool,
    pub repeats: bool,
    /// The group of the Mixer that it is in.
    pub group: u32,
    /// Where it starts, in seconds.
    pub from: f32,
    /// Where music goes on.
    pub music: Option<Place>,
    /// 1 is as loud as the file.
    pub volume: f32,
    /// 2 is twice as fast.
    pub pitch: f32,
    pub paused: bool,
    /// Where it is. Without this, it is as it is in the file.
    pub place: Option<Placed>,
    /// The lowest and the highest tone that are left by the sound itself, in hertz.
    pub cut: [f32; 2],
}

/// A synth or music.
#[derive(Clone, Copy)]
pub struct Made<'a> {
    pub asset: &'a Arc<SoundAsset>,
    /// For the files that it uses.
    pub document: &'a Document,
    /// What was said to its parameters.
    pub values: &'a Values,
}

impl std::fmt::Debug for Made<'_> {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        to.write_str(&self.asset.name)
    }
}

impl<'a> Made<'a> {
    /// The sounds that it uses, each with its file.
    fn files(self) -> impl Iterator<Item = (u32, &'a Path)> {
        let sounds = self.asset.inside();
        sounds.filter_map(|id| Some((id, self.document.sound(id)?.file.as_path())))
    }
}

/// What sounds come back from, except for one object.
#[derive(Clone, Copy)]
pub struct Solid<'a> {
    pub physics: &'a Physics,
    pub without: Option<usize>,
}

/// Nothing is cut off.
pub const WHOLE: [f32; 2] = [0.0, CLEAR];

/// How a sound comes from where it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placed {
    /// In the world.
    pub place: Vec3,
    /// From the camera: to the right, up and back.
    pub way: Vec3,
    /// How much that matters, from 0 to 1.
    pub sided: f32,
    /// What is left of it on the straight way. It is a part of `Heard::volume`.
    pub reach: f32,
    /// It comes from all around, as with headphones.
    pub binaural: bool,
    /// How loud it comes back from walls, where 1 is as in reality.
    pub reflected: f32,
    /// From -1 for the left side to 1 for the right one.
    pub side: f32,
    /// The highest tone that is left, in hertz.
    pub clear_to: f32,
    /// How much of it goes to the echo, from 0 to 1.
    pub echo: f32,
}

impl Placed {
    /// As it is in the file.
    const NOWHERE: Self = Self {
        place: Vec3::ZERO,
        way: Vec3::NEG_Z,
        sided: 0.0,
        reach: 1.0,
        binaural: false,
        reflected: 0.0,
        side: 0.0,
        clear_to: CLEAR,
        echo: 0.0,
    };

    /// If it is binaural, and if it comes back from walls. Both need an effect from its start on.
    fn needs(&self) -> [bool; 2] {
        [self.binaural, self.reflected > 0.0]
    }
}

/// Opens a file to play it while it is read. Only its start is read here.
pub fn open(path: &Path) -> Result<StreamingSoundData<FromFileError>, String> {
    let failed = |error: &dyn Display| format!("Could not read {}: {error}", path.display());
    if !is_sound(path) {
        let (_, endings) = SOUND_FILES;
        let known = endings.join(", .");
        return Err(failed(&format!("only .{known} files can be played")));
    }
    let sound =
        StreamingSoundData::from_decoder(SoundFile::open(path).map_err(|error| failed(&error))?);
    if sound.num_frames() == 0 {
        return Err(failed(&"it is empty"));
    }
    Ok(sound)
}

/// Reads a whole file. A minute in stereo takes about 20 MB of memory.
fn read(path: &Path) -> Result<StaticSoundData, String> {
    if let Some(sound) = breaking_sounds::computed(path) {
        return Ok(sound);
    }
    open(path)?;
    let source = packed::open(path).map_err(FromFileError::from);
    source
        .and_then(StaticSoundData::from_media_source)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))
}

/// What the editor shows of a file.
#[derive(Clone, PartialEq, Debug)]
pub struct Facts {
    /// In seconds.
    pub length: f32,
    /// How loud each part of it is, from 0 to 1.
    pub peaks: Vec<f32>,
}

impl Facts {
    pub fn read(path: &Path) -> Result<Self, String> {
        // Piece by piece, because a long one would fill the memory.
        let length = open(path)?.duration().as_secs_f32();
        let failed = |error| format!("Could not read {}: {error}", path.display());
        let mut file = SoundFile::open(path).map_err(failed)?;
        let all = file.num_frames();
        // Very short ones have fewer frames than the picture has parts.
        let mut peaks = vec![0f32; PEAKS.min(all)];
        let mut at = 0;
        while let Some(frames) = file.next().map_err(failed)? {
            for frame in frames {
                let part = (at * peaks.len() / all).min(peaks.len() - 1);
                let loud = frame.left.abs().max(frame.right.abs()).min(1.0);
                peaks[part] = peaks[part].max(loud);
                at += 1;
            }
        }
        Ok(Self { length, peaks })
    }
}

enum Device<B: Backend> {
    /// Until the first sound.
    Closed,
    Opening(JoinHandle<Result<Open<B>, String>>),
    Open(Box<Open<B>>),
    Missing,
}

struct Open<B: Backend> {
    manager: AudioManager<B>,
    /// All sounds of the place give a part of themselves to this.
    echo: SendTrackHandle,
    room: ReverbHandle,
    /// What the groups should do. The one with everything has the first slot.
    board: Arc<Board>,
    /// The other groups, each after the one that it is in.
    buses: Vec<BusTrack>,
    /// How many were made.
    made: u64,
    /// For sounds that come from all around and back from walls, or why there is nothing for them.
    around: Result<Around, String>,
}

/// What Steam Audio needs for all sounds together.
struct Around {
    /// For each of `Space::LENGTHS`.
    heads: [Arc<Head>; 2],
    ears: Arc<Ears>,
    rate: u32,
    audio: &'static SteamAudio,
    /// From the first scene on where sounds come back from walls, with what those go through that have no
    /// effect of their own.
    reflections: Option<(Reflections, SendTrackHandle)>,
    /// A scene plays, so there are walls.
    is_solid: bool,
}

impl Around {
    fn new(rate: u32) -> Result<Self, String> {
        let audio = steam_audio()?;
        let [short, long] = Space::LENGTHS;
        Ok(Self {
            heads: [
                Head::new(audio, rate, short)?,
                Head::new(audio, rate, long)?,
            ],
            ears: Arc::default(),
            rate,
            audio,
            reflections: None,
            is_solid: false,
        })
    }
}

/// How a sound comes from all around and back from walls.
struct Spaced {
    way: Arc<Way>,
    spot: Option<Arc<Spot>>,
    /// How much of it comes back together with others, if it does.
    shared: Option<f32>,
    /// For which rate of the sound device it was made.
    rate: u32,
}

/// A group of the Mixer, which its sounds go through.
struct BusTrack {
    id: u32,
    inside: u32,
    /// A new one for every track. Those that play in an old one move.
    number: u64,
    /// The number of the track that it is in, or 0.
    parent: u64,
    slot: usize,
    echo: f32,
    track: TrackHandle,
}

impl<B: Backend<Settings: Default, Error: Display>> Open<B> {
    fn new(board: Arc<Board>) -> Result<Self, String> {
        let settings = AudioManagerSettings {
            capacities: Capacities {
                sub_track_capacity: MOST + MOST_GROUPS,
                ..Capacities::default()
            },
            main_track_builder: MainTrackBuilder::new()
                .sound_capacity(1)
                .with_effect(Bus::new(board.clone(), 0)),
            ..AudioManagerSettings::default()
        };
        let mut manager =
            AudioManager::new(settings).map_err(|error: B::Error| error.to_string())?;
        let mut echo = SendTrackBuilder::new().volume(Decibels::SILENCE);
        let room = echo.add_effect(ReverbBuilder::new().mix(Mix::WET));
        let echo = manager.add_send_track(echo);
        // Its first effect was told.
        let around = Around::new(board.rate.get() as u32);
        Ok(Self {
            manager,
            echo: echo.map_err(|error| error.to_string())?,
            room,
            board,
            buses: Vec::new(),
            made: 0,
            around,
        })
    }

    fn bus(&self, id: u32) -> Option<&BusTrack> {
        self.buses.iter().find(|bus| bus.id == id)
    }

    /// Makes the groups what the Mixer says. `more` is what scripts do to their volume.
    fn follow(&mut self, mixer: &Mixer, more: &HashMap<u32, f32>) {
        let mut old = std::mem::take(&mut self.buses);
        // Those that are gone free their slots first.
        old.retain(|bus| mixer.group(bus.id).is_some());
        for (group, _) in mixer.order() {
            if group.id == MASTER {
                continue;
            }
            let parent = self.bus(group.inside).map_or(0, |bus| bus.number);
            let known = old.iter().position(|bus| bus.id == group.id);
            let known = known.map(|place| old.swap_remove(place));
            let slot = known.as_ref().map(|bus| bus.slot);
            if let Some(bus) =
                known.filter(|bus| bus.inside == group.inside && bus.parent == parent)
            {
                self.buses.push(bus);
                continue;
            }
            let is_free =
                |slot: &usize| !old.iter().chain(&self.buses).any(|bus| bus.slot == *slot);
            let Some(slot) = slot.or_else(|| (1..MOST_GROUPS).find(is_free)) else {
                continue;
            };
            self.board.clear(slot);
            let track = TrackBuilder::new()
                .sound_capacity(1)
                .sub_track_capacity(MOST + MOST_GROUPS)
                .persist_until_sounds_finish(true)
                .with_effect(Bus::new(self.board.clone(), slot))
                .with_send(&self.echo, Decibels::SILENCE);
            let inside = self.buses.iter_mut().find(|bus| bus.id == group.inside);
            let track = match inside {
                Some(bus) => bus.track.add_sub_track(track),
                None => self.manager.add_sub_track(track),
            };
            let Ok(track) = track else { continue };
            self.made += 1;
            self.buses.push(BusTrack {
                id: group.id,
                inside: group.inside,
                number: self.made,
                parent,
                slot,
                echo: 0.0,
                track,
            });
        }
        let slot_of = |buses: &[BusTrack], id: u32| match id {
            MASTER => Some(0),
            id => buses.iter().find(|bus| bus.id == id).map(|bus| bus.slot),
        };
        for group in &mixer.groups {
            let Some(slot) = slot_of(&self.buses, group.id) else {
                continue;
            };
            let way = group.make_way.group.and_then(|id| slot_of(&self.buses, id));
            let more = more.get(&group.id).copied().unwrap_or(1.0);
            self.board.tell(slot, group, more, way);
        }
        for index in 0..self.buses.len() {
            // It leaves the group here, so the ones around it change it only this way.
            let around = self.gain(self.buses[index].inside);
            let bus = &mut self.buses[index];
            let echo = mixer.group(bus.id).map(|group| group.effects.echo);
            let echo = echo.filter(|echo| echo.on);
            let echo = echo.map_or(0.0, |echo| echo.at * around);
            if has_changed(echo, bus.echo) {
                bus.echo = echo;
                // It is one of its sends.
                let _ = bus.track.set_send(&self.echo, decibels(echo), SMOOTH);
            }
        }
    }

    /// Makes the effect that puts a sound where it is. `needs` is that of `Placed::needs`. With `has_room`,
    /// it comes back from walls in its own way, and otherwise together with others, as from the ear. `left`
    /// is what its groups leave of it.
    fn space(
        &mut self,
        sound: &Heard,
        needs: [bool; 2],
        has_room: bool,
        left: f32,
    ) -> Result<(Space, Spaced), String> {
        let around = self.around.as_mut().map_err(|error| error.clone())?;
        let [is_binaural, is_reflected] = needs;
        let [short, long] = &around.heads;
        let reflections = around.reflections.as_ref();
        let reflections = reflections.filter(|_| is_reflected && around.is_solid);
        let reflected = sound.place.map_or(0.0, |place| place.reflected);
        let shared = reflections.filter(|_| !has_room).map(|_| reflected * left);
        let back = reflections.filter(|_| has_room).map(|(reflections, _)| {
            let effect = reflections.effect().map(Ok);
            Ok::<_, String>(Back {
                spot: Arc::default(),
                common: reflections.common(),
                effect: effect
                    .unwrap_or_else(|| Reflected::new(long.clone(), sound_walls::SECONDS))?,
                binaural: is_binaural,
                number: sound.number,
            })
        });
        let back = back.transpose()?;
        let way = Arc::<Way>::default();
        way.follow(&sound.place.unwrap_or(Placed::NOWHERE));
        let spot = back.as_ref().map(|back| back.spot.clone());
        let head = is_binaural.then(|| short.clone());
        let space = Space::new(way.clone(), around.ears.clone(), head, back)?;
        let spaced = Spaced {
            way,
            spot,
            shared,
            rate: around.rate,
        };
        Ok((space, spaced))
    }

    /// How much all groups around a sound leave of it, without their filters. The one with everything
    /// isn't counted, because the echo goes through it too.
    fn gain(&self, group: u32) -> f32 {
        let mut all = 1.0;
        let mut next = self.bus(group);
        while let Some(bus) = next {
            all *= self.board.gain(bus.slot);
            next = self.bus(bus.inside);
        }
        all
    }
}

enum File {
    Reading(JoinHandle<Result<StaticSoundData, String>>),
    Known(Box<StaticSoundData>),
    Broken,
}

enum Handle {
    Whole(StaticSoundHandle),
    Streamed(StreamingSoundHandle<FromFileError>),
    Synth(MadeHandle<SynthEngine>),
    Music(MadeHandle<MusicEngine>),
}

macro_rules! each {
    ($handle:expr, $sound:ident => $act:expr) => {
        match $handle {
            Handle::Whole($sound) => $act,
            Handle::Streamed($sound) => $act,
            Handle::Synth($sound) => $act,
            Handle::Music($sound) => $act,
        }
    };
}

/// What the groups leave of a sound changes a little all the time, which nobody hears in the echo.
fn has_changed(now: f32, heard: f32) -> bool {
    (now - heard).abs() > 0.02 * heard
}

/// What a sound goes through.
struct Through {
    /// Lets go of it when the sound is over.
    track: TrackHandle,
    /// If it is somewhere, or has a cut.
    filter: Option<FilterHandle>,
    low_cut: Option<FilterHandle>,
    space: Option<Spaced>,
    /// How loud it is before its group.
    loud: Arc<Number>,
}

/// What is known about a sound that is computed, to change it while it plays.
struct Maker {
    /// As it was when it was made last.
    asset: Arc<SoundAsset>,
    live: Live,
}

enum Live {
    Synth(Plan),
    Music(Arc<MusicLive>),
}

struct Playing {
    handle: Handle,
    maker: Option<Maker>,
    way: Through,
    /// The number of the group that it goes to, or 0.
    bus: u64,
    /// What `Placed::needs` said at its start.
    needs: [bool; 2],
    /// As it was told last.
    now: Now,
}

/// What can change while a sound plays.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Now {
    volume: f32,
    pitch: f32,
    repeats: bool,
    paused: bool,
    place: Placed,
    clear_to: f32,
    low: f32,
}

enum Voice {
    /// A streamed one, until its file is open.
    Opening(JoinHandle<Result<StreamingSoundData<FromFileError>, String>>),
    Playing(Box<Playing>),
    /// It came to its end, or can't be played.
    Over,
}

/// What still comes back from walls after the sound itself is over.
struct Ringing {
    since: Instant,
    until: Instant,
    way: Arc<Way>,
    /// It makes room for another.
    fades: bool,
    _track: TrackHandle,
}

impl Ringing {
    fn after(voice: Voice) -> Option<Self> {
        let Voice::Playing(playing) = voice else {
            return None;
        };
        let space = playing.way.space.filter(|space| space.spot.is_some())?;
        let since = Instant::now();
        Some(Self {
            since,
            until: since + Duration::from_secs_f32(sound_walls::SECONDS),
            way: space.way,
            fades: false,
            _track: playing.way.track,
        })
    }

    fn fade(&mut self) {
        self.way.reflected.set(0.0);
        self.fades = true;
        self.until = self.until.min(Instant::now() + Duration::from_millis(100));
    }
}

pub struct Speakers<B: Backend = DefaultBackend> {
    device: Device<B>,
    /// With when each was changed, to notice when it is exported again.
    files: HashMap<PathBuf, (Option<SystemTime>, File)>,
    /// When each was needed last.
    used: HashMap<PathBuf, Instant>,
    voices: HashMap<u64, Voice>,
    ringing: Vec<Ringing>,
    /// Sounds come back from walls, so those have to be known before one starts.
    has_walls: bool,
    echo: Echo,
    board: Arc<Board>,
    mixer: Arc<Mixer>,
    /// What scripts do to the volume of groups.
    more: HashMap<u32, f32>,
    said: HashSet<String>,
    problems: Vec<String>,
}

impl<B: Backend> Default for Speakers<B> {
    fn default() -> Self {
        Self {
            device: Device::Closed,
            files: HashMap::new(),
            used: HashMap::new(),
            voices: HashMap::new(),
            ringing: Vec::new(),
            has_walls: false,
            echo: Echo::NONE,
            board: Arc::default(),
            mixer: Arc::default(),
            more: HashMap::new(),
            said: HashSet::new(),
            problems: Vec::new(),
        }
    }
}

impl Way {
    fn follow(&self, placed: &Placed) {
        for (own, side) in self.side.iter().zip(placed.way.to_array()) {
            own.set(side);
        }
        self.sided.set(placed.sided);
        self.reach.set(placed.reach);
        self.clear_to.set(placed.clear_to);
        // At the end of its reach nothing of it is heard, so nothing may come back either.
        let reflected = placed.reflected * (placed.reach * 10.0).min(1.0);
        self.reflected.set(reflected);
    }
}

impl Heard<'_> {
    fn needs(&self) -> [bool; 2] {
        self.place.map_or([false; 2], |place| place.needs())
    }

    /// `left` is what the groups leave of it. The echo is beside them, so it gets quieter here.
    /// With `is_spaced`, `Space` does what depends on the place.
    fn now(&self, left: f32, is_spaced: bool) -> Now {
        let mut place = self.place.unwrap_or(Placed::NOWHERE);
        place.echo *= left;
        let mut volume = self.volume.max(0.0);
        let clear_to = match is_spaced {
            true => {
                volume /= place.reach.max(1e-4);
                place.side = 0.0;
                self.cut[1]
            }
            false => place.clear_to.min(self.cut[1]),
        };
        // `Panning` makes the nearer side louder than the file, which would distort. This way the
        // other side is quieter instead.
        let most = (1.0 + place.side.abs()).sqrt();
        Now {
            volume: volume / most,
            pitch: self.pitch,
            repeats: self.repeats,
            paused: self.paused,
            place,
            clear_to,
            low: self.cut[0],
        }
    }
}

impl<B> Speakers<B>
where
    B: Backend<Settings: Default, Error: Display> + Send + 'static,
{
    /// Makes what is heard match `sounds`, in a place with this echo. Returns what went wrong, and
    /// each problem only once.
    pub fn update(&mut self, sounds: &[Heard], echo: Echo) -> Vec<String> {
        if sounds.is_empty()
            && self.voices.is_empty()
            && self.files.is_empty()
            && self.ringing.is_empty()
        {
            return Vec::new();
        }
        let now = Instant::now();
        let whole = sounds
            .iter()
            .filter(|sound| !sound.streams && sound.made.is_none());
        let inside = sounds.iter().filter_map(|sound| sound.made);
        let inside = inside.flat_map(|made| made.files().map(|(_, file)| file));
        for file in whole.map(|sound| sound.file).chain(inside) {
            match self.used.get_mut(file) {
                Some(used) => *used = now,
                None => drop(self.used.insert(file.into(), now)),
            }
        }
        (self.used).retain(|_, used| now.duration_since(*used) < KEPT);
        let used = &self.used;
        self.files.retain(|path, _| used.contains_key(path));
        let wanted: HashSet<u64> = sounds.iter().map(|sound| sound.number).collect();
        let gone = self.voices.extract_if(|number, _| !wanted.contains(number));
        for (_, mut voice) in gone {
            if let Voice::Playing(playing) = &mut voice {
                each!(&mut playing.handle, sound => sound.stop(SMOOTH));
            }
            self.ringing.extend(Ringing::after(voice));
        }
        self.ringing.retain(|ringing| now < ringing.until);
        if let Device::Open(device) = &mut self.device {
            device.follow(&self.mixer, &self.more);
        }
        let rate = self.board.rate.get() as u32;
        for sound in sounds {
            self.follow_maker(sound);
            let (left, bus) = self.left(sound.group);
            let echo = match &self.device {
                Device::Open(device) => Some(&device.echo),
                _ => None,
            };
            let all = self.device.together();
            match self.voices.get_mut(&sound.number) {
                Some(Voice::Over) => {}
                Some(Voice::Playing(playing)) => {
                    if let Some(problem) = playing.change(sound, left, echo, all) {
                        self.voices.insert(sound.number, Voice::Over);
                        self.say(problem);
                    } else if playing.has_ended() && sound.made.is_some() && sound.repeats {
                        self.voices.remove(&sound.number);
                        self.start(&Heard {
                            from: AGAIN,
                            music: None,
                            ..*sound
                        });
                    } else if playing.has_ended() {
                        let voice = self.voices.insert(sound.number, Voice::Over);
                        self.ringing.extend(voice.and_then(Ringing::after));
                    } else if (playing.bus != bus
                        || playing.needs != sound.needs()
                        || playing.rate_is_not(rate))
                        && !sound.paused
                    {
                        // A sound can't go to another group or get another effect, so it starts there where it is.
                        let from = each!(&playing.handle, sound => sound.position()) as f32;
                        each!(&mut playing.handle, sound => sound.stop(SMOOTH));
                        let music = match playing.maker.as_ref().map(|maker| &maker.live) {
                            Some(Live::Music(live)) => Some(live.place()),
                            _ => None,
                        };
                        self.voices.remove(&sound.number);
                        self.start(&Heard {
                            from,
                            music,
                            ..*sound
                        });
                    }
                }
                // What starts during a pause would be heard for a moment.
                Some(Voice::Opening(_)) | None if !sound.paused => self.start(sound),
                Some(Voice::Opening(_)) | None => {}
            }
        }
        self.set_echo(echo);
        std::mem::take(&mut self.problems)
    }

    /// Says where the ears are, and what sounds come back from. Call before `update`, and also before there is
    /// a sound that does, because finding out how takes a moment.
    pub fn surround(&mut self, sounds: &[Heard], ear: Stand, solid: Option<Solid>) {
        self.has_walls = solid.is_some();
        if solid.is_some() {
            self.open();
        }
        let Device::Open(device) = &mut self.device else {
            return;
        };
        let Ok(around) = &mut device.around else {
            return;
        };
        let rate = device.board.rate.get() as u32;
        if around.rate != rate
            && let Ok(new) = Around::new(rate)
        {
            // Somebody put on headphones, for example. What plays starts again with it.
            *around = new;
        }
        around.ears.set(&ear);
        let was_solid = std::mem::replace(&mut around.is_solid, solid.is_some());
        let Some(Solid { physics, without }) = solid else {
            if was_solid {
                self.ringing.iter_mut().for_each(Ringing::fade);
            }
            return;
        };
        if around.reflections.is_none() {
            let head = &around.heads[1];
            let reflections = Reflections::new(around.audio, head.clone(), rate);
            let all = Reflected::new(head.clone(), sound_walls::SECONDS).map(|effect| {
                let all = Together::new(effect, reflections.common(), around.ears.clone());
                SendTrackBuilder::new().with_effect(all)
            });
            let track = all
                .ok()
                .and_then(|all| device.manager.add_send_track(all).ok());
            around.reflections = track.map(|track| (reflections, track));
        }
        let Some((reflections, _)) = &mut around.reflections else {
            return;
        };
        if !was_solid {
            reflections.forget();
        }
        let spot = |sound: &Heard| match self.voices.get(&sound.number)? {
            Voice::Playing(playing) => {
                let spot = playing.way.space.as_ref()?.spot.clone()?;
                Some((spot, sound.place?.place))
            }
            _ => None,
        };
        reflections.follow(
            physics,
            without,
            ear,
            sounds.iter().filter_map(spot).collect(),
        );
    }

    /// What the groups should do from the next frame on.
    pub fn mix(&mut self, mixer: &Arc<Mixer>, more: HashMap<u32, f32>) {
        self.mixer.clone_from(mixer);
        self.more = more;
        // The meters fall also when nothing plays.
        if let (true, Device::Open(device)) = (self.voices.is_empty(), &mut self.device) {
            device.follow(&self.mixer, &self.more);
        }
    }

    /// How loud a group is.
    pub fn meter(&self, group: u32) -> Meter {
        let Device::Open(device) = &self.device else {
            return Meter::SILENT;
        };
        let slot = match group {
            MASTER => Some(0),
            id => device.bus(id).map(|bus| bus.slot),
        };
        slot.map_or(Meter::SILENT, |slot| self.board.meter(slot))
    }

    /// How loud a sound is after its groups, in decibels.
    pub fn loud(&self, number: u64, group: u32) -> Option<f32> {
        match self.voices.get(&number)? {
            Voice::Playing(playing) => Some(in_decibels(
                playing.way.loud.get() * self.left(group).0 * self.board.gain(0),
            )),
            _ => None,
        }
    }

    /// What the groups around a sound leave of it, and the number of the track for its group.
    fn left(&self, group: u32) -> (f32, u64) {
        match &self.device {
            Device::Open(device) => {
                let bus = device.bus(group).map_or(0, |bus| bus.number);
                (device.gain(group), bus)
            }
            _ => (1.0, 0),
        }
    }

    /// True once a sound came to its end, or can't be played.
    pub fn is_over(&self, number: u64) -> bool {
        matches!(self.voices.get(&number), Some(Voice::Over))
    }

    /// How far a sound is, in seconds.
    pub fn position(&self, number: u64) -> Option<f32> {
        match self.voices.get(&number)? {
            Voice::Playing(playing) => {
                Some(each!(&playing.handle, sound => sound.position()) as f32)
            }
            _ => None,
        }
    }

    pub fn rate(&self) -> f32 {
        self.board.rate.get().max(1.0)
    }

    /// Where the music is, if this is some.
    pub fn music(&self, number: u64) -> Option<Place> {
        self.music_live(number).map(|live| live.place())
    }

    pub fn music_live(&self, number: u64) -> Option<&MusicLive> {
        match &self.maker(number)?.live {
            Live::Music(live) => Some(live),
            Live::Synth(_) => None,
        }
    }

    pub fn synth(&self, number: u64) -> Option<&SynthLive> {
        match &self.maker(number)?.live {
            Live::Synth(plan) => Some(&plan.live),
            Live::Music(_) => None,
        }
    }

    fn maker(&self, number: u64) -> Option<&Maker> {
        match self.voices.get(&number)? {
            Voice::Playing(playing) => playing.maker.as_ref(),
            _ => None,
        }
    }

    /// The files that a synth or music uses, once all of them are read. Those that can't be are left out.
    fn clips(&mut self, made: Made) -> Option<Clips> {
        let mut clips = Clips::new();
        let mut is_ready = true;
        for (id, file) in made.files() {
            match self.file(file) {
                File::Known(data) => {
                    let clip = Clip {
                        frames: data.frames.clone(),
                        rate: data.sample_rate,
                    };
                    clips.insert(id, clip);
                }
                File::Reading(_) => is_ready = false,
                File::Broken => {}
            }
        }
        is_ready.then_some(clips)
    }

    /// Tells a sound that is computed what changed.
    fn follow_maker(&mut self, sound: &Heard) {
        let Some(made) = sound.made else { return };
        let Some(Voice::Playing(playing)) = self.voices.get(&sound.number) else {
            return;
        };
        let Some(maker) = &playing.maker else { return };
        let is_same = match (&maker.live, &made.asset.cue) {
            _ if Arc::ptr_eq(&maker.asset, made.asset) => true,
            (Live::Synth(plan), Some(cue)) => plan.fits(cue),
            _ => maker.asset.music == made.asset.music,
        };
        // Until its files are read, it plays as it was.
        let clips = (!is_same).then(|| self.clips(made)).flatten();
        let Some(Voice::Playing(playing)) = self.voices.get_mut(&sound.number) else {
            return;
        };
        let Some(maker) = &mut playing.maker else {
            return;
        };
        if is_same {
            // Only numbers changed, and the next look at it is short again.
            maker.asset = made.asset.clone();
        }
        if let Some(clips) = clips {
            let rate = self.board.rate.get().max(1.0);
            match (&playing.handle, &made.asset.cue, &made.asset.music) {
                (Handle::Synth(handle), Some(cue), _) => {
                    let (plan, engine) =
                        Plan::new(cue, made.values, &clips, rate, sound.number, 0.0);
                    maker.live = Live::Synth(plan);
                    handle.change(engine);
                }
                (Handle::Music(handle), _, Some(music)) => {
                    let (live, engine) = MusicEngine::new(music, made.values, &clips, 0.0, None);
                    maker.live = Live::Music(live);
                    handle.change(engine);
                }
                _ => {}
            }
            maker.asset = made.asset.clone();
        }
        match (&maker.live, &made.asset.cue, &made.asset.music) {
            (Live::Synth(plan), Some(cue), _) => plan.tell(cue, made.values),
            (Live::Music(live), _, Some(music)) => live.tell(music, made.values),
            _ => {}
        }
    }

    fn set_echo(&mut self, echo: Echo) {
        let Device::Open(device) = &mut self.device else {
            return;
        };
        if echo == self.echo {
            return;
        }
        self.echo = echo;
        device.echo.set_volume(decibels(echo.amount), SLOW);
        if echo.amount > 0.0 {
            // At 1 it would never end.
            let feedback = 0.6 + 0.36 * f64::from(echo.size);
            device.room.set_feedback(feedback, SLOW);
            device.room.set_damping(f64::from(echo.softness), SLOW);
        }
    }

    /// Starts a sound, if the device is open and the file is read. Otherwise the next frame tries
    /// it again.
    fn start(&mut self, sound: &Heard) {
        // Before its file is opened, which would be for nothing.
        let playing = self.voices.values();
        let playing = playing.filter(|voice| matches!(voice, Voice::Playing(_)));
        if playing.count() >= MOST {
            self.have_no_room(sound);
            return;
        }
        self.open();
        // Also while the device is opening, so that both take their time together.
        if matches!(self.device, Device::Missing) {
            self.voices.insert(sound.number, Voice::Over);
            return;
        }
        enum Ready {
            Whole(StaticSoundData),
            Streamed(StreamingSoundData<FromFileError>),
            Made(Clips),
        }
        let is_open = match &self.device {
            // It can be open only since this moment.
            Device::Open(device) => match &device.around {
                Ok(around) if self.has_walls && sound.needs()[1] => around.is_solid,
                _ => true,
            },
            _ => false,
        };
        let ready = if let Some(made) = sound.made {
            match self.clips(made) {
                Some(clips) if is_open => Ready::Made(clips),
                _ => return,
            }
        } else if sound.streams {
            let voice = self.voices.remove(&sound.number);
            let thread = match voice {
                Some(Voice::Opening(thread)) => thread,
                _ => {
                    let path = sound.file.to_path_buf();
                    std::thread::spawn(move || open(&path))
                }
            };
            if !thread.is_finished() || !is_open {
                self.voices.insert(sound.number, Voice::Opening(thread));
                return;
            }
            match joined(thread, sound.file) {
                Ok(data) => Ready::Streamed(data),
                Err(error) => {
                    self.say(error);
                    self.voices.insert(sound.number, Voice::Over);
                    return;
                }
            }
        } else {
            match self.file(sound.file) {
                File::Known(data) if is_open => Ready::Whole((**data).clone()),
                File::Known(_) | File::Reading(_) => return,
                File::Broken => {
                    self.voices.insert(sound.number, Voice::Over);
                    return;
                }
            }
        };
        let Device::Open(device) = &mut self.device else {
            return;
        };
        let length = match &ready {
            Ready::Whole(data) => data.duration(),
            Ready::Streamed(data) => data.duration(),
            // It knows itself when it is over.
            Ready::Made(_) => Duration::MAX,
        };
        let length = length.as_secs_f64();
        let mut from = f64::from(sound.from);
        if sound.repeats && length > 0.0 {
            from %= length;
        } else if from >= length {
            self.voices.insert(sound.number, Voice::Over);
            return;
        }
        // It is new to its group, which may be new too.
        device.follow(&self.mixer, &self.more);
        let needs = sound.needs();
        let playing = self.voices.values().filter(|voice| match voice {
            Voice::Playing(playing) => playing.way.has_spot(),
            _ => false,
        });
        let mut has_room = true;
        if needs[1] {
            let rings = self.ringing.iter().filter(|ringing| !ringing.fades);
            has_room = playing.count() + rings.count() < sound_walls::MOST;
            // The oldest is hardly heard any more. What repeats needs its own echo for much longer.
            let mut rings = self.ringing.iter_mut().filter(|ringing| !ringing.fades);
            if !has_room
                && let Some(oldest) = rings.next()
                && (sound.repeats || oldest.since.elapsed() > Duration::from_millis(500))
            {
                oldest.fade();
                has_room = true;
            }
        }
        let left = device.gain(sound.group);
        let space = match needs
            .contains(&true)
            .then(|| device.space(sound, needs, has_room, left))
        {
            Some(Ok(space)) => Some(space),
            Some(Err(problem)) => {
                // It still comes from its side.
                let problem = format!(
                    "Binaural sound and Reflections need Steam Audio, which can't be used: {problem}. \
                     Releases of Maximus come with it. If you build it yourself, run \
                     ./get-steam-audio.sh and start it again."
                );
                if self.said.insert(problem.clone()) {
                    self.problems.push(problem);
                }
                None
            }
            None => None,
        };
        let now = sound.now(left, space.is_some());
        macro_rules! set {
            ($data:expr) => {
                $data
                    .start_position(from)
                    .volume(decibels(now.volume))
                    .panning(Panning(now.place.side))
                    .playback_rate(PlaybackRate(now.pitch.into()))
                    .loop_region(now.repeats.then_some(Region::from(..)))
            };
        }
        let mut track = TrackBuilder::new()
            .sound_capacity(1)
            .sub_track_capacity(1)
            .persist_until_sounds_finish(true)
            .with_send(&device.echo, decibels(now.place.echo));
        if let Some((_, space)) = &space
            && let Some(shared) = space.shared
            && let Ok(around) = &device.around
            && let Some((_, all)) = &around.reflections
        {
            track = track.with_send(all, decibels(shared));
        }
        let [low, high] = sound.cut;
        // A cut has both, so that each can be changed while it plays.
        let filter = (sound.place.is_some() || high < CLEAR || low > 0.0)
            .then(|| track.add_effect(FilterBuilder::new().cutoff(f64::from(now.clear_to))));
        let low_cut = (low > 0.0).then(|| {
            let filter = FilterBuilder::new().mode(FilterMode::HighPass);
            track.add_effect(filter.cutoff(f64::from(low)))
        });
        let space = space.map(|(effect, space)| {
            track.add_effect(effect);
            space
        });
        let loud = Arc::new(Number::default());
        track.add_effect(Ear {
            loud: loud.clone(),
            known: 0.0,
        });
        let bus = device.buses.iter_mut().find(|bus| bus.id == sound.group);
        let (number, track) = match bus {
            Some(bus) => (bus.number, bus.track.add_sub_track(track)),
            None => (0, device.manager.add_sub_track(track)),
        };
        let rate = self.board.rate.get().max(1.0);
        let playing = track.ok().and_then(|mut track| {
            let mut maker = None;
            let handle = match ready {
                Ready::Made(clips) => {
                    let Made { asset, values, .. } = sound.made?;
                    let (from, side) = (sound.from, now.place.side);
                    let (live, handle) = if let Some(music) = &asset.music {
                        let (live, engine) =
                            MusicEngine::new(music, values, &clips, from, sound.music);
                        let data = made::Made::new(engine, from, now.volume, now.pitch, side);
                        (Live::Music(live), Handle::Music(track.play(data).ok()?))
                    } else {
                        let cue = asset.cue.as_ref()?;
                        let (plan, engine) =
                            Plan::new(cue, values, &clips, rate, sound.number, from);
                        let data = made::Made::new(engine, from, now.volume, now.pitch, side);
                        (Live::Synth(plan), Handle::Synth(track.play(data).ok()?))
                    };
                    maker = Some(Maker {
                        asset: asset.clone(),
                        live,
                    });
                    handle
                }
                Ready::Whole(data) => Handle::Whole(track.play(set!(data)).ok()?),
                Ready::Streamed(data) => Handle::Streamed(track.play(set!(data)).ok()?),
            };
            let way = Through {
                track,
                filter,
                low_cut,
                space,
                loud,
            };
            Some(Playing {
                handle,
                maker,
                way,
                bus: number,
                needs,
                now,
            })
        });
        match playing {
            Some(playing) => {
                let voice = Voice::Playing(playing.into());
                self.voices.insert(sound.number, voice);
            }
            None => self.have_no_room(sound),
        }
    }

    fn have_no_room(&mut self, sound: &Heard) {
        self.say(format!("Only {MOST} sounds can play at once."));
        // One that repeats gets its turn when another ends.
        if !sound.repeats {
            self.voices.insert(sound.number, Voice::Over);
        }
    }

    /// Looks for a sound device again, if there was none.
    pub fn try_again(&mut self) {
        if matches!(self.device, Device::Missing) {
            self.device = Device::Closed;
            self.said.clear();
        }
    }

    fn open(&mut self) {
        self.device = match std::mem::replace(&mut self.device, Device::Missing) {
            Device::Closed => {
                let board = self.board.clone();
                Device::Opening(std::thread::spawn(|| Open::new(board)))
            }
            Device::Opening(thread) if thread.is_finished() => {
                match thread.join().unwrap_or(Err("it stopped working".into())) {
                    Ok(device) => Device::Open(device.into()),
                    Err(error) => {
                        let error = error.trim_end_matches('.');
                        self.say(format!(
                            "There is no sound, because no sound device could be opened: {error}. \
                             After connecting one, press Play again."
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
        let changed = packed::changed(path);
        let known = self.files.remove(path).filter(|(time, _)| *time == changed);
        let file = match known {
            None => {
                let path = path.to_path_buf();
                File::Reading(std::thread::spawn(move || read(&path)))
            }
            Some((_, File::Reading(thread))) if thread.is_finished() => {
                match joined(thread, path) {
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

/// What a thread made of a file. A broken file can stop it.
fn joined<T>(thread: JoinHandle<Result<T, String>>, path: &Path) -> Result<T, String> {
    let broken = |_| Err(format!("Could not read {}: it is broken", path.display()));
    thread.join().unwrap_or_else(broken)
}

impl Through {
    fn has_spot(&self) -> bool {
        self.space
            .as_ref()
            .is_some_and(|space| space.spot.is_some())
    }
}

impl<B: Backend> Device<B> {
    /// What sounds go through that come back together.
    fn together(&self) -> Option<&SendTrackHandle> {
        match self {
            Self::Open(device) => {
                let reflections = device.around.as_ref().ok()?.reflections.as_ref();
                reflections.map(|(_, all)| all)
            }
            _ => None,
        }
    }
}

impl Playing {
    /// If its effect was made for another sound device.
    fn rate_is_not(&self, rate: u32) -> bool {
        let space = self.way.space.as_ref();
        space.is_some_and(|space| space.rate != rate)
    }

    fn has_ended(&self) -> bool {
        each!(&self.handle, sound => sound.state()) == PlaybackState::Stopped
    }

    /// Returns what went wrong since the last time.
    fn change(
        &mut self,
        sound: &Heard,
        left: f32,
        echo: Option<&SendTrackHandle>,
        all: Option<&SendTrackHandle>,
    ) -> Option<String> {
        let mut now = sound.now(left, self.way.space.is_some());
        if let Some(space) = &mut self.way.space {
            let placed = sound.place.unwrap_or(Placed::NOWHERE);
            space.way.follow(&placed);
            if let (Some(shared), Some(all)) = (&mut space.shared, all)
                && has_changed(placed.reflected * left, *shared)
            {
                *shared = placed.reflected * left;
                let _ = self.way.track.set_send(all, decibels(*shared), SMOOTH);
            }
        }
        // What the groups leave of it changes a little all the time.
        let heard = self.now.place.echo;
        if !has_changed(now.place.echo, heard) {
            now.place.echo = heard;
        }
        if let Some(echo) = echo.filter(|_| now.place.echo != heard) {
            // It is one of its sends.
            let to = decibels(now.place.echo);
            let _ = self.way.track.set_send(echo, to, SMOOTH);
        }
        let before = std::mem::replace(&mut self.now, now);
        each!(&mut self.handle, sound => {
            if now.volume != before.volume {
                sound.set_volume(decibels(now.volume), SMOOTH);
            }
            if now.pitch != before.pitch {
                sound.set_playback_rate(PlaybackRate(now.pitch.into()), SMOOTH);
            }
            if now.place.side != before.place.side {
                sound.set_panning(Panning(now.place.side), SMOOTH);
            }
            if now.repeats != before.repeats {
                sound.set_loop_region(now.repeats.then_some(Region::from(..)));
            }
            match (before.paused, now.paused) {
                (false, true) => sound.pause(SMOOTH),
                (true, false) => sound.resume(SMOOTH),
                _ => {}
            }
        });
        if let Some(filter) = &mut self.way.low_cut
            && now.low != before.low
        {
            filter.set_cutoff(f64::from(now.low), SMOOTH);
        }
        if let Some(filter) = &mut self.way.filter
            && now.clear_to != before.clear_to
        {
            filter.set_cutoff(f64::from(now.clear_to), SMOOTH);
        }
        match &mut self.handle {
            Handle::Streamed(sound) => sound.pop_error().map(|error| error.to_string()),
            _ => None,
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

    fn at(file: &Path, side: f32) -> Heard<'_> {
        Heard {
            number: 1,
            file,
            made: None,
            streams: false,
            repeats: true,
            group: MASTER,
            from: 0.0,
            music: None,
            volume: 1.0,
            pitch: 1.0,
            paused: false,
            place: Some(Placed {
                side,
                echo: 1.0,
                ..Placed::NOWHERE
            }),
            cut: WHOLE,
        }
    }

    impl Speakers<Recorder> {
        /// Tells it the same until the device and the files are there.
        fn settle(&mut self, sounds: &[Heard], echo: Echo) {
            for _ in 0..2000 {
                assert_eq!(self.update(sounds, echo), [""; 0]);
                let plays = |sound: &Heard| {
                    matches!(self.voices.get(&sound.number), Some(Voice::Playing(_)))
                };
                if sounds.iter().all(plays) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("it never started");
        }

        /// Plays a tenth of a second, and then returns another.
        fn hear(&mut self) -> Vec<f32> {
            let Device::Open(device) = &mut self.device else {
                panic!("the device is not open")
            };
            let renderer = device.manager.backend_mut().0.as_mut().unwrap();
            let mut out = vec![0.0; RATE as usize * 2 / 5];
            for part in out.chunks_mut(960) {
                renderer.on_start_processing();
                renderer.process(part, 2);
            }
            out.split_off(out.len() / 2)
        }

        /// How loud each side is after a tenth of a second.
        fn listen(&mut self) -> [f32; 2] {
            let end = self.hear();
            [0, 1].map(|side| {
                let one = end.iter().skip(side).step_by(2);
                one.fold(0.0, |most, value| value.abs().max(most))
            })
        }
    }

    /// How often a wave goes up through the middle in a tenth of a second.
    fn waves(sound: &[f32]) -> usize {
        let left: Vec<_> = sound.iter().step_by(2).collect();
        let ups = left
            .windows(2)
            .filter(|pair| *pair[0] <= 0.0 && *pair[1] > 0.0);
        ups.count()
    }

    #[test]
    fn it_comes_from_the_side_where_it_is() {
        let file = write_tone("side.wav", 1.0);
        let mut speakers = Speakers::<Recorder>::default();
        speakers.settle(&[at(&file, 0.0)], Echo::NONE);
        let [left, right] = speakers.listen();
        assert!(
            (left - 0.5).abs() < 0.01 && (left - right).abs() < 1e-3,
            "{left} {right}"
        );
        speakers.update(&[at(&file, 0.8)], Echo::NONE);
        let [left, right] = speakers.listen();
        assert!(right > 2.0 * left && left > 0.0, "{left} {right}");
        // As loud as straight ahead, and no louder.
        assert!((right - 0.5).abs() < 0.01, "{right}");
        speakers.update(&[at(&file, -0.8)], Echo::NONE);
        let [left, right] = speakers.listen();
        assert!(left > 2.0 * right && right > 0.0, "{left} {right}");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn volume_pitch_and_dullness_change_while_it_plays() {
        let file = write_tone("change.wav", 1.0);
        for streams in [false, true] {
            let mut speakers = Speakers::<Recorder>::default();
            let mut sound = Heard {
                streams,
                ..at(&file, 0.0)
            };
            speakers.settle(&[sound], Echo::NONE);
            // This asks for a streamed one much faster than real speakers, and it has gaps until it
            // is read, so it gets some time.
            let wait_for = |speakers: &mut Speakers<Recorder>, loud: f32| {
                let is_right = (0..100).any(|_| {
                    std::thread::sleep(Duration::from_millis(if streams { 20 } else { 0 }));
                    (speakers.listen()[0] - loud).abs() < 0.01
                });
                assert!(is_right, "never {loud}, streams: {streams}");
            };
            wait_for(&mut speakers, 0.5);
            sound.volume = 0.5;
            speakers.update(&[sound], Echo::NONE);
            wait_for(&mut speakers, 0.25);
            sound.pitch = 2.0;
            speakers.update(&[sound], Echo::NONE);
            if !streams {
                let count = waves(&speakers.hear());
                assert!((95..=97).contains(&count), "{count}");
            }
            sound.place = Some(Placed {
                clear_to: 100.0,
                ..Placed::NOWHERE
            });
            speakers.update(&[sound], Echo::NONE);
            let [left, _] = speakers.listen();
            assert!(left < 0.05, "{left}");
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn low_and_high_tones_are_cut_also_without_a_place() {
        let file = write_tone("cut.wav", 1.0);
        for cut in [[8000.0, CLEAR], [20.0, 60.0]] {
            let mut speakers = Speakers::<Recorder>::default();
            let mut sound = Heard {
                place: None,
                cut,
                ..at(&file, 0.0)
            };
            speakers.settle(&[sound], Echo::NONE);
            let [left, _] = speakers.listen();
            assert!(left < 0.05, "{left}");
            // Both are changed while it plays.
            for (cut, loud) in [([20.0, CLEAR], 0.5), ([20.0, 60.0], 0.0)] {
                sound.cut = cut;
                speakers.update(&[sound], Echo::NONE);
                let [left, _] = speakers.listen();
                assert!((left - loud).abs() < 0.05, "{left}");
            }
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_place_echoes_after_a_sound_is_over() {
        let file = write_tone("echo.wav", 0.15);
        let mut left = [0.0; 2];
        for (left, echo) in left.iter_mut().zip([Echo::NONE, Echo::PLACES[3].1]) {
            let mut speakers = Speakers::<Recorder>::default();
            let sound = Heard {
                repeats: false,
                ..at(&file, 0.0)
            };
            speakers.settle(&[sound], echo);
            speakers.hear();
            speakers.update(&[sound], echo);
            *left = speakers.listen()[0];
        }
        assert!(left[0] < 1e-4 && left[1] > 0.01, "{left:?}");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn it_pauses_goes_on_and_stops() {
        let file = write_tone("pause.wav", 0.05);
        let mut speakers = Speakers::<Recorder>::default();
        let mut sound = at(&file, 0.0);
        speakers.settle(&[sound], Echo::NONE);
        assert!(speakers.listen()[0] > 0.4, "it repeats");
        sound.paused = true;
        speakers.update(&[sound], Echo::NONE);
        speakers.listen();
        assert_eq!(speakers.listen(), [0.0; 2]);
        sound.paused = false;
        speakers.update(&[sound], Echo::NONE);
        assert!(speakers.listen()[0] > 0.4);
        speakers.update(&[], Echo::NONE);
        speakers.listen();
        assert_eq!(speakers.listen(), [0.0; 2]);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn it_plays_once_until_it_has_a_new_number() {
        let file = write_tone("once.wav", 0.15);
        let mut speakers = Speakers::<Recorder>::default();
        let mut sound = Heard {
            repeats: false,
            place: None,
            cut: WHOLE,
            ..at(&file, 0.0)
        };
        speakers.settle(&[sound], Echo::NONE);
        assert!(speakers.listen()[0] > 0.4);
        for _ in 0..3 {
            speakers.update(&[sound], Echo::NONE);
            assert_eq!(speakers.listen(), [0.0; 2]);
        }
        speakers.update(&[sound], Echo::NONE);
        assert!(speakers.is_over(1));
        sound.number = 2;
        speakers.settle(&[sound], Echo::NONE);
        assert!(speakers.listen()[0] > 0.4);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn groups_change_what_is_in_them() {
        let file = write_tone("group.wav", 1.0);
        let mut mixer = Mixer::starter();
        let steps = mixer.add("Steps", 4).unwrap();
        let mut speakers = Speakers::<Recorder>::default();
        let sound = Heard {
            group: steps,
            place: None,
            cut: WHOLE,
            ..at(&file, 0.0)
        };
        speakers.mix(&mixer.clone().into(), HashMap::new());
        speakers.settle(&[sound], Echo::NONE);
        let half = |value: f32, wanted: f32| {
            assert!((value - wanted).abs() < 0.02, "{value} {wanted}");
        };
        half(speakers.listen()[0], 0.5);
        half(crate::mixer::gain(speakers.meter(steps).left), 0.5);
        // It counts for what is in the groups inside, and with what scripts say.
        mixer.group_mut(4).unwrap().volume = -6.0;
        speakers.mix(&mixer.clone().into(), HashMap::from([(steps, 0.5)]));
        speakers.update(&[sound], Echo::NONE);
        half(speakers.listen()[0], 0.125);
        half(crate::mixer::gain(speakers.loud(1, steps).unwrap()), 0.125);
        // Other groups hear nothing of it.
        assert!(speakers.meter(1).left < -80.0);
        // Out of the quiet group, without starting again.
        let mut moved = mixer.group(steps).unwrap().clone();
        moved.inside = MASTER;
        mixer.change(moved).unwrap();
        speakers.mix(&mixer.clone().into(), HashMap::new());
        let before = speakers.position(1).unwrap();
        speakers.settle(&[sound], Echo::NONE);
        speakers.update(&[sound], Echo::NONE);
        half(speakers.listen()[0], 0.5);
        assert!(speakers.position(1).unwrap() > before);
        // A group that is gone leaves its sounds to all others.
        mixer.groups.retain(|group| group.id != steps);
        speakers.mix(&mixer.clone().into(), HashMap::new());
        speakers.update(&[sound], Echo::NONE);
        speakers.update(&[sound], Echo::NONE);
        half(speakers.listen()[0], 0.5);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_group_that_moves_in_a_pause_stays_silent_until_it_ends() {
        let file = write_tone("moved.wav", 1.0);
        let mut mixer = Mixer::starter();
        let mut speakers = Speakers::<Recorder>::default();
        let mut sound = Heard {
            group: 4,
            ..at(&file, 0.0)
        };
        speakers.mix(&mixer.clone().into(), HashMap::new());
        speakers.settle(&[sound], Echo::NONE);
        sound.paused = true;
        speakers.update(&[sound], Echo::NONE);
        speakers.listen();
        let mut moved = mixer.group(4).unwrap().clone();
        moved.inside = 3;
        mixer.change(moved).unwrap();
        speakers.mix(&mixer.clone().into(), HashMap::new());
        for _ in 0..3 {
            speakers.update(&[sound], Echo::NONE);
            assert_eq!(speakers.listen(), [0.0; 2]);
        }
        sound.paused = false;
        speakers.settle(&[sound], Echo::NONE);
        speakers.update(&[sound], Echo::NONE);
        assert!(speakers.listen()[0] > 0.4);
        std::fs::remove_file(file).unwrap();
    }

    /// How loud the echo is after a sound, with these volumes of the Master and of Effects. The sound is
    /// in Steps inside of Effects, and either of the two sends it to the echo.
    fn echo_with(file: &Path, master: f32, effects: f32, by_group: bool) -> f32 {
        let mut mixer = Mixer::starter();
        mixer.groups[0].volume = master;
        mixer.groups[0].effects.limiter.on = false;
        mixer.group_mut(4).unwrap().volume = effects;
        let group = mixer.add("Steps", 4).unwrap();
        mixer.group_mut(group).unwrap().effects.echo = crate::mixer::Effect {
            on: by_group,
            at: 1.0,
        };
        let mut sound = Heard {
            group,
            ..at(file, 0.0)
        };
        if by_group {
            sound.place = None;
        }
        let mut speakers = Speakers::<Recorder>::default();
        speakers.mix(&mixer.into(), HashMap::new());
        let echo = Echo::PLACES[3].1;
        speakers.settle(&[sound], echo);
        for _ in 0..5 {
            speakers.update(&[sound], echo);
            speakers.hear();
        }
        // It ends, and only the echo is left.
        speakers.update(&[], echo);
        speakers.listen()[0]
    }

    #[test]
    fn the_echo_gets_quieter_with_the_groups_around() {
        let file = write_tone("around.wav", 1.0);
        for by_group in [false, true] {
            let loud = echo_with(&file, 0.0, 0.0, by_group);
            assert!(loud > 0.05, "{loud}");
            for (master, effects) in [(-12.0, 0.0), (0.0, -12.0)] {
                let less = in_decibels(echo_with(&file, master, effects, by_group) / loud);
                assert!(
                    (less + 12.0).abs() < 1.5,
                    "{by_group} {master} {effects}: {less}"
                );
            }
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_group_sends_to_the_echo_and_a_sound_starts_in_its_middle() {
        let file = write_tone("middle.wav", 0.5);
        let mut mixer = Mixer::starter();
        let mut left = [0.0; 2];
        for (left, on) in left.iter_mut().zip([false, true]) {
            mixer.group_mut(4).unwrap().effects.echo = crate::mixer::Effect { on, at: 1.0 };
            let mut speakers = Speakers::<Recorder>::default();
            let sound = Heard {
                group: 4,
                repeats: false,
                from: 0.35,
                place: None,
                cut: WHOLE,
                ..at(&file, 0.0)
            };
            speakers.mix(&mixer.clone().into(), HashMap::new());
            speakers.settle(&[sound], Echo::PLACES[3].1);
            speakers.hear();
            speakers.update(&[sound], Echo::PLACES[3].1);
            *left = speakers.listen()[0];
            assert!(speakers.is_over(1) || speakers.position(1).unwrap() > 0.35);
        }
        assert!(left[0] < 1e-4 && left[1] > 0.01, "{left:?}");
        std::fs::remove_file(file).unwrap();
    }

    /// An MP3 that says it is twice as long as it is: silent, as large as they come, with a header.
    fn write_half_an_mp3() -> PathBuf {
        let path = std::env::temp_dir().join(format!("maximus-{}-half.mp3", std::process::id()));
        // 128 kbit/s in mono at 48 kHz, without padding: 384 bytes a frame.
        let mut empty = vec![0xFF, 0xFB, 0x94, 0xC0];
        empty.resize(384, 0);
        let mut first = empty.clone();
        // After the side information of a mono frame.
        first[21..33].copy_from_slice(b"Xing\0\0\0\x01\0\0\0\x14");
        let mut bytes = first;
        for _ in 0..10 {
            bytes.extend(&empty);
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_file_that_was_cut_off_comes_to_its_end() {
        let file = write_half_an_mp3();
        let length = open(&file).unwrap().duration().as_secs_f32();
        assert!((length - 20.0 * 0.024).abs() < 0.05, "{length}");
        let mut speakers = Speakers::<Recorder>::default();
        let sound = Heard {
            streams: true,
            repeats: false,
            ..at(&file, 0.0)
        };
        speakers.settle(&[sound], Echo::NONE);
        for _ in 0..500 {
            speakers.hear();
            speakers.update(&[sound], Echo::NONE);
            if speakers.is_over(1) {
                std::fs::remove_file(file).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it never ended");
    }

    /// Everything that is said until all of the `wanted` words were, and for a while after that.
    fn said<B>(speakers: &mut Speakers<B>, sounds: &[Heard], wanted: &[&str]) -> Vec<String>
    where
        B: Backend<Settings: Default, Error: Display> + Send + 'static,
    {
        let mut said: Vec<String> = Vec::new();
        let start = Instant::now();
        let mut left = 100;
        while left > 0 {
            said.extend(speakers.update(sounds, Echo::NONE));
            std::thread::sleep(Duration::from_millis(2));
            let is_said = |words: &&str| said.iter().any(|text| text.contains(words));
            if wanted.iter().all(is_said) {
                left -= 1;
            }
            // Opening the device takes long while the computer is busy.
            let waited = start.elapsed();
            assert!(waited < Duration::from_secs(90), "only {said:?}");
        }
        said
    }

    #[test]
    fn what_is_missing_is_said_once() {
        let nowhere = Path::new("nowhere.ogg");
        let found = said(
            &mut Speakers::<Nothing>::default(),
            &[at(nowhere, 0.0)],
            &["no sound device"],
        );
        assert!(found.len() <= 2, "{found:?}");

        let broken = write_tone("broken.ogg", 0.1);
        std::fs::write(&broken, "nothing like a sound").unwrap();
        let sounds = [
            at(nowhere, 0.0),
            Heard {
                number: 2,
                ..at(&broken, 0.0)
            },
            Heard {
                number: 3,
                streams: true,
                ..at(nowhere, 0.0)
            },
            Heard {
                number: 4,
                ..at(Path::new("song.txt"), 0.0)
            },
        ];
        let wanted = ["nowhere.ogg", "broken.ogg", "only .wav"];
        said(&mut Speakers::<Recorder>::default(), &sounds, &wanted);
        std::fs::remove_file(broken).unwrap();
    }

    /// A room with four walls, a floor and a ceiling, or just the floor.
    fn room(is_closed: bool) -> Physics {
        use crate::document::{Document, Library, Object, Shape};
        let mut document = Document::default();
        document.objects.clear();
        let sides = [
            Vec3::NEG_Y,
            Vec3::Y,
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Z,
            Vec3::NEG_Z,
        ];
        for side in sides.into_iter().take(if is_closed { 6 } else { 1 }) {
            let mut wall = Object::new(Shape::Cube);
            wall.position = side * 4.0;
            wall.scale = Vec3::splat(8.0) - side.abs() * 7.0;
            document.objects.push(wall);
        }
        let mut radio = Object::new(Shape::Sound);
        radio.sound = Some(crate::sounds::ObjectSound {
            sound: Some(1),
            ..Default::default()
        });
        document.objects.push(radio);
        Physics::new(&document, &Library::new()).unwrap()
    }

    fn has_steam_audio() -> bool {
        let found = steam_audio();
        if let Err(error) = found {
            assert!(
                std::env::var_os("NEEDS_STEAM_AUDIO").is_none(),
                "no Steam Audio: {error}"
            );
        }
        found.is_ok()
    }

    fn strength(frames: &[f32]) -> f32 {
        (frames.iter().map(|value| value * value).sum::<f32>() / frames.len() as f32).sqrt()
    }

    #[test]
    fn binaural_sound_comes_from_all_around() {
        if !has_steam_audio() {
            return;
        }
        let file = write_tone("binaural.wav", 1.0);
        let heard = |way: Vec3| {
            let mut speakers = Speakers::<Recorder>::default();
            let mut sound = at(&file, way.x);
            let place = sound.place.as_mut().unwrap();
            (place.way, place.sided, place.binaural) = (way, 1.0, true);
            speakers.settle(&[sound], Echo::NONE);
            speakers.hear();
            speakers.hear()
        };
        let split = |frames: Vec<f32>| {
            let side = |first: usize| -> Vec<f32> {
                frames.iter().skip(first).step_by(2).copied().collect()
            };
            [side(0), side(1)].map(|side| strength(&side))
        };
        let [left, right] = split(heard(Vec3::X));
        assert!(right > 1.3 * left && left > 0.02, "{left} {right}");
        let [left, right] = split(heard(Vec3::NEG_X));
        assert!(left > 1.3 * right && right > 0.02, "{left} {right}");
        // The plain way can't tell these apart.
        let [front, back] = [Vec3::NEG_Z, Vec3::Z].map(|way| split(heard(way))[0]);
        let [above, below] = [Vec3::Y, Vec3::NEG_Y].map(|way| split(heard(way))[0]);
        eprintln!("front {front}, back {back}, above {above}, below {below}");
        assert!((front / back - 1.0).abs() > 0.02 && (above / below - 1.0).abs() > 0.02);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn sounds_come_back_from_the_walls_of_a_room() {
        if !has_steam_audio() {
            return;
        }
        let file = write_tone("room.wav", 0.1);
        let ring = |is_closed: bool| {
            let physics = room(is_closed);
            let solid = Some(Solid {
                physics: &physics,
                without: None,
            });
            let mut speakers = Speakers::<Recorder>::default();
            let ear = Stand::at(Vec3::ZERO);
            for _ in 0..2000 {
                speakers.surround(&[], ear, solid);
                std::thread::sleep(Duration::from_millis(1));
                if let Device::Open(device) = &speakers.device
                    && let Ok(around) = &device.around
                    && let Some((reflections, _)) = &around.reflections
                    && reflections.common().source().is_some()
                {
                    break;
                }
            }
            let mut sound = at(&file, 0.0);
            sound.repeats = false;
            let place = sound.place.as_mut().unwrap();
            (place.place, place.reflected, place.echo) = (Vec3::new(2.0, 0.0, 0.0), 1.0, 0.0);
            speakers.settle(&[sound], Echo::NONE);
            speakers.surround(&[sound], ear, solid);
            let mut all = Vec::new();
            while all.len() < RATE as usize * 2 {
                all.extend(speakers.hear());
                speakers.update(&[sound], Echo::NONE);
                speakers.surround(&[sound], ear, solid);
            }
            // The sound is over after a tenth of a second.
            let second = RATE as usize * 2;
            [0.12, 0.3, 0.6].map(|time| {
                let start = (time * second as f32) as usize;
                strength(&all[start..start + second / 20])
            })
        };
        let [near, later, last] = ring(true);
        eprintln!("closed {near} {later} {last}");
        assert!(
            near > 0.01 && later < near && last < later,
            "{near} {later} {last}"
        );
        let outside = ring(false);
        eprintln!("open {outside:?}");
        assert!(outside[0] < near / 4.0, "{outside:?}");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn sounds_at_the_start_and_many_at_once_come_back_too() {
        if !has_steam_audio() {
            return;
        }
        let file = write_tone("many.wav", 0.05);
        let physics = room(true);
        let solid = Some(Solid {
            physics: &physics,
            without: None,
        });
        let count = sound_walls::MOST + 5;
        let sounds: Vec<_> = (0..count as u64)
            .map(|number| {
                let mut sound = at(&file, 0.0);
                sound.number = number + 1;
                sound.repeats = true;
                let place = sound.place.as_mut().unwrap();
                (place.place, place.reflected) = (Vec3::new(2.0, 0.0, 1.0), 1.0);
                sound
            })
            .collect();
        let mut speakers = Speakers::<Recorder>::default();
        let ear = Stand::at(Vec3::ZERO);
        // The second time, the device is open and the file is known.
        for stops in [false, true, false] {
            for _ in 0..2000 {
                speakers.surround(&sounds, ear, solid);
                speakers.update(&sounds, Echo::NONE);
                if speakers.voices.len() == count {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let spaces = speakers.voices.values().map(|voice| match voice {
                Voice::Playing(playing) => playing.way.space.as_ref().unwrap(),
                _ => panic!("it doesn't play"),
            });
            let (own, shared): (Vec<_>, Vec<_>) = spaces.partition(|space| space.spot.is_some());
            assert_eq!((own.len(), shared.len()), (sound_walls::MOST, 5));
            assert!(shared.iter().all(|space| space.shared.is_some()));
            for _ in 0..40 {
                speakers.surround(&sounds, ear, solid);
                speakers.update(&sounds, Echo::NONE);
                speakers.hear();
                std::thread::sleep(Duration::from_millis(5));
            }
            // What is over still rings, until the scene stops. What starts then needs the room.
            speakers.surround(&[], ear, solid);
            speakers.update(&[], Echo::NONE);
            assert_eq!(speakers.ringing.len(), sound_walls::MOST);
            assert!(strength(&speakers.hear()) > 0.01);
            if stops {
                speakers.surround(&[], ear, None);
                assert!(speakers.ringing.iter().all(|ringing| ringing.fades));
            }
        }
        std::fs::remove_file(file).unwrap();
    }
}
