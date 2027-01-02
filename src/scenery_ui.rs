//! How terrain and post process volumes look in the inspector. terrain.rs and volumes.rs have the rest.

use std::path::PathBuf;

use egui::{DragValue, Id, Popup, Ui};

use crate::{
    document::Object,
    editor::Editor,
    file_window::Purpose,
    heights::{self, HeightMap},
    sculpt::Sculpted,
    sky::{LOOKS, Look},
    sound_ui::echo_rows,
    terrain::{self, Terrain},
    volumes::{self, VolumeSettings},
    widgets::{
        check, drop_button, flag, menu_item, number, number_field, property, section, soft,
        value_bar, wide_number,
    },
};

/// Room for the names of a terrain.
const NAME: f32 = 84.0;
/// How large a height map is until someone changes that, in meters.
const USUAL_SIZE: f32 = 4000.0;

fn limits([low, high]: [f32; 2]) -> std::ops::RangeInclusive<f32> {
    low..=high
}

impl Editor {
    /// The inspector's section for a terrain. `index` is its place among the objects.
    pub fn terrain_section(&mut self, ui: &mut Ui, index: usize, object: &mut Object) {
        let Some(known) = object.ground().map(|terrain| (**terrain).clone()) else {
            return;
        };
        let usual = Terrain::default();
        // Making the hills takes a moment, so they wait until a bar is let go.
        let id = Id::unique(("terrain", index));
        let mut new = ui
            .data(|data| data.get_temp::<Terrain>(id))
            .unwrap_or_else(|| known.clone());
        section(ui, "Terrain", |ui| {
            if self.height_maps(ui, index, &mut new.heights) {
                return;
            }
            let reset = property(ui, "Seed", new.seed != usual.seed, |ui| {
                let width = ui.available_width() - 50.0;
                number_field(ui, None, width, DragValue::new(&mut new.seed))
                    .on_hover_text("Another number gives another landscape");
                if ui.button("Next").clicked() {
                    new.seed = new.seed.wrapping_add(1);
                }
            });
            if reset {
                new.seed = usual.seed;
            }
            for (name, value, usual, range, about) in [
                (
                    "Size",
                    &mut new.size,
                    usual.size,
                    terrain::SIZE,
                    "How long its sides are, in meters",
                ),
                (
                    "Height",
                    &mut new.height,
                    usual.height,
                    terrain::HEIGHT,
                    "How high its mountains are, in meters",
                ),
                (
                    "Valley",
                    &mut new.valley,
                    usual.valley,
                    terrain::VALLEY,
                    "How wide the level ground along the river is, in meters",
                ),
                (
                    "River Bed",
                    &mut new.river,
                    usual.river,
                    terrain::RIVER,
                    "How wide it is, in meters. Add Water just below 0 to fill it",
                ),
                (
                    "Erosion",
                    &mut new.erosion,
                    usual.erosion,
                    terrain::PART,
                    "Soft hills, or ridges and ravines that water carved",
                ),
                (
                    "Roughness",
                    &mut new.roughness,
                    usual.roughness,
                    terrain::PART,
                    "How many ledges and bumps there are",
                ),
                (
                    "Detail",
                    &mut new.detail,
                    usual.detail,
                    terrain::DETAIL,
                    "How far its points are apart, in meters",
                ),
            ] {
                let row = ui.scope(|ui| {
                    wide_number(ui, name, NAME, value, usual, limits(range), range[1] > 1.0);
                });
                row.response.on_hover_text(about);
            }
            let spacing = new.spacing();
            if spacing > new.detail * 1.01 {
                ui.label(soft(format!(
                    "So large, its points are {spacing:.1} m apart."
                )));
            }
            if self.sculpt_rows(ui, !new.sculpted.is_empty()) {
                new.sculpted = Sculpted::default();
            }
            if object.material.is_none() {
                ui.label(soft(
                    "It has one color. Give it a material with the nodes Slope and World Aligned \
                     Texture for grass, soil and rock.",
                ));
            }
        });
        let is_held = ui.input(|input| input.pointer.any_down());
        ui.data_mut(|data| {
            if is_held && new != known {
                data.insert_temp(id, new.clone());
            } else {
                data.remove::<Terrain>(id);
            }
        });
        if !is_held && new != known {
            // Without what was shaped, the hills don't have to be made again.
            let ground = object
                .terrain
                .as_ref()
                .map(|known| known.without_sculpting());
            object.terrain = match ground {
                Some(ground) if *ground == new => Some(ground),
                _ => Some(new.into()),
            };
        }
    }

