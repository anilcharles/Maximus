//! The sun and the sky in the editor: adding them, their inspectors, the sun's arrow in the
//! viewport.

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, Painter, Popup, Pos2, Stroke, Ui, vec2};
#[cfg(test)]
use glam::Vec3;

use crate::{
    animation::Property,
    daylight::{CITIES, Daylight, clock},
    document::{Object, Shape},
    editor::{Command, Editor, Level},
    file_assets::{FileAct, FileKind},
    file_window::Purpose,
    sky::{SkySettings, SkySource},
    widgets::*,
};

/// How near the mouse has to be to the sun's icon to pick it, in points of the window.
const PICK: f32 = 14.0;

impl Editor {
    /// The place of the sun or the sky among the objects.
    pub fn far_object(&self, shape: Shape) -> Option<usize> {
        let mut objects = self.document.objects.iter();
        objects.position(|object| object.shape == shape)
    }

    /// Adds the sun or the sky, or says that there is one and selects it.
    pub fn add_far(&mut self, shape: Shape) {
        if let Some(index) = self.far_object(shape) {
            let text = format!("A scene has only one {}.", shape.name().to_lowercase());
            self.say(Level::Warning, text);
            self.selected = vec![index];
        } else {
            self.add(vec![Object::new(shape)]);
        }
    }

    /// Makes the sky show an HDRI, adding a sky if there is none. The file is imported first.
    pub fn set_hdri(&mut self, path: &Path) {
        let file = self.import_file(path).and_then(|id| {
            let file = self.document.file(id).ok_or("It is gone.")?;
            Ok(file.file.clone())
        });
        let file = match file {
            Ok(file) => file,
            Err(error) => return self.fail(error),
        };
        let index = match self.far_object(Shape::Sky) {
            Some(index) => index,
            None => {
                self.add(vec![Object::new(Shape::Sky)]);
                self.document.objects.len() - 1
            }
        };
        let object = &mut self.document.objects[index];
        object.hidden = false;
        let sky = object.sky.get_or_insert_default();
        sky.source = SkySource::Hdri;
        sky.file = Some(file);
        self.selected = vec![index];
    }

    /// The HDRI that the sky shows, if it could be read.
    fn shown_hdri(&self) -> Option<(&SkySettings, &crate::environment::Environment)> {
        let index = self.far_object(Shape::Sky)?;
        let sky = self.document.objects[index].sky.as_ref()?;
        let file = sky
            .file
            .as_ref()
            .filter(|_| sky.source == SkySource::Hdri)?;
        Some((sky, self.library.environment(file)?))
    }

    /// Turns the sun to the brightest place of the HDRI, and gives it the color there, adding a sun
    /// if there is none.
    pub fn match_sun(&mut self) {
        let Some((sky, environment)) = self.shown_hdri() else {
            let text = "Give the sky an HDRI first: the sun is turned to its brightest place.";
            return self.say(Level::Warning, text);
        };
        let (toward, color) = (environment.sun, environment.sun_color);
        let turn = sky.turn;
        let height = toward.y.clamp(-1.0, 1.0).asin().to_degrees();
        let around = (toward.x.atan2(toward.z).to_degrees() + turn).rem_euclid(360.0);
        let index = match self.far_object(Shape::Sun) {
            Some(index) => index,
            None => {
                self.add(vec![Object::new(Shape::Sun)]);
                self.document.objects.len() - 1
            }
        };
        let sun = &mut self.document.objects[index];
        sun.daylight = None;
        sun.set_sun(height, around);
        sun.color = color.to_array();
    }

