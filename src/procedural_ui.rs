//! How procedural generation looks in the inspector. procedural.rs has the rules.

use egui::{Align, DragValue, Layout, Popup, ScrollArea, Sense, TextEdit, Ui, Vec2};

use crate::{
    document::{Document, Object, SHAPES, Shape},
    editor::{Command, Editor, Level},
    editor_ui::shape_icon,
    icons,
    procedural::{
        DENSITY, DISTANCE, Generation, HEIGHT, Layer, MOST_LAYERS, MOST_THINGS, Made, PATCH, SINK,
        SIZE, SLOPE, Thing, can_hold,
    },
    widgets::{
        Look, TEXT, check, drop_button, icon_button, menu_item, menu_line, number, number_field,
        property, section, section_named, short_number, soft,
    },
};

/// The most objects that a generator can be turned into. A scene gets slow to edit with more.
pub const MOST_OBJECTS: usize = 20_000;
/// The most objects of the scene that the menu of things lists.
const LISTED: usize = 100;

/// What is changed about the list of layers.
enum Change {
    Up(usize),
    Copy(usize),
    Remove(usize),
}

impl Editor {
    /// The inspector's sections for a generator.
    pub fn generator_sections(&mut self, ui: &mut Ui, index: usize, object: &mut Object) {
        let made = self.library.made_by(&self.document, object);
        let Some(generation) = &mut object.generation else {
            return;
        };
        section(ui, "Generation", |ui| {
            about(ui, "What the objects stand on, seen from above.", |ui| {
                property(ui, "Surface", false, |ui| {
                    self.surface_menu(ui, generation);
                });
            });
            about(ui, "Another number gives another arrangement.", |ui| {
                let changed = generation.seed != Generation::default().seed;
                let reset = property(ui, "Seed", changed, |ui| {
                    let width = ui.available_width() - 50.0;
                    number_field(ui, None, width, DragValue::new(&mut generation.seed));
                    if ui.button("Next").clicked() {
                        generation.seed = generation.seed.wrapping_add(1);
                    }
                });
                if reset {
                    generation.seed = Generation::default().seed;
                }
            });
            ui.label(soft(summary(generation, &made, &self.document)));
            let few = made.objects.len() <= MOST_OBJECTS;
            let button = egui::Button::new("Turn into Objects");
            let button = ui.add_enabled(!made.objects.is_empty() && few, button);
            let text = "Replaces this with the objects it places, to change them one by one";
            if button.on_hover_text(text).clicked() {
                self.commands.push(Command::TurnIntoObjects(index));
            }
        });
        let mut change = None;
        let count = generation.layers.len();
        for (number, layer) in generation.layers.iter_mut().enumerate() {
            let placed = made.counts.get(number).copied().unwrap_or(0);
            ui.push_id(("layer", number), |ui| {
                let name = match layer.on {
                    true => format!("{}: {placed}", layer.name),
                    false => format!("{}: off", layer.name),
                };
                // The name changes, but it has to stay folded.
                section_named(ui, "layer", &name, |ui| {
                    ui.horizontal(|ui| {
                        check(ui, &mut layer.on, "").on_hover_text("Whether it places anything");
                        // From the right, so that the name gets what is left.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let mut button = |icon, hint, enabled, new| {
                                if icon_button(ui, icon, hint, Look::Plain, enabled).clicked() {
                                    change = Some(new);
                                }
                            };
                            button(icons::CLOSE, "Remove", true, Change::Remove(number));
                            let free = count < MOST_LAYERS;
                            button(icons::PLUS, "Duplicate", free, Change::Copy(number));
                            let hint = "Move up. The clearance of a layer is to those above it";
                            button(icons::UP, hint, number > 0, Change::Up(number));
                            let width = ui.available_width() - 8.0;
                            ui.add(TextEdit::singleline(&mut layer.name).desired_width(width));
                        });
                    });
                    self.things(ui, layer);
                    rules(ui, layer);
                });
            });
        }
        match change {
            Some(Change::Up(number)) => generation.layers.swap(number, number - 1),
            Some(Change::Copy(number)) => {
                let name = generation.free_name();
                let copy = Layer {
                    name,
                    ..generation.layers[number].clone()
                };
                generation.layers.insert(number + 1, copy);
            }
            Some(Change::Remove(number)) => {
                generation.layers.remove(number);
            }
            None => {}
        }
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let button = egui::Button::new("Add Layer");
            if ui.add_enabled(count < MOST_LAYERS, button).clicked() {
                generation.layers.push(Layer {
                    name: generation.free_name(),
                    ..Layer::default()
                });
            }
        });
        ui.add_space(6.0);
    }

    fn surface_menu(&self, ui: &mut Ui, generation: &mut Generation) {
        let name = generation.surface.as_deref().unwrap_or("Everything");
        Popup::menu(&drop_button(ui, &shortened(name))).show(|ui| {
            let highest = generation.surface.is_none();
            if menu_item(ui, "Everything", "Whatever is highest", highest, true) {
                generation.surface = None;
            }
            menu_line(ui);
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let objects = self.document.objects.iter();
                let objects = objects.filter(|object| can_hold(object));
                for object in objects.take(LISTED) {
                    let chosen = generation.surface.as_ref() == Some(&object.name);
                    if menu_item(ui, &object.name, "", chosen, true) {
                        generation.surface = Some(object.name.clone());
                    }
                }
            });
        });
    }

    /// What a layer places, and a menu to add to it.
    fn things(&self, ui: &mut Ui, layer: &mut Layer) {
        let mut gone = None;
        let several = layer.things.len() > 1;
        for (number, thing) in layer.things.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let (square, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                shape_icon(thing.object.shape).paint(ui.painter(), square, TEXT);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, icons::CLOSE, "Remove", Look::Plain, true).clicked() {
                        gone = Some(number);
                    }
                    if several {
                        let field = DragValue::new(&mut thing.share)
                            .range(0.0..=1000.0)
                            .speed(0.02);
                        let field = field.custom_formatter(|share, _| short_number(share));
                        number_field(ui, None, 50.0, field)
                            .on_hover_text("How often it is chosen, compared with the others");
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(&thing.object.name).truncate());
                    });
                });
            });
        }
        if let Some(gone) = gone {
            layer.things.remove(gone);
        }
        if layer.things.is_empty() {
            ui.label(soft("Add an object for this layer to place."));
        }
        if layer.things.len() >= MOST_THINGS {
            return;
        }
        Popup::menu(&drop_button(ui, "Add Object")).show(|ui| {
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (name, shape) in SHAPES {
                    let object = Object::new(shape);
                    if Thing::can_be(&object) && menu_item(ui, name, "", false, true) {
                        layer.things.extend(Thing::new(&object));
                    }
                }
                let objects = different(&self.document);
                if !objects.is_empty() {
                    menu_line(ui);
                }
                for object in objects {
                    if menu_item(ui, &object.name, "From the scene", false, true) {
                        layer.things.extend(Thing::new(object));
                    }
                }
                let models = self.models_to_place();
                if !models.is_empty() {
                    menu_line(ui);
                }
                for object in models.iter().take(LISTED) {
                    if menu_item(ui, &object.name, "From Assets", false, true) {
                        layer.things.extend(Thing::new(object));
                    }
                }
            });
        });
    }

    /// Replaces a generator with what it places.
    pub fn turn_into_objects(&mut self, index: usize) -> Result<(), String> {
        let generator = self.document.objects.get(index);
        let generator = generator.filter(|object| object.shape == Shape::Generator);
        let generator =
            generator.ok_or("Only procedural generation can be turned into objects.")?;
        let made = self.library.made_by(&self.document, generator);
        if made.objects.is_empty() {
            return Err(format!("{} places nothing.", generator.name));
        }
        if made.objects.len() > MOST_OBJECTS {
            return Err(format!(
                "{} places {} objects, and only {MOST_OBJECTS} can be added to the scene. Make its \
                 layers thinner or its box smaller.",
                generator.name,
                made.objects.len()
            ));
        }
        let (name, folder) = (generator.name.clone(), generator.folder.clone());
        let hidden = generator.hidden;
        let objects = made.objects.iter().map(|object| Object {
            folder: folder.clone(),
            hidden,
            ..object.clone()
        });
        let objects: Vec<_> = objects.collect();
        self.say(
            Level::Info,
            format!("Turned {name} into {} objects", objects.len()),
        );
        self.selected = vec![index];
        self.run_for_tool(Command::Delete);
        self.add(objects);
        Ok(())
    }
}

