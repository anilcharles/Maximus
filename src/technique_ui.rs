//! The Render tab: how the picture is made, and the techniques in groups, with what they cost.

use std::time::Instant;

use egui::{Align, Color32, Frame, Margin, Popup, Rect, Response, Sense, Ui, Vec2, vec2};

use crate::{
    dlss::{self, MODES},
    editor::{Command, Editor, Level, Mode, Page, Tab},
    editor_ui::{Technique, capitalized, preset_name, presets, technique, why_not},
    idle::Idle,
    profiler::Work,
    setting_costs::{Measuring, can_measure},
    settings::{PRESETS, Settings, TECHNIQUES},
    widgets::*,
};

/// Every technique once.
pub const GROUPS: [(&str, &[&str]); 6] = [
    (
        "Light",
        &[
            "sun",
            "lights",
            EVERY_LAMP,
            "sky",
            "gi",
            "demandprobes",
            "simpleleaves",
            "reflections",
            "rayreflections",
            "subsurface",
        ],
    ),
    (
        "Shadows",
        &["shadows", "virtualshadows", LAMPS, "contactshadows", "gtao"],
    ),
    ("Air and Wind", &["volumetrics", "wind"]),
    (
        "Camera and Film",
        &["autoexposure", "depthoffield", "motionblur", "film"],
    ),
    (
        "Draw Less",
        &[
            "culling",
            "occlusion",
            "lod",
            "impostors",
            "clusters",
            "upscaling",
        ],
    ),
    (
        "Large Scenes",
        &[
            "voxeltrees",
            "virtualizedgeometry",
            "showclusters",
            "hierarchicalinstancing",
            "streaming",
            "virtualtexturing",
        ],
    ),
];
const LAMPS: &str = "lampshadows";
const EVERY_LAMP: &str = "manylights";
/// What only does something together with another one.
const NEEDS: [(&str, &str); 5] = [
    ("simpleleaves", "gi"),
    ("demandprobes", "gi"),
    ("rayreflections", "reflections"),
    ("virtualshadows", "shadows"),
    ("showclusters", "virtualizedgeometry"),
];
/// What to say about everything else while there is a path-traced picture.
pub const NOT_TRACED: &str = "Does nothing in Path Traced.";
/// What a path-traced picture has too.
pub const PATH_TRACED: [&str; 5] = ["sun", "lights", "sky", "autoexposure", "film"];

/// What a technique takes or saves in the scenes of docs/rendering-experiments.md, in words.
pub fn elsewhere(name: &str) -> String {
    let (tag, color, why) = cost(name);
    let does = match color {
        HALT => "took",
        GO => "saved",
        _ => return why,
    };
    format!("In other scenes, on a Mac with an M1 Max, it {does} {tag}: {why}")
}