    /// The height maps of a terrain, and the button to add one. Returns true if there are any, because
    /// then nothing else counts.
    fn height_maps(&mut self, ui: &mut Ui, index: usize, maps: &mut Vec<HeightMap>) -> bool {
        let mut removed = None;
        for (number, map) in maps.iter_mut().enumerate() {
            let name = map.file.file_name().unwrap_or_default().to_string_lossy();
            ui.push_id(number, |ui| {
                property(ui, "Height map", false, |ui| {
                    if ui.button("Remove").clicked() {
                        removed = Some(number);
                    }
                    let label = ui.add(egui::Label::new(name.as_ref()).truncate());
                    label.on_hover_text(map.file.display().to_string());
                });
                for (name, value, usual, range, about) in [
                    (
                        "Size",
                        &mut map.size,
                        USUAL_SIZE,
                        heights::SIZE,
                        "How long its sides are, in meters",
                    ),
                    (
                        "Position X",
                        &mut map.x,
                        0.0,
                        heights::PLACE,
                        "How far its middle is from the middle of the terrain, in meters",
                    ),
                    (
                        "Position Z",
                        &mut map.z,
                        0.0,
                        heights::PLACE,
                        "How far its middle is from the middle of the terrain, in meters",
                    ),
                    (
                        "Lowest",
                        &mut map.low,
                        0.0,
                        heights::LEVEL,
                        "The height of black, in meters. Only for gray pictures",
                    ),
                    (
                        "Highest",
                        &mut map.high,
                        heights::USUAL_HIGH,
                        heights::LEVEL,
                        "The height of white, in meters. Only for gray pictures",
                    ),
                ] {
                    let row = ui.scope(|ui| {
                        property(ui, name, *value != usual, |ui| {
                            let width = ui.available_width();
                            let drag = DragValue::new(value).range(limits(range)).suffix(" m");
                            number_field(ui, None, width, drag);
                        })
                    });
                    if row.inner {
                        *value = usual;
                    }
                    row.response.on_hover_text(about);
                }
            });
        }
        if let Some(number) = removed {
            maps.remove(number);
        }
        if maps.len() < heights::MOST_MAPS {
            let (text, about) = match maps.is_empty() {
                true => (
                    "Use a height map…",
                    "A square PNG picture of how high the ground is, as World Machine and laser scans \
                     have them. It takes the place of the hills below",
                ),
                false => (
                    "Add a height map…",
                    "A smaller, more detailed one lies on the others",
                ),
            };
            if ui.button(text).on_hover_text(about).clicked() {
                self.ask_for_file(Purpose::Heights(index));
            }
        }
        !maps.is_empty()
    }

    /// Adds a height map to a terrain.
    pub fn add_height_map(&mut self, index: usize, file: PathBuf) -> Result<(), String> {
        let object = self.document.objects.get_mut(index);
        let object = object.filter(|object| object.ground().is_some());
        let object = object.ok_or("The terrain is gone.")?;
        let mut terrain = object
            .ground()
            .cloned()
            .map(Terrain::from)
            .unwrap_or_default();
        let map = HeightMap {
            file,
            size: USUAL_SIZE,
            x: 0.0,
            z: 0.0,
            low: 0.0,
            high: heights::USUAL_HIGH,
        };
        map.check_file()?;
        terrain.heights.push(map);
        object.terrain = Some(terrain.into());
        Ok(())
    }
}

/// The inspector's sections for a post process volume.
pub fn volume_sections(ui: &mut Ui, volume: &mut VolumeSettings) {
    let usual = VolumeSettings::default();
    section(ui, "Volume", |ui| {
        ui.label(soft(
            "While the camera is in this box, the picture has what is set here instead of what is \
             in the World tab, and sounds have its echo.",
        ));
        flag(ui, "Everywhere", &mut volume.everywhere, usual.everywhere);
        if !volume.everywhere {
            let row = ui.scope(|ui| {
                let range = limits(volumes::BLEND);
                number(ui, "Blend", &mut volume.blend, usual.blend, range, true);
            });
            row.response
                .on_hover_text("How far outside of the box it begins, in meters");
        }
        let range = limits(volumes::WEIGHT);
        number(ui, "Weight", &mut volume.weight, usual.weight, range, false);
        let row = ui.scope(|ui| {
            let range = limits(volumes::PRIORITY);
            number(
                ui,
                "Priority",
                &mut volume.priority,
                usual.priority,
                range,
                false,
            );
        });
        row.response
            .on_hover_text("Where volumes overlap, the one with more goes over the others");
    });
    section(ui, "Changes", |ui| {
        optional(ui, "Fog", &mut volume.fog, 0.02, volumes::FOG);
        optional(ui, "Exposure", &mut volume.exposure, 1.0, volumes::EXPOSURE);
        property(ui, "Look", false, |ui| {
            let mut on = volume.look.is_some();
            if check(ui, &mut on, "").changed() {
                volume.look = on.then_some(LOOKS[1].1);
            }
        });
        if let Some(look) = &mut volume.look {
            look_rows(ui, look, &Look::default());
        }
    });
    section(ui, "Sound", |ui| {
        echo_rows(ui, &mut volume.echo, &mut volume.outside);
    });
}

/// A number that only counts with its check box on.
fn optional(ui: &mut Ui, name: &str, value: &mut Option<f32>, start: f32, range: [f32; 2]) {
    property(ui, name, false, |ui| {
        let mut on = value.is_some();
        if check(ui, &mut on, "").changed() {
            *value = on.then_some(start);
        }
        if let Some(value) = value {
            value_bar(ui, value, limits(range), true, "", None);
        }
    });
}

/// Everything that a look has, for the World tab and for volumes.
pub fn look_rows(ui: &mut Ui, look: &mut Look, usual: &Look) {
    let reset = property(ui, "Look", look != usual, |ui| {
        let name = look.name().unwrap_or("Your own");
        Popup::menu(&drop_button(ui, name)).show(|ui| {
            for (name, ready) in LOOKS {
                if menu_item(ui, name, "", *look == ready, true) {
                    *look = ready;
                }
            }
        });
    });
    if reset {
        *look = *usual;
    }
    flag(ui, "Film Tones", &mut look.film_tone, usual.film_tone);
    for (name, value, usual, limits) in [
        ("Bloom", &mut look.bloom, usual.bloom, 0.0..=1.0),
        ("Contrast", &mut look.contrast, usual.contrast, 0.5..=2.0),
        (
            "Saturation",
            &mut look.saturation,
            usual.saturation,
            0.0..=2.0,
        ),
        (
            "Warmth",
            &mut look.temperature,
            usual.temperature,
            -1.0..=1.0,
        ),
        ("Tint", &mut look.tint, usual.tint, -1.0..=1.0),
        ("Vignette", &mut look.vignette, usual.vignette, 0.0..=1.0),
        ("Grain", &mut look.grain, usual.grain, 0.0..=1.0),
    ] {
        number(ui, name, value, usual, limits, false);
    }
}