/// Objects that can be placed, without those that look like one before them.
fn different(document: &Document) -> Vec<&Object> {
    let mut found: Vec<&Object> = Vec::new();
    for object in document.objects.iter().filter(|o| Thing::can_be(o)) {
        let look = |o: &Object| (o.shape, o.piece, o.material, o.color.map(f32::to_bits));
        let same = |known: &&Object| {
            look(known) == look(object)
                && known.model == object.model
                && known.mesh == object.mesh
                && known.scale == object.scale
        };
        if !found.iter().any(same) {
            found.push(object);
            if found.len() == LISTED {
                break;
            }
        }
    }
    found
}

/// How much there is, or why there is nothing.
fn summary(generation: &Generation, made: &Made, document: &Document) -> String {
    if let Some(surface) = &generation.surface {
        let mut objects = document.objects.iter();
        match objects.find(|object| object.name == *surface) {
            None => return format!("There is no {surface} in the scene to stand on."),
            Some(object) if !can_hold(object) => {
                return format!(
                    "Nothing can stand on {surface}. It is hidden, it moves, or it is a plant."
                );
            }
            Some(_) => {}
        }
    }
    let thinned = made
        .thinned
        .iter()
        .filter_map(|&n| generation.layers.get(n));
    let thinned: Vec<_> = thinned.map(|layer| layer.name.as_str()).collect();
    match (made.objects.len(), &thinned[..]) {
        (0, _) => "Nothing is placed. The box has to go through something that doesn't move and is no plant.".into(),
        (count, []) => format!("{count} placed"),
        (count, names) => format!(
            "{count} placed. {} would be too many, so there are fewer. Make the box smaller.",
            names.join(", ")
        ),
    }
}