/// How many milliseconds a frame of High takes more or less with a technique in those scenes. That says
/// little about others, so it is no number to show beside it.
fn cost(name: &str) -> (&'static str, Color32, String) {
    let text = |text: &str| text.to_string();
    let more = |tag: &'static str| (tag, HALT, text("that is how much longer a frame took."));
    let less = |tag: &'static str| (tag, GO, text("that is how much sooner a frame was ready."));
    match name {
        "sun" => more("0.7 to 1.7 ms"),
        "shadows" => more("0.8 to 1.8 ms"),
        "gtao" => more("0.7 to 1.1 ms"),
        "gi" => (
            "1.7 to 3.5 ms",
            HALT,
            text(
                "how much longer a frame takes with it. That was before it reached further than 43 m.",
            ),
        ),
        LAMPS => more("1.1 to 2.2 ms"),
        EVERY_LAMP => (
            "5 ms",
            HALT,
            text("how much longer a frame takes than with Lamp Shadows, for 160 lamps."),
        ),
        "virtualshadows" => more("0 to 6.1 ms"),
        "volumetrics" => more("0.4 to 2.3 ms"),
        "contactshadows" => more("0.2 to 1.6 ms"),
        "reflections" => more("0.5 to 2.2 ms"),
        "rayreflections" => (
            "Not timed yet",
            DIM,
            "It was not timed in other scenes yet. Up to three rays for each pixel that mirrors what is not in the picture.".into(),
        ),
        "depthoffield" => more("1.8 to 3.6 ms"),
        "motionblur" => more("0.9 to 2.1 ms"),
        "film" => more("0.8 ms"),
        "subsurface" => more("0.3 ms"),
        "autoexposure" => more("0.1 to 0.2 ms"),
        "wind" => (
            "0 to 3 ms",
            HALT,
            text("nothing in small scenes, and the most among very many plants."),
        ),
        "virtualtexturing" => (
            "0 to 14 ms",
            HALT,
            text(
                "nothing in small scenes, and the most in a large landscape. It needs less graphics memory.",
            ),
        ),
        "culling" => less("up to 3.2 ms"),
        "lod" => (
            "up to 277 ms",
            GO,
            text("that was in a large landscape. In small scenes it was up to 11.7 ms."),
        ),
        "clusters" => less("up to 3.4 ms"),
        "upscaling" => (
            "0.7 to 3.4 ms",
            GO,
            text("with Resolution at 67%. At 100% it takes time and makes edges smooth."),
        ),
        "occlusion" => (
            "up to 32 ms",
            GO,
            text(
                "that was in a large landscape. In small scenes, a frame takes up to 0.4 ms longer.",
            ),
        ),
        "impostors" => (
            "up to 9 ms",
            GO,
            text(
                "that was in a large landscape, and even more while the camera moved. In small scenes, a \
                 frame takes up to 0.3 ms longer.",
            ),
        ),
        "streaming" => (
            "up to 61 ms",
            HALT,
            text(
                "that was in a large landscape while the camera moved. While it stood still, it saved 9 ms, and in \
                 small scenes it did nothing. It needs less graphics memory.",
            ),
        ),
        "voxeltrees" => (
            "up to 14 ms",
            GO,
            text("that was in a forest with detailed trees. Simple scenes take as long as before."),
        ),
        "demandprobes" => (
            "up to 1.5 ms",
            GO,
            text("that was outdoors. Indoors, a frame takes as long as before."),
        ),
        "virtualizedgeometry" => (
            "up to 8 ms",
            GO,
            text(
                "that was in a large landscape while the camera stood still. While it moved, it saved nothing, and in small scenes, a frame takes up to 1.3 ms longer. It also needs clearly more graphics memory.",
            ),
        ),
        _ => (
            "Not timed yet",
            DIM,
            "It was not timed in other scenes yet.".into(),
        ),
    }
}

/// What takes time is red, and what saves time is green. Small differences are chance.
fn difference(seconds: f32) -> (String, Color32) {
    let time = (seconds * 10_000.0).round() / 10.0;
    match time {
        0.0 => ("0.0 ms".into(), DIM),
        more if more > 0.0 => (format!("{more:.1} ms"), HALT),
        less => (format!("{:.1} ms", -less), GO),
    }
}

/// The passes that only some techniques need. Two share the last ones.
const PASSES: [(&str, &[&str]); 15] = [
    ("shadows", &["shadow 1", "shadow 2", "shadow 3", "shadow 4"]),
    (
        "virtualshadows",
        &["cull pages", "shadow pages", "virtual shadows"],
    ),
    (LAMPS, &["lamp shadows"]),
    (
        EVERY_LAMP,
        &["lamp choices", "lamp rays", "lamp lists", "lamp denoiser"],
    ),
    ("gtao", &["gtao", "gtao blur"]),
    (
        "gi",
        &[
            "probe rays",
            "probe light",
            "probe distance",
            "probe states",
        ],
    ),
    ("demandprobes", &["probe demand", "choose probes"]),
    (
        "reflections",
        &["closest depth", "reflections", "keep picture"],
    ),
    ("rayreflections", &["reflection rays", "blur reflections"]),
    ("subsurface", &["subsurface"]),
    ("volumetrics", &["light fog", "add up fog", "clouds", "fog"]),
    ("autoexposure", &["brightness", "exposure"]),
    ("film", &["glow"]),
    ("depthoffield", &["focus", "depth of field", "smooth focus"]),
    ("motionblur", &["motion blur"]),
];
/// What depth of field and motion blur both need.
const BLUR: [&str; 2] = ["blur of tiles", "blur around tiles"];