    /// The inspector's sections for the sun.
    pub fn sun_sections(&mut self, ui: &mut Ui, sun: &mut Object, key: &mut Option<Property>) {
        let usual = Object::new(Shape::Sun);
        let physical = self.far_object(Shape::Sky).is_some_and(|index| {
            let sky = self.document.objects[index].sky.as_ref();
            sky.is_some_and(|sky| sky.source == SkySource::Physical)
        });
        section(ui, "Position", |ui| {
            let places = ["Angle", "Place and Time"];
            property(ui, "Set By", false, |ui| {
                let chosen = Some(usize::from(sun.daylight.is_some()));
                match choices(ui, &places, chosen) {
                    Some(0) => sun.daylight = None,
                    Some(_) if sun.daylight.is_none() => {
                        sun.daylight = Some(Daylight::default());
                        sun.follow_daylight();
                    }
                    _ => {}
                }
            });
            if sun.daylight.is_some() {
                return daylight_rows(ui, sun, physical);
            }
            let ((mut height, mut around), (usual_height, usual_around)) = (sun.sun(), usual.sun());
            let before = (height, around);
            self.mark(ui, Property::Rotation, key);
            number(ui, "Height", &mut height, usual_height, -10.0..=90.0, false);
            number(
                ui,
                "Direction",
                &mut around,
                usual_around,
                0.0..=360.0,
                false,
            );
            if (height, around) != before {
                sun.set_sun(height, around);
            }
        });
        section(ui, "Light", |ui| {
            if physical {
                ui.label(soft("A physical sky decides the sun's light."));
                return;
            }
            self.mark(ui, Property::Color, key);
            color(ui, "Color", &mut sun.color, usual.color);
            self.mark(ui, Property::Power, key);
            number(
                ui,
                "Strength",
                &mut sun.power,
                usual.power,
                0.0..=20.0,
                true,
            );
        });
        if self.shown_hdri().is_some() {
            section(ui, "HDRI", |ui| {
                let button = ui.button("Match to HDRI");
                let text = "Turns the sun to the brightest place of the sky's HDRI";
                if button.on_hover_text(text).clicked() {
                    self.commands.push(Command::MatchSun);
                }
            });
        }
    }

    /// The inspector's sections for the sky.
    pub fn sky_sections(&mut self, ui: &mut Ui, object: &mut Object) {
        let usual = SkySettings::default();
        let sky = object.sky.get_or_insert_default();
        section(ui, "Sky", |ui| {
            property(ui, "Source", false, |ui| {
                Popup::menu(&drop_button(ui, sky.source.name())).show(|ui| {
                    for source in SkySource::ALL {
                        if menu_item(ui, source.name(), "", sky.source == source, true) {
                            sky.source = source;
                        }
                    }
                });
            });
            match sky.source {
                SkySource::Color => {
                    color(ui, "Above", &mut sky.zenith, usual.zenith);
                    color(ui, "Horizon", &mut sky.horizon, usual.horizon);
                    number(ui, "Sun Haze", &mut sky.haze, usual.haze, 0.0..=1.0, true);
                }
                SkySource::Physical => {
                    ui.label(soft(
                        "The light of a clear day. It only depends on how high the sun is.",
                    ));
                }
                SkySource::Hdri => {
                    let name = (sky.file.as_ref())
                        .and_then(|file| file.file_name())
                        .map(|name| name.to_string_lossy().into_owned());
                    property(ui, "File", false, |ui| {
                        let name = name.unwrap_or_else(|| "None".into());
                        let width = ui.available_width();
                        let button = drop_button_with(
                            ui,
                            None,
                            &crate::procedural_ui::shortened(&name),
                            width,
                        );
                        Popup::menu(&button).show(|ui| {
                            for known in self.document.files_of_kind(FileKind::Hdri) {
                                let chosen = sky.file.as_ref() == Some(&known.file);
                                if menu_item(ui, &known.name, "", chosen, true) {
                                    let place = FileAct::Place(known.id, None);
                                    self.commands.push(Command::File(place));
                                }
                            }
                            menu_line(ui);
                            if menu_item(ui, "Import…", "", false, true) {
                                self.commands.push(Command::ChooseHdri);
                            }
                        });
                    });
                    number(ui, "Rotation", &mut sky.turn, 0.0, 0.0..=360.0, false);
                    property(ui, "Background", false, |ui| {
                        check(ui, &mut sky.background, "");
                    });
                }
            }
            number(ui, "Strength", &mut sky.strength, 1.0, 0.0..=20.0, true);
        });
    }

    /// Where the sun's icon is in the window, if it is seen.
    fn sun_icon(&self) -> Option<(usize, Pos2)> {
        let index = self.far_object(Shape::Sun)?;
        if !self.is_shown(index) {
            return None;
        }
        let place = self.shown(&self.document.objects[index]).position;
        Some((index, self.viewport.project(place)?))
    }

    /// The sun, if its icon is at a point of the window.
    pub fn sun_at(&self, point: Pos2) -> Option<usize> {
        let (index, place) = self.sun_icon()?;
        (place.distance(point) < PICK).then_some(index)
    }