pub fn shortened(name: &str) -> String {
    match name.chars().count() {
        ..=20 => name.into(),
        _ => name.chars().take(19).chain(['…']).collect(),
    }
}

/// Explains what is inside when the mouse is over it.
fn about<R>(ui: &mut Ui, text: &str, content: impl FnOnce(&mut Ui) -> R) {
    ui.scope(content).response.on_hover_text(text);
}

/// A smallest and a largest number.
fn range(ui: &mut Ui, name: &str, value: &mut [f32; 2], usual: [f32; 2], limits: [f32; 2]) {
    let before = *value;
    let speed = f64::from((limits[1] - limits[0]) / 500.0).clamp(0.01, 0.5);
    let reset = property(ui, name, *value != usual, |ui| {
        let width = (ui.available_width() - 3.0) / 2.0;
        for end in &mut *value {
            let field = DragValue::new(end)
                .speed(speed)
                .range(limits[0]..=limits[1])
                .custom_formatter(|number, _| short_number(number));
            number_field(ui, None, width, field);
        }
    });
    // The end that was changed takes the other one along.
    if value[0] > value[1] {
        let changed = usize::from(value[0] == before[0]);
        *value = [value[changed]; 2];
    }
    if reset {
        *value = usual;
    }
}

/// The numbers of a layer.
fn rules(ui: &mut Ui, layer: &mut Layer) {
    let usual = Layer::default();
    let limits = |[low, high]: [f32; 2]| low..=high;
    about(
        ui,
        "How many there are on 100 square meters, at most",
        |ui| {
            let (value, usual) = (&mut layer.density, usual.density);
            number(ui, "Density", value, usual, limits(DENSITY), true);
        },
    );
    about(
        ui,
        "The least distance between two of them, in meters",
        |ui| {
            let (value, usual) = (&mut layer.spacing, usual.spacing);
            number(ui, "Spacing", value, usual, limits(DISTANCE), true);
        },
    );
    about(
        ui,
        "The least distance to objects of the layers above this one, in meters",
        |ui| {
            let (value, usual) = (&mut layer.clearance, usual.clearance);
            number(ui, "Clearance", value, usual, limits(DISTANCE), true);
        },
    );
    about(
        ui,
        "The smallest and the largest, compared with the object itself",
        |ui| range(ui, "Size", &mut layer.size, usual.size, SIZE),
    );
    about(
        ui,
        "How steep the ground can be, in degrees. 0 is level, and 90 is a wall",
        |ui| range(ui, "Slope", &mut layer.slope, usual.slope, SLOPE),
    );
    about(ui, "How high the ground can be, in meters", |ui| {
        range(ui, "Height", &mut layer.height, usual.height, HEIGHT);
    });
    about(
        ui,
        "How much of the ground has any. Less than 1 leaves patches",
        |ui| {
            let (value, usual) = (&mut layer.coverage, usual.coverage);
            number(ui, "Coverage", value, usual, 0.0..=1.0, false);
        },
    );
    if layer.coverage < 1.0 {
        about(ui, "How large those patches are, in meters", |ui| {
            let (value, usual) = (&mut layer.patch, usual.patch);
            number(ui, "Patches", value, usual, limits(PATCH), true);
        });
    }
    about(ui, "How much it leans with the ground", |ui| {
        number(ui, "Lean", &mut layer.lean, usual.lean, 0.0..=1.0, false);
    });
    about(ui, "How deep it stands in the ground, in meters", |ui| {
        let reset = property(ui, "Sink", layer.sink != usual.sink, |ui| {
            let field = DragValue::new(&mut layer.sink)
                .speed(0.01)
                .range(limits(SINK));
            let field = field.custom_formatter(|number, _| short_number(number));
            number_field(ui, None, ui.available_width(), field);
        });
        if reset {
            layer.sink = usual.sink;
        }
    });
    about(ui, "Turned at random around the upright axis", |ui| {
        property(ui, "Turned", false, |ui| {
            check(ui, &mut layer.turn, "");
        });
    });
    about(
        ui,
        "Its front looks downhill, more or less. For things such as cliffs, whose back is open",
        |ui| {
            property(ui, "Downhill", false, |ui| {
                check(ui, &mut layer.downhill, "");
            });
        },
    );
    about(ui, "Other objects collide with it in the game", |ui| {
        property(ui, "Solid", false, |ui| {
            check(ui, &mut layer.solid, "");
        });
    });
}