/// How long the graphics card works on techniques in this scene, as it was measured while it was drawn.
#[derive(Default)]
pub struct Costs(Vec<(&'static str, f32)>);

impl Costs {
    pub fn add(&mut self, work: &Work) {
        let time_of = |passes: &[&str]| -> Option<f32> {
            let times = work.passes.iter().filter(|(name, _)| passes.contains(name));
            times.map(|(_, time)| *time).reduce(|a, b| a + b)
        };
        let mut new: Vec<_> = (PASSES.iter())
            .filter_map(|(name, passes)| Some((*name, time_of(passes)?)))
            .collect();
        if let (Some(both), Some((_, time))) = (time_of(&BLUR), new.last_mut()) {
            // With both on, it is a part of the last one.
            *time += both;
        }
        for (name, time) in &mut new {
            // Single frames jump up and down.
            if let Some(known) = self.of(name) {
                *time = known + (*time - known) * 0.1;
            }
        }
        self.0 = new;
    }

    /// In seconds. Nothing if it wasn't drawn.
    pub fn of(&self, name: &str) -> Option<f32> {
        let known = self.0.iter().find(|(known, _)| *known == name);
        known.map(|(_, time)| *time)
    }
}

fn milliseconds(seconds: f32) -> String {
    format!("{:.1} ms", seconds * 1000.0)
}

pub fn needed_by(name: &str) -> Option<&'static str> {
    let known = NEEDS.iter().find(|(child, _)| *child == name);
    known.map(|(_, needed)| *needed)
}

fn preset_named(name: &str) -> Settings {
    Settings::parse(name).expect("presets are known")
}

/// Which presets have a technique, in words.
pub fn presets_with(name: &str) -> String {
    let with: Vec<_> = PRESETS
        .iter()
        .filter(|(preset, _)| preset_named(preset).has(name))
        .map(|(preset, _)| capitalized(preset))
        .collect();
    match with.len() {
        0 => "Off in every preset.".into(),
        count if count == PRESETS.len() => "On in every preset.".into(),
        _ => format!("On in {}.", with.join(", ")),
    }
}

/// Everything there is to say about a technique, for when the mouse is over it.
fn explain(ui: &mut Ui, name: &str, (_, _, why): (String, Color32, String)) {
    ui.set_max_width(300.0);
    let Technique {
        title, about, more, ..
    } = *technique(name);
    ui.label(egui::RichText::new(title).font(bold(NORMAL)).color(BRIGHT));
    ui.label(about);
    ui.label(soft(more));
    ui.label(soft(why));
    ui.label(soft(presets_with(name)));
}

/// A technique that is to be seen, and since when.
pub struct Pointed {
    name: &'static str,
    since: f32,
    /// It was brought into view.
    seen: bool,
}

impl Pointed {
    pub fn is_seen(&self) -> bool {
        self.seen
    }
}

/// How long it stays marked, in seconds.
const POINTED: f32 = 1.6;

/// What frames have to have in common so that their times can be compared.
#[derive(Clone, Copy, PartialEq)]
pub struct Seen {
    preset: &'static str,
    scale: u32,
    /// Of the viewport, in points.
    size: [u32; 2],
    triangles: usize,
    lamps: usize,
}

impl Editor {
    /// Opens the Render tab at a technique, and marks it for a moment.
    pub fn show_technique(&mut self, name: &'static str) {
        self.tab = Tab::Render;
        self.pointed = Some(Pointed {
            name,
            since: self.seconds(),
            seen: false,
        });
    }

    /// True while the Render tab shows how long techniques take.
    pub fn shows_costs(&self) -> bool {
        self.tab == Tab::Render && !self.is_path_tracing()
    }

    /// Static doesn't draw one frame after the other.
    fn can_measure_costs(&self) -> bool {
        self.shows_costs() && self.mode() == Mode::Realtime
    }

    /// What a technique adds to a frame, if that was measured with this scene and size of the picture.
    /// The camera and other techniques can have changed since.
    pub fn gain(&self, name: &str) -> Option<f32> {
        let (gains, seen) = self.gains.as_ref()?;
        let fits = *seen == self.comparable();
        gains.of(name).filter(|_| fits && !self.is_path_tracing())
    }

    fn comparable(&self) -> Seen {
        let size = self.viewport.rect.size();
        Seen {
            preset: self.base_preset,
            scale: self.drawn_scale(),
            size: [size.x.round() as u32, size.y.round() as u32],
            triangles: self.triangles,
            lamps: self.scene().lights.len(),
        }
    }

    /// What the next frame is drawn with while techniques are measured.
    pub fn measured_settings(&mut self, now: Instant) -> Option<Settings> {
        let mut measuring = self.measuring.take()?;
        let why = if self.mode() != Mode::Realtime || !self.is_scene_seen() {
            "the scene isn't shown in Realtime any more"
        } else if measuring.is_stuck(now) {
            "the picture kept changing or the graphics card was too slow"
        } else {
            let (seen, camera) = (self.comparable(), self.camera);
            if self.measured_from.is_none_or(|(known, _)| known != seen) {
                // Nothing that is known fits any more.
                measuring = self.new_measuring().replaces(&measuring);
            } else if measuring.usual() != self.settings {
                measuring.change(self.settings, |name| self.is_measurable(name));
            } else if self.measured_from != Some((seen, camera)) {
                measuring.disturb();
            }
            self.measured_from = Some((seen, camera));
            if measuring.is_done() {
                return None;
            }
            let settings = measuring.settings(now);
            self.measuring = Some(measuring);
            return Some(settings);
        };
        let text = format!("Measuring stopped, because {why}.");
        self.say(Level::Warning, text);
        None
    }

    /// Learns which techniques did nothing in the last frame.
    pub fn follow_idle(&mut self, idle: &[Idle]) {
        // While one is switched, that isn't what the person chose.
        let is_switched = (self.measuring.as_ref()).is_some_and(|one| one.switched().is_some());
        if is_switched || self.idle == idle {
            return;
        }
        self.idle = idle.to_vec();
        if let Some(mut measuring) = self.measuring.take() {
            measuring.change(self.settings, |name| self.is_measurable(name));
            self.measuring = Some(measuring);
        }
    }

    /// A frame was timed.
    pub fn timed(&mut self, work: &Work, is_ready: bool, now: Instant) {
        let seen = self.comparable();
        let Some(measuring) = &mut self.measuring else {
            self.costs.add(work);
            return;
        };
        if !is_ready {
            measuring.loads(now);
        } else if let Some((name, time)) = measuring.add(work.whole, now) {
            let known = self.gains.take().filter(|(_, known)| *known == seen);
            let mut gains = known.map(|(gains, _)| gains).unwrap_or_default();
            gains.set(name, time);
            self.gains = Some((gains, seen));
        }
    }

    fn is_measurable(&self, name: &str) -> bool {
        self.can(name)
            && needed_by(name).is_none_or(|needed| self.has(needed))
            && self.why_idle(name).is_none()
            && can_measure(name, self.settings, self.triangles)
    }

    fn new_measuring(&self) -> Measuring {
        Measuring::new(self.settings, |name| self.is_measurable(name))
    }

    fn start_measuring(&mut self) {
        // The button is there in every mode, or it would seem to be gone.
        if self.mode() != Mode::Realtime {
            self.set_mode(Mode::Realtime);
        }
        self.measuring = Some(self.new_measuring());
        self.measured_from = Some((self.comparable(), self.camera));
    }

    /// Measures every technique, or shows how far that is.
    fn measure_row(&mut self, ui: &mut Ui) {
        let Some(measuring) = &self.measuring else {
            let about = "Switches every setting off and on for a moment, and shows how many \
                         milliseconds it adds to a frame of this scene, in red, or saves, in green. That takes about half a \
                         minute, and the picture flickers meanwhile. It waits while the camera moves, and goes on \
                         while another tab is open.";
            if ui
                .button("Measure Every Setting")
                .on_hover_text(about)
                .clicked()
            {
                self.start_measuring();
            }
            if !self.can_measure_costs() {
                ui.label(soft("This changes to Realtime, where settings take time.").size(SMALL));
            }
            return;
        };
        let name = measuring.current().map_or("", |name| technique(name).title);
        let text = format!("Measuring {name}… {:.0}%", measuring.progress() * 100.0);
        let stops = ui.horizontal(|ui| {
            let stops = ui.button("Stop").clicked();
            ui.label(soft(text));
            stops
        });
        if stops.inner {
            self.measuring = None;
        }
    }

    /// Why a technique does nothing in this scene.
    pub fn why_idle(&self, name: &str) -> Option<&'static str> {
        let idle = self.idle.iter().find(|(idle, _)| *idle == name);
        // Only realtime looks for them.
        idle.map(|(_, why)| *why)
            .filter(|_| !self.is_path_tracing())
    }

    /// What to say beside a technique, and about it.
    fn tag(&self, name: &str) -> (String, Color32, String) {
        if let Some(why) = self.why_idle(name) {
            return ("0 ms, no effect".into(), DIM, why.into());
        }
        if let Some(time) = self.gain(name) {
            let (tag, color) = difference(time);
            let why = "Measured in this scene with Measure Every Setting, as you saw it then. Red is how much longer the graphics \
                       card works on a frame with it, and green is how much time it saves. \
                       Small differences can be chance.";
            return (tag, color, why.into());
        }
        if let Some(time) = self
            .costs
            .of(name)
            .filter(|_| self.has(name) && !self.is_path_tracing())
            // Its passes take time, but save more than that elsewhere.
            .filter(|_| name != "demandprobes")
        {
            let why = "How long the graphics card works on it in this scene, measured now. It works \
                       on several things at once, so a frame can get less faster than that without it.";
            return (milliseconds(time), HALT, why.into());
        }
        if self.is_path_tracing() {
            return (String::new(), DIM, String::new());
        }
        let first = match can_measure(name, self.settings, self.triangles) {
            true => "Measure Every Setting finds out for this scene.",
            false => "This scene is too large to try it.",
        };
        let why = format!("{first} {}", elsewhere(name));
        ("Not measured".into(), DIM, why)
    }

    fn set_technique(&mut self, name: &str, on: bool) {
        let place = TECHNIQUES.iter().position(|(known, _)| *known == name);
        if let Some(place) = place.filter(|_| self.settings.has(name) != on) {
            self.settings.toggle(place);
        }
    }

    pub fn render_tab(&mut self, ui: &mut Ui) {
        section(ui, "Picture", |ui| {
            property(ui, "Mode", false, |ui| self.mode_menu(ui));
            let base = capitalized(self.base_preset);
            let is_custom = self.settings.preset().is_none();
            // A path-traced picture looks the same with every preset and size.
            let used = !self.is_path_tracing();
            let reset = property_if(ui, used, "Quality", is_custom, |ui| {
                let name = preset_name(self.settings);
                Popup::menu(&drop_button(ui, &name))
                    .show(|ui| presets(ui, &mut self.settings, used));
                if is_custom {
                    let note = soft(format!("from {base}")).size(SMALL);
                    let note = ui.add(egui::Label::new(note).truncate());
                    note.on_hover_text(format!("Changed from {base}"));
                }
            });
            if reset {
                self.settings.choose(self.base_preset);
            }
            let usual = self.base().scale;
            let is_changed = self.settings.scale != usual;
            // DLSS has sizes of its own.
            let is_free = used && !self.uses_dlss();
            let reset = property_if(ui, is_free, "Resolution", is_changed, |ui| self.scale(ui));
            if reset {
                self.settings.scale = usual;
            }
            if dlss::IS_BUILT_IN {
                self.dlss_rows(ui, used);
            }
        });
        if !is_searching(ui) {
            Frame::new()
                .inner_margin(Margin::symmetric(8, 8))
                .show(ui, |ui| self.measure_row(ui));
        }
        if self.is_path_tracing() {
            self.path_sections(ui);
        }
        for (group, names) in GROUPS {
            let count = names.iter().filter(|name| self.is_working(name)).count();
            let summary = match count {
                _ if !names.iter().any(|name| self.is_used(name)) => "Not in Path Traced".into(),
                0 => "All off".into(),
                _ => format!("{count} of {} on", names.len()),
            };
            let pointed = self.pointed.as_ref().filter(|pointed| !pointed.seen);
            let section = Section {
                summary: &summary,
                always: true,
                open_now: pointed.is_some_and(|pointed| names.contains(&pointed.name)),
                ..Section::new(group)
            };
            section.show(ui, |ui| {
                for name in names {
                    let searched = words_of(technique(name));
                    in_found_row(ui, name, &searched, |ui, words| {
                        ui.add_enabled_ui(self.is_used(name), |ui| {
                            self.technique_row(ui, name, words);
                        });
                    });
                }
            });
        }
        if is_searching(ui) {
            return;
        }
        Frame::new()
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                if self.is_path_tracing() {
                    let text = "A path-traced picture only follows Sun, Lamps, Sky, \
                                Automatic Exposure and Film Look.";
                    ui.label(soft(text));
                    ui.add_space(6.0);
                }
                if ui.button("Render Settings…").clicked() {
                    self.commands.push(Command::ShowSettings(Page::Render));
                }
            });
    }

    /// True if DLSS makes the picture larger.
    pub fn uses_dlss(&self) -> bool {
        self.can_dlss && self.settings.dlss != dlss::Use::Off && self.settings.has("upscaling")
    }

    /// How large the picture is drawn, in percent of its final width and height.
    pub fn drawn_scale(&self) -> u32 {
        self.dlss_mode()
            .map_or(self.settings.scale, |place| MODES[place].scale)
    }

    /// What DLSS draws in now, as its place in `MODES`.
    fn dlss_mode(&self) -> Option<usize> {
        let is_auto = self.settings.dlss == dlss::Use::Auto;
        self.uses_dlss().then(|| match is_auto {
            true => self.automatic_dlss,
            false => dlss::mode(self.settings.scale),
        })
    }

    /// Only in programs that have it. What this graphics card can't do is grayed out.
    fn dlss_rows(&mut self, ui: &mut Ui, used: bool) {
        let is_on = self.uses_dlss();
        let current = self.dlss_mode();
        let is_auto = is_on && self.settings.dlss == dlss::Use::Auto;
        let enabled = used && self.can_dlss;
        let row = ui.scope(|ui| {
            property_if(ui, enabled, "DLSS", is_on, |ui| {
                let mut name = current.map_or("Off", |mode| MODES[mode].name).to_string();
                if is_auto {
                    name = format!("Auto ({name})");
                }
                Popup::menu(&drop_button(ui, &name)).show(|ui| {
                    if ui.selectable_label(!is_on, "Off").clicked() {
                        self.leave_dlss();
                    }
                    let about = "The mode that NVIDIA advises for the size of the picture.";
                    let label = ui.selectable_label(is_auto, "Auto");
                    if label.on_hover_text(about).clicked() {
                        self.leave_dlss();
                        self.settings.switch("upscaling", true);
                        self.settings.dlss = dlss::Use::Auto;
                    }
                    for (place, mode) in MODES.iter().enumerate() {
                        let label =
                            ui.selectable_label(!is_auto && current == Some(place), mode.name);
                        if label.on_hover_text(mode.about).clicked() {
                            self.settings.switch("upscaling", true);
                            (self.settings.dlss, self.settings.scale) =
                                (dlss::Use::Chosen, mode.scale);
                        }
                    }
                });
            })
        });
        if row.inner {
            self.leave_dlss();
        }
        let about = "NVIDIA DLSS draws a smaller picture and makes it large with a neural network, in place of \
                     the usual Upscaling.";
        explain_row(&row.response, |ui| {
            ui.set_max_width(300.0);
            ui.label(about);
            if !self.can_dlss {
                ui.label(soft(dlss::NEEDED));
            }
        });

        let frames = self.settings.frames.min(self.most_frames);
        let enabled = used && self.most_frames > 1;
        let fitting = self.shown_frames();
        let row = ui.scope(|ui| {
            property_if(ui, enabled, "Frame Generation", frames > 1, |ui| {
                let name = |frames| match frames {
                    1 => "Off".to_string(),
                    frames => format!("{frames}x"),
                };
                let text = match fitting < frames {
                    true => format!("{} ({} with VSync)", name(frames), name(fitting)),
                    false => name(frames),
                };
                Popup::menu(&drop_button(ui, &text)).show(|ui| {
                    for count in 1..=self.most_frames {
                        if ui.selectable_label(count == frames, name(count)).clicked() {
                            self.settings.frames = count;
                        }
                    }
                });
            })
        });
        if row.inner {
            self.settings.frames = 1;
        }
        explain_row(&row.response, |ui| {
            ui.set_max_width(300.0);
            ui.label("DLSS makes up pictures between those that are drawn, so that motion looks smoother.");
            ui.label(soft(
                "4x shows three made-up pictures for each drawn one. What you do is seen a little \
                 later than without it. Best from about 60 drawn pictures a second. Does nothing in \
                 Static and Path Traced.",
            ));
            ui.label(soft(
                "With VSync, made-up pictures take turns of the screen that drawn ones could have. So \
                 that at least 30 a second are drawn, 60 Hz allow 2x, and 120 Hz allow 4x.",
            ));
            if self.most_frames < 2 {
                ui.label(soft(dlss::NEEDED_FOR_FRAMES));
            }
        });
    }

    fn leave_dlss(&mut self) {
        self.settings.dlss = dlss::Use::Off;
        self.settings.scale = self.base().scale;
    }

    /// True if a technique changes the picture in this mode.
    pub fn is_used(&self, name: &str) -> bool {
        !self.is_path_tracing() || PATH_TRACED.contains(&name)
    }

    /// True if a row of the Render tab is on and does something.
    fn is_working(&self, name: &str) -> bool {
        let is_on = self.has(name);
        is_on && self.is_used(name) && needed_by(name).is_none_or(|needed| self.has(needed))
    }

    /// Marks a row for a moment if it is the one to be seen.
    fn point_at(&mut self, ui: &Ui, rect: Rect, names: &[&str]) {
        let now = self.seconds();
        let Some(pointed) = &mut self.pointed else {
            return;
        };
        if !names.contains(&pointed.name) {
            return;
        }
        let left = 1.0 - (now - pointed.since) / POINTED;
        // While its section is still opening, its place changes.
        if now - pointed.since < 0.4 {
            ui.scroll_to_rect(rect.expand(30.0), None);
        }
        pointed.seen = true;
        if left <= 0.0 {
            self.pointed = None;
            return;
        }
        let mark = rect.expand2(vec2(6.0, 0.0));
        let color = SELECTED.gamma_multiply(left.min(0.5) * 2.0);
        ui.painter().rect_filled(mark, 3.0, color);
        ui.ctx().request_repaint();
    }

    fn technique_row(&mut self, ui: &mut Ui, name: &'static str, words: &str) {
        let needed = needed_by(name);
        let is_missing = needed.is_some_and(|needed| !self.has(needed));
        let can = self.can(name);
        let row = ui.available_rect_before_wrap();
        let row = Rect::from_min_size(row.min, vec2(row.width(), 22.0));
        self.point_at(ui, row, &[name]);
        let size = vec2(ui.available_width(), 22.0);
        let (rect, about) = ui.allocate_exact_size(size, Sense::hover());
        let inner = rect.with_min_x(rect.left() + if needed.is_some() { 20.0 } else { 0.0 });
        let click = inner.with_max_x(rect.right() - 20.0);
        let id = ui.scope_id().with(("technique", name));
        let enabled = can && !is_missing;
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(click, id, sense);
        if response.clicked() {
            self.set_technique(name, !self.settings.has(name));
        }
        let on = self.has(name);
        let is_used = self.is_used(name);
        let color = if enabled && is_used { TEXT } else { DIM };
        let square =
            Rect::from_center_size(inner.left_center() + vec2(7.5, 0.0), Vec2::splat(15.0));
        let is_lit = enabled && is_used;
        paint_check(ui, id, square, on && enabled, is_lit, response.hovered());
        let title = technique(name).title;
        let title_width = {
            let painter = ui.painter();
            painter
                .layout_no_wrap(title.into(), font(NORMAL), color)
                .size()
                .x
        };
        let place = click.with_min_x(square.right() + 8.0);
        marked_text(ui, place, title, words, font(NORMAL), color);
        show_focus(ui, &response);
        let tag = match needed.filter(|_| is_missing) {
            _ if !is_used => None,
            Some(needed) => Some((format!("Needs {}", technique(needed).title), DIM)),
            None if !can => Some(("Not on this computer".into(), DIM)),
            None if name == LAMPS && self.has(EVERY_LAMP) && self.why_idle(name).is_none() => {
                Some(("By Many Lights".into(), DIM))
            }
            None => {
                let (tag, color, _) = self.tag(name);
                Some((tag, color))
            }
        };
        if let Some((tag, color)) = tag {
            let place = place.with_min_x(place.left() + title_width + 8.0);
            if place.width() > 20.0 {
                text_in(ui, place, Align::Max, &tag, font(SMALL), color);
            }
        }
        let usual = self.base().has(name);
        if enabled && self.settings.has(name) != usual {
            let hint = format!("Back to {}", capitalized(self.base_preset));
            if back_arrow(ui, rect, name, &hint) {
                self.set_technique(name, usual);
            }
        }
        explain_row(&about.union(response), |ui| {
            explain(ui, name, self.tag(name));
            if !is_used {
                ui.label(NOT_TRACED);
            }
            if !can {
                ui.label(why_not(name));
            }
        });
    }
}