    /// The sun's icon, with an arrow that shows where its light goes.
    pub fn paint_sun(&self, painter: &Painter) {
        if !self.can_edit() {
            return;
        }
        let Some((index, center)) = self.sun_icon() else {
            return;
        };
        let color = match self.selected.contains(&index) {
            true => OUTLINE,
            false => Color32::from_rgb(228, 230, 232),
        };
        let stroke = Stroke::new(1.8, color);
        painter.circle_stroke(center, 6.0, stroke);
        for ray in 0..8 {
            let (sin, cos) = (ray as f32 / 8.0 * std::f32::consts::TAU).sin_cos();
            let along = vec2(cos, sin);
            painter.line_segment([center + along * 9.0, center + along * 12.0], stroke);
        }
        let sun = self.shown(&self.document.objects[index]);
        let length = 60.0 * self.viewport.point_size(sun.position);
        let end = sun.position - sun.toward_sun() * length;
        if let Some([from, to]) = self.viewport.line(sun.position, end) {
            let along = (to - from).normalized();
            if (to - from).length() > 18.0 {
                let side = along.rot90() * 4.0;
                painter.line_segment([from + along * 14.0, to], stroke);
                painter.line_segment([to - along * 7.0 + side, to], stroke);
                painter.line_segment([to - along * 7.0 - side, to], stroke);
            }
        }
        painter.text(
            center - vec2(0.0, 16.0),
            Align2::CENTER_BOTTOM,
            &sun.name,
            font(SMALL),
            color,
        );
    }

    /// The HDRI file of the sky, whether the sky shows it now or not.
    pub fn sky_file(&self) -> Option<PathBuf> {
        let index = self.far_object(Shape::Sky)?;
        self.document.objects[index].sky.as_ref()?.file.clone()
    }

    pub fn choose_hdri(&mut self) {
        self.ask_for_file(Purpose::Hdri);
    }

    /// Where the sun's light goes, for tests.
    #[cfg(test)]
    pub fn sun_direction(&self) -> Option<Vec3> {
        let index = self.far_object(Shape::Sun)?;
        Some(self.document.objects[index].toward_sun())
    }
}

/// Where and when the scene is, and where that puts the sun.
fn daylight_rows(ui: &mut Ui, sun: &mut Object, physical: bool) {
    let (height, around) = sun.sun();
    let Some(daylight) = &mut sun.daylight else {
        return;
    };
    let before = daylight.clone();
    let usual = Daylight::default();
    property(ui, "Place", false, |ui| {
        let name = daylight.city.as_deref().unwrap_or("Other").to_string();
        Popup::menu(&drop_button(ui, &name)).show(|ui| {
            tall_menu(ui, |ui| {
                if menu_item(ui, "Other", "", daylight.city.is_none(), true) {
                    daylight.leave_city();
                }
                menu_line(ui);
                for (name, ..) in CITIES {
                    let chosen = daylight.city.as_deref() == Some(name);
                    if menu_item(ui, name, "", chosen, true) {
                        daylight.go_to(name);
                    }
                }
            });
        });
    });
    if daylight.city.is_none() {
        let latitude = &mut daylight.latitude;
        number(ui, "Latitude", latitude, 0.0, -90.0..=90.0, false);
        let longitude = &mut daylight.longitude;
        number(ui, "Longitude", longitude, 0.0, -180.0..=180.0, false);
        let offset = &mut daylight.utc_offset;
        number(ui, "UTC Offset", offset, 0.0, -12.0..=14.0, false);
    }
    property(ui, "Date", false, |ui| {
        let mut day = f32::from(daylight.day_of_year());
        let scale = Scale {
            limits: 1.0..=365.0,
            room: Room::Even,
        };
        let shown = daylight.clone();
        let words = |day: f32| {
            let mut shown = shown.clone();
            shown.set_day_of_year(day.round() as i16);
            shown.day_name()
        };
        let about = "Drag through the year, or click and type the number of the day.";
        let bar = value_bar_as(ui, &mut day, scale, "", None, &words).on_hover_text(about);
        if bar.changed() {
            daylight.set_day_of_year(day.round() as i16);
        }
    });
    property(ui, "", false, |ui| {
        // The days that studies of the sun are made for: day and night are equal, the longest day
        // and the shortest.
        const DAYS: [(i8, i8); 3] = [(3, 21), (6, 21), (12, 21)];
        let now = (daylight.month, daylight.day);
        let chosen = DAYS.iter().position(|day| *day == now);
        if let Some(clicked) = tight_choices(ui, &["21 Mar", "21 Jun", "21 Dec"], chosen) {
            (daylight.month, daylight.day) = DAYS[clicked];
        }
    });
    property(ui, "Time", false, |ui| {
        let scale = Scale {
            limits: 0.0..=24.0,
            room: Room::Even,
        };
        let hour = &mut daylight.hour;
        let about = "What the clocks there show, with summer time. Drag through the day, or type \
                     15.5 for half past three.";
        let bar = value_bar_as(ui, hour, scale, "", None, &clock).on_hover_text(about);
        if bar.dragged() && bar.changed() {
            // Steps of five minutes.
            *hour = (*hour * 12.0).round() / 12.0;
        }
    });
    let north = &mut daylight.north;
    number(ui, "North", north, usual.north, -180.0..=180.0, false);
    let changed = *daylight != before;
    let (real_height, real_around) = daylight.sun();
    let light = match daylight.rise_and_set() {
        Some([rise, set]) => format!("Sunrise {}, sunset {}.", clock(rise), clock(set)),
        None if real_height > 0.0 => "The sun doesn't set that day.".into(),
        None => "The sun doesn't rise that day.".into(),
    };
    let up = format!("The sun is {real_height:.0}° high.");
    ui.label(soft(format!("{light} {up}")));
    let away = (real_around - around + 540.0).rem_euclid(360.0) - 180.0;
    let is_turned =
        (real_height - height).abs() > 0.1 || away.abs() * real_height.to_radians().cos() > 0.1;
    if changed {
        sun.follow_daylight();
    } else if is_turned {
        // With the handles, or by the keys of a clip.
        ui.label(soft("It was turned by hand since."));
        if ui.button("Back to This Time").clicked() {
            sun.follow_daylight();
        }
    }
    if !physical {
        ui.label(soft(
            "Set Source of the Sky to Physical, so that the light changes with the time too.",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
    }

    #[test]
    fn a_scene_has_one_sun_and_one_sky() {
        let mut editor = Editor::new(None, None);
        let count = editor.document.objects.len();
        run(&mut editor, Command::Add(Shape::Sun, None));
        assert_eq!(editor.document.objects.len(), count);
        let sun = editor.far_object(Shape::Sun).unwrap();
        assert_eq!(editor.selected, [sun]);
        run(&mut editor, Command::Duplicate);
        assert_eq!(editor.document.objects.len(), count);
        run(&mut editor, Command::Delete);
        assert_eq!(editor.sun_direction(), None);
        run(&mut editor, Command::Add(Shape::Sun, None));
        assert!(editor.sun_direction().is_some());
    }

    #[test]
    fn the_sun_turns_to_the_brightest_place_of_an_hdri() {
        let folder = std::env::temp_dir().join("maximus-sky-test");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("sky.hdr");
        let mut image = image::Rgb32FImage::from_pixel(64, 32, image::Rgb([0.1; 3]));
        image.put_pixel(48, 8, image::Rgb([90.0; 3]));
        image.save(&file).unwrap();
        let mut editor = Editor::new(None, None);
        run(&mut editor, Command::SetHdri(file.clone()));
        let scene = editor.scene();
        assert!(scene.environment.is_some() && (scene.sky)(0.0).map.is_some());
        run(&mut editor, Command::MatchSun);
        let sun = editor.sun_direction().unwrap();
        assert!(sun.y > 0.6 && sun.x < -0.6, "{sun}");
        // Saved next to the scene, it is still found.
        let saved = folder.join("scene.json");
        editor.document.save(&saved).unwrap();
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains("\"sky.hdr\""), "{text}");
        let opened = crate::document::Document::open(&saved).unwrap();
        assert_eq!(opened.objects, editor.document.objects);
        assert!(editor.library.load_all(&opened).is_empty());
    }

    #[test]
    fn scenes_from_before_get_a_sun_and_a_sky() {
        let folder = std::env::temp_dir().join("maximus-old-sky-test");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("old.json");
        let old = r#"{"version": 1, "world": {"sun_height": 20, "sun_strength": 2,
            "physical_sky": true, "fog": 0.1}, "objects": []}"#;
        std::fs::write(&file, old).unwrap();
        let document = crate::document::Document::open(&file).unwrap();
        let [sun, sky] = &document.objects[..] else {
            panic!("{:?}", document.objects);
        };
        assert_eq!((sun.shape, sun.power), (Shape::Sun, 2.0));
        assert!((sun.sun().0 - 20.0).abs() < 0.01);
        assert_eq!(sky.sky.as_ref().unwrap().source, SkySource::Physical);
        assert_eq!(document.world.fog, 0.1);
        assert!(Vec3::Y.dot(sun.toward_sun()) > 0.3);
    }
}