/// Shows more about a row while the mouse is over it, also if it is grayed out.
fn explain_row(row: &Response, content: impl FnOnce(&mut Ui)) {
    match row.enabled() {
        true => row.clone().on_hover_ui(content),
        false => row.clone().on_disabled_hover_ui(content),
    };
}

/// What a search finds a technique by.
fn words_of(technique: &Technique) -> String {
    format!("{} {} ", technique.title, technique.about)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Mode;
    use crate::setting_costs::Gains;

    #[test]
    fn every_technique_is_in_one_group() {
        let grouped: Vec<_> = GROUPS.iter().flat_map(|(_, names)| *names).collect();
        for (name, _) in TECHNIQUES {
            let count = grouped.iter().filter(|known| **known == name).count();
            assert_eq!(count, 1, "{name}");
        }
        assert_eq!(grouped.len(), TECHNIQUES.len());
    }

    #[test]
    fn what_path_tracing_does_not_use_is_grayed_out() {
        let mut editor = Editor::new(None, None);
        assert!(editor.is_working("gtao") && editor.is_used("gtao"));
        editor.can_path_trace = true;
        editor.set_mode(Mode::PathTraced);
        for (name, _) in TECHNIQUES {
            assert_eq!(editor.is_used(name), PATH_TRACED.contains(name), "{name}");
        }
        assert!(editor.is_working("sun") && !editor.is_working("gtao"));
        // It is only gray, and still on in Realtime and Static.
        assert!(editor.settings.has("gtao"));
        editor.set_mode(Mode::Static);
        assert!(editor.is_working("gtao"));
    }

    #[test]
    fn only_times_of_this_scene_are_shown() {
        let mut editor = Editor::new(None, None);
        for (name, _) in TECHNIQUES {
            assert_eq!(editor.tag(name).0, "Not measured", "{name}");
            assert!(!elsewhere(name).is_empty());
        }
        let mut gains = Gains::default();
        gains.set("streaming", 0.0);
        editor.gains = Some((gains, editor.comparable()));
        assert_eq!(editor.tag("streaming").0, "0.0 ms");
        editor.triangles += 1;
        assert_eq!(editor.tag("streaming").0, "Not measured");
    }

    #[test]
    fn measuring_goes_on_after_a_change() {
        let mut editor = Editor::new(None, None);
        editor.show_start = false;
        editor.start_measuring();
        let now = Instant::now();
        editor.settings.switch("streaming", true);
        assert!(editor.measured_settings(now).unwrap().has("streaming"));
        editor.camera.position.x += 1.0;
        editor.tab = Tab::World;
        assert!(editor.measured_settings(now).is_some());
        editor.set_mode(Mode::Static);
        assert!(editor.measured_settings(now).is_none() && editor.measuring.is_none());
    }

    #[test]
    fn measuring_changes_to_realtime() {
        let mut editor = Editor::new(None, None);
        editor.can_path_trace = true;
        editor.tab = Tab::Render;
        editor.show_start = false;
        for mode in Mode::ALL {
            editor.set_mode(mode);
            editor.start_measuring();
            assert!(editor.mode() == Mode::Realtime);
            assert!(editor.measured_settings(Instant::now()).is_some());
            editor.measuring = None;
        }
    }

    #[test]
    fn dlss_replaces_the_resolution() {
        let mut editor = Editor::new(None, None);
        editor.settings = Settings::parse("high+dlss").unwrap();
        assert!(!editor.uses_dlss(), "this computer can't");
        editor.can_dlss = true;
        assert!(editor.uses_dlss());
        editor.settings.scale = 80;
        assert_eq!(editor.drawn_scale(), 67, "the closest mode");
        editor.settings.dlss = dlss::Use::Auto;
        editor.automatic_dlss = dlss::mode(50);
        assert_eq!(editor.drawn_scale(), 50);
        editor.leave_dlss();
        assert_eq!(editor.drawn_scale(), editor.settings.scale);
        assert_eq!(editor.settings, Settings::parse("high").unwrap());
    }

    #[test]
    fn every_timed_technique_shows_what_it_takes() {
        let mut editor = Editor::new(None, None);
        for (name, _) in PASSES {
            assert!(Settings::bit(name).is_some(), "{name}");
        }
        let work = |time: f32| Work {
            whole: 0.01,
            passes: vec![
                ("gtao", time),
                ("gtao blur", 0.001),
                ("blur of tiles", 0.001),
                ("depth of field", 0.002),
                ("gbuffer", 0.004),
            ],
        };
        editor.costs.add(&work(0.002));
        assert_eq!(editor.tag("gtao").0, "3.0 ms");
        editor.costs.add(&work(0.012));
        assert_eq!(editor.tag("gtao").0, "4.0 ms");
        assert!((editor.costs.of("depthoffield").unwrap() - 0.003).abs() < 1e-6);
        // It was measured before it was switched off.
        editor.set_technique("gtao", false);
        assert_eq!(editor.tag("gtao").0, "Not measured");
        editor.idle = vec![("gtao", "Why not.")];
        assert_eq!(editor.tag("gtao").0, "0 ms, no effect");
        assert_eq!(editor.why_idle("gtao"), Some("Why not."));
        editor.costs.add(&Work {
            whole: 0.01,
            passes: Vec::new(),
        });
        assert_eq!(editor.costs.of("gtao"), None);
    }

    #[test]
    fn one_change_does_not_lose_the_preset() {
        let mut editor = Editor::new(None, None);
        assert_eq!(editor.base_preset, "high");
        editor.set_technique("gi", false);
        editor.notice_preset();
        assert_eq!(
            (editor.settings.preset(), editor.base_preset),
            (None, "high")
        );
        editor.settings = editor.base();
        assert!(editor.settings.has("gi"));
        editor.settings = preset_named("low");
        editor.notice_preset();
        assert_eq!(editor.base_preset, "low");
        // Without knowing what it was, the one with the fewest differences.
        editor.set_technique("lod", false);
        assert_eq!(editor.settings.nearest_preset(), "low");
    }
}
