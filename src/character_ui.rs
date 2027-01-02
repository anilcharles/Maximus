//! How characters look in the inspector, and what the editor does with their animations while nothing
//! plays. characters.rs has the rest.

use std::path::{Path, PathBuf};

use egui::{Frame, Margin, Popup, PopupCloseBehavior, ScrollArea, TextEdit, Ui};

use crate::{
    characters::{Animator, Cast, SPEEDS, STARTS},
    cloth::{self, Kind, Loose},
    code_editor::CodeAct,
    document::Object,
    editor::{Command, Editor, Level, Play},
    faces::{self, Face},
    file_assets::{FileKind, full_path},
    icons,
    widgets::{
        Look, Section, choices, drop_button, icon_button, is_searching, menu_item, menu_line,
        number, property, section, soft, wide_button, wide_flag,
    },
};

/// What the menus and the inspector call having nothing to play.
const NONE: &str = "None";

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The name of a bone without the prefix that all bones of a file have.
fn short_bone(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl Editor {
    /// Whether characters move in the viewport although nothing plays.
    pub fn is_previewing_characters(&self) -> bool {
        self.character_time.is_some() && self.play == Play::Stopped
    }

    pub fn preview_characters(&mut self, on: bool) {
        if on && self.play == Play::Stopped {
            self.character_time = Some(0.0);
            self.still = false;
        } else {
            self.character_time = None;
        }
    }

    /// Takes what a file has for these objects into them. Answers with the new names, or with what is
    /// wrong, and then nothing is changed.
    pub fn add_animations(
        &mut self,
        objects: &[usize],
        path: &Path,
    ) -> Result<Vec<String>, String> {
        let path = full_path(path)?;
        self.library.load_animations(&path)?;
        let mut document = self.document.clone();
        document.add_file(FileKind::Model, &path);
        let mut added = Vec::new();
        for &index in objects {
            let object = document.objects.get_mut(index).ok_or("No such object.")?;
            let Some(before) = self.library.cast(object) else {
                return Err(format!("{:?} has no skeleton to animate.", object.name));
            };
            let animator = object.animator.get_or_insert_default();
            if object.model.as_ref() == Some(&path) || animator.files.contains(&path) {
                return Err(format!(
                    "{:?} has the animations of {} already.",
                    object.name,
                    file_name(&path)
                ));
            }
            animator.files.push(path.clone());
            let after = self.library.cast(object).unwrap_or_else(|| before.clone());
            let new = after.names().split_off(before.clips.len());
            if new.is_empty() {
                return Err(format!(
                    "The animations of {} are for another skeleton: none of their bones are in {:?}.",
                    file_name(&path),
                    object.name
                ));
            }
            if before.clips.is_empty()
                && let Some(animator) = &mut object.animator
            {
                animator.clip = after.usual();
            }
            for name in new {
                if !added.iter().any(|known| known == name) {
                    added.push(name.to_owned());
                }
            }
        }
        self.document = document;
        Ok(added)
    }

    /// The selected objects that can play animations.
    pub fn selected_characters(&self) -> Vec<usize> {
        let selected = self.selected.iter().copied();
        let has_bones = |index: &usize| {
            let object = self.document.objects.get(*index);
            object.is_some_and(|object| self.library.cast(object).is_some())
        };
        selected.filter(has_bones).collect()
    }

    /// Adds a file that somebody chose to the selected characters.
    pub fn add_animation_file(&mut self, path: &Path) {
        let characters = self.selected_characters();
        if characters.is_empty() {
            self.fail("Select a character first, then add animations to it.".into());
            return;
        }
        // Like every other file, it is in the assets from now on.
        match self.import_file(path) {
            Ok(_) => self.give_animations(&characters, path),
            Err(error) => self.fail(error),
        }
    }

    /// Adds a file in the assets to characters.
    pub fn give_animations(&mut self, characters: &[usize], path: &Path) {
        match self.add_animations(characters, path) {
            Ok(names) => {
                let text = format!("Added {} from {}", names.join(", "), path.display());
                self.say(Level::Info, text);
            }
            Err(error) => self.fail(error),
        }
    }

    /// The inspector's section for what holds an object. Nothing if there is no character, and nothing
    /// holds it.
    pub fn attached_section(&mut self, ui: &mut Ui, index: usize, object: &mut Object) {
        if !object.can_be_attached() {
            return;
        }
        let others = self.document.objects.iter().enumerate();
        let characters = others.filter(|(other, character)| {
            // Every character has one, and asking for it is quick.
            let has_bones = || {
                character.animator.is_some()
                    && (self.library.cast(character)).is_some_and(|cast| cast.rig.bends)
            };
            *other != index && character.attached.is_none() && has_bones()
        });
        let characters: Vec<_> = characters.map(|(_, other)| other.name.clone()).collect();
        if characters.is_empty() && object.attached.is_none() {
            return;
        }
        // To which bone of whom, and if it goes there.
        let mut wanted: Option<(String, String, bool)> = None;
        let attached = object.attached.clone();
        let summary = attached.as_ref().map(|own| own.to.clone());
        let section = Section {
            summary: summary.as_deref().unwrap_or(NONE),
            quiet: attached.is_none(),
            owner: index,
            ..Section::new("Attached")
        };
        section.show(ui, |ui| {
            property(ui, "To", false, |ui| {
                let name = attached.as_ref().map_or(NONE, |own| &own.to);
                let button = drop_button(ui, name).on_hover_text(
                    "A character that holds or wears this. It stays with one of its bones, whatever \
                     the character does",
                );
                Popup::menu(&button).show(|ui| {
                    if menu_item(ui, NONE, "", attached.is_none(), true) {
                        object.attached = None;
                    }
                    menu_line(ui);
                    for name in &characters {
                        let chosen = attached.as_ref().is_some_and(|own| own.to == *name);
                        if menu_item(ui, name, "", chosen, true) && !chosen {
                            let bone = self.usual_bone(name);
                            wanted = Some((name.clone(), bone, false));
                        }
                    }
                });
            });
            let Some(own) = &attached else {
                return;
            };
            let mut owners = self.document.objects.iter();
            let owner = owners.find(|other| other.name == own.to);
            let Some(cast) = owner.and_then(|owner| self.library.cast(owner)) else {
                ui.label(soft(format!("There is no character {:?} any more.", own.to)));
                return;
            };
            property(ui, "Bone", false, |ui| {
                let button = drop_button(ui, short_bone(&own.bone));
                Popup::menu(&button).show(|ui| {
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for bone in &cast.rig.bones {
                            let chosen = bone.name == own.bone;
                            if menu_item(ui, short_bone(&bone.name), "", chosen, true) {
                                wanted = Some((own.to.clone(), bone.name.clone(), false));
                            }
                        }
                    });
                });
            });
            if cast.rig.find(&own.bone).is_none() {
                ui.label(soft("The character has no such bone.".to_owned()));
            }
            let width = ui.available_width();
            let button = wide_button(ui, icons::PIN, "Move to the Bone", false, width);
            let button = button.on_hover_text(
                "Puts it right where the bone is. Then move and turn it until it fits",
            );
            if button.clicked() {
                wanted = Some((own.to.clone(), own.bone.clone(), true));
            }
        });
        if let Some((to, bone, at_bone)) = wanted {
            // The object here has changes that the document doesn't know yet.
            let mut document = self.document.clone();
            document.objects[index] = object.clone();
            match self
                .library
                .attach(&mut document, index, &to, &bone, at_bone)
            {
                Ok(()) => *object = document.objects.swap_remove(index),
                Err(error) => self.fail(error),
            }
        }
    }

    /// The bone that most things are attached to.
    fn usual_bone(&self, character: &str) -> String {
        let mut objects = self.document.objects.iter();
        let cast = objects
            .find(|object| object.name == character)
            .and_then(|object| self.library.cast(object));
        let Some(cast) = cast else {
            return String::new();
        };
        let hand = ["RightHand", "Hand_R", "hand.R"];
        let hand = hand.iter().find_map(|name| cast.rig.find(name));
        let bone = cast.rig.bones.get(hand.unwrap_or(0));
        bone.map_or(String::new(), |bone| bone.name.clone())
    }

    /// The inspector's section for what a character plays. Nothing for other objects.
    pub fn character_section(&mut self, ui: &mut Ui, index: usize, object: &mut Object) {
        let Some(cast) = self.library.cast(object) else {
            return;
        };
        let usual = Animator::default();
        let mut animator = object.animator.clone().unwrap_or_default();
        section(ui, "Animation", |ui| {
            let playing = cast.find(&animator.clip);
            property(ui, "Plays", false, |ui| {
                let name = match playing {
                    Some(clip) => &clip.name,
                    None if animator.clip.is_empty() => NONE,
                    None => "Missing",
                };
                let button = drop_button(ui, name);
                Popup::menu(&button).show(|ui| {
                    if menu_item(ui, NONE, "", animator.clip.is_empty(), true) {
                        animator.clip.clear();
                    }
                    if !cast.clips.is_empty() {
                        menu_line(ui);
                    }
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for clip in &cast.clips {
                            let length = format!("{:.1} s", clip.animation.length);
                            let chosen = animator.clip == clip.name;
                            if menu_item(ui, &clip.name, &length, chosen, true) {
                                animator.clip.clone_from(&clip.name);
                            }
                        }
                    });
                });
            });
            if playing.is_none() && !animator.clip.is_empty() {
                let text = format!("It has no animation {:?} any more.", animator.clip);
                ui.label(soft(text));
            }
            if let Some(clip) = playing {
                number(ui, "Speed", &mut animator.speed, usual.speed, SPEEDS, false);
                wide_flag(ui, "Loop", 100.0, &mut animator.repeats, usual.repeats);
                let longest = clip.animation.length.max(animator.start);
                let longest = longest.clamp(0.1, *STARTS.end());
                let row = ui.scope(|ui| {
                    number(ui, "Start", &mut animator.start, 0.0, 0.0..=longest, false);
                });
                row.response.on_hover_text(
                    "How far into the animation it starts, in seconds, so that a crowd doesn't move \
                     as one",
                );
            }
            if cast.rig.bends && !cast.clips.is_empty() {
                let row = ui.scope(|ui| {
                    wide_flag(
                        ui,
                        "Moves Object",
                        100.0,
                        &mut animator.carries,
                        usual.carries,
                    );
                });
                row.response.on_hover_text(
                    "In a game with a script, the object goes where its animation goes, as fast as its \
                     steps, and stops at walls. Also called root motion",
                );
                let row = ui.add_enabled_ui(!animator.carries, |ui| {
                    wide_flag(
                        ui,
                        "In Place",
                        100.0,
                        &mut animator.in_place,
                        usual.in_place,
                    );
                });
                row.response
                    .on_hover_text(
                        "Leaves out the way that the animation itself goes over the ground, because a \
                         script or a clip moves the object",
                    )
                    .on_disabled_hover_text("The object already goes where the animation goes");
            }
            if cast.legs.is_some() {
                let row = ui.scope(|ui| {
                    wide_flag(
                        ui,
                        "Feet on Ground",
                        100.0,
                        &mut animator.stands,
                        usual.stands,
                    );
                });
                row.response.on_hover_text(
                    "In a game with a script, its feet stand on slopes and steps, and its knees bend \
                     for that",
                );
            }
            if !cast.limbs.is_empty() {
                let row = ui.scope(|ui| {
                    wide_flag(
                        ui,
                        "Collapses",
                        100.0,
                        &mut animator.collapses,
                        usual.collapses,
                    );
                });
                row.response.on_hover_text(
                    "When it dies in the game, its body falls. Switched off, it never falls: enemies \
                     vanish, and the player starts again at once",
                );
            }
            if cast.rig.bends && !cast.clips.is_empty() {
                let reset = property(ui, "Footsteps", animator.steps.is_some(), |ui| {
                    let row = ui.scope(|ui| {
                        if let Some(id) = self.choose_sound(ui, animator.steps, &[]) {
                            animator.steps = Some(id);
                        }
                    });
                    row.response.on_hover_text(
                        "Plays each time a foot lands. In a Sound Cue, the parameter Ground gets the \
                         name of the material under the foot",
                    );
                });
                if reset {
                    animator.steps = None;
                }
            }
            let mut gone = None;
            for (place, file) in animator.files.iter().enumerate() {
                property(ui, if place == 0 { "Files" } else { "" }, false, |ui| {
                    let room = (ui.available_width() - 34.0).max(20.0);
                    let name = egui::Label::new(soft(file_name(file))).truncate();
                    ui.add_sized([room, 22.0], name)
                        .on_hover_text(file.display().to_string());
                    let hint = "Take the animations of this file off";
                    if icon_button(ui, icons::CLOSE, hint, Look::Plain, true).clicked() {
                        gone = Some(place);
                    }
                });
            }
            if let Some(place) = gone {
                animator.files.remove(place);
            }
            if is_searching(ui) {
                return;
            }
            Frame::new()
                .inner_margin(Margin::symmetric(0, 4))
                .show(ui, |ui| {
                    self.character_buttons(ui, !cast.clips.is_empty());
                    if cast.rig.bends && !self.document.is_player(object) {
                        ui.add_space(4.0);
                        self.player_button(ui, index);
                    }
                });
        });
        if cast.rig.bends {
            loose_section(ui, &cast, &mut animator.loose);
        }
        if !cast.rig.face.shapes.is_empty() {
            face_section(ui, &cast.rig.face, &mut animator);
        }
        if object.animator.as_ref() != Some(&animator)
            && (object.animator.is_some() || animator != usual)
        {
            let lost_files = object
                .animator
                .as_ref()
                .is_some_and(|before| before.files.len() > animator.files.len());
            object.animator = animator.kept(&cast.rig);
            // What played was from the file that is gone.
            if lost_files
                && let Some(cast) = self.library.cast(object)
                && let Some(animator) = &mut object.animator
                && cast.find(&animator.clip).is_none()
            {
                animator.clip = cast.usual();
            }
        }
    }

    fn player_button(&mut self, ui: &mut Ui, index: usize) {
        let width = ui.available_width() - 12.0;
        let button = wide_button(ui, icons::PILOT, "Make It the Player", false, width);
        let button = button.on_hover_text(
            "In the game, W A S D moves it, Shift runs and Space jumps, or a controller does it, and the camera follows. It \
             uses its animations with idle, walk, run and jump in their names",
        );
        if button.clicked() {
            self.commands
                .push(Command::Code(CodeAct::MakePlayer(index)));
        }
    }

    fn character_buttons(&mut self, ui: &mut Ui, has_animations: bool) {
        let width = (ui.available_width() - 18.0) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let follows = self.previewed_clip().is_some();
            let is_on = self.is_previewing_characters() && !follows;
            let can = has_animations && self.play == Play::Stopped && !follows;
            ui.add_enabled_ui(can, |ui| {
                let (icon, text) = match is_on {
                    true => (icons::STOP, "Stop"),
                    false => (icons::PLAY, "Preview"),
                };
                let button = wide_button(ui, icon, text, false, width)
                    .on_hover_text("Lets all particles and characters move in the viewport, without the game")
                    .on_disabled_hover_text(match follows {
                        true => "Characters move with the clip in the Animation tab while it is open",
                        false => "There is nothing to preview now",
                    });
                if button.clicked() {
                    self.commands.push(Command::PreviewCharacters);
                }
            });
            let button = wide_button(ui, icons::PLUS, "Add File", false, width);
            let button = button.on_hover_text(
                "Adds the animations of other .glb, .gltf or .fbx files with the same bones, such as \
                 those from Mixamo",
            );
            Popup::menu(&button).show(|ui| {
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for known in self.document.files_of_kind(FileKind::Model) {
                        let read = self.library.asset(&known.file);
                        let moves = read.is_some_and(|read| !read.animations.is_empty());
                        if moves && menu_item(ui, &known.name, "From Assets", false, true) {
                            let add = Command::AddAnimations(known.file.clone());
                            self.commands.push(add);
                        }
                    }
                });
                // Below the list, so that it is in sight however many there are.
                if menu_item(ui, "Import…", "", false, true) {
                    self.commands.push(Command::ChooseAnimations);
                }
            });
        });
    }
}

/// What a part is called. Few files have parts without a name.
pub fn part_name(name: &str) -> &str {
    if name.is_empty() { "Unnamed" } else { name }
}

/// The inspector's section for the shapes of a face.
fn face_section(ui: &mut Ui, face: &Face, animator: &mut Animator) {
    section(ui, "Face", |ui| {
        if face.can_blink() {
            let row = ui.scope(|ui| wide_flag(ui, "Blinks", 100.0, &mut animator.blinks, true));
            row.response.on_hover_text(
                "Its eyes blink every few seconds. To see it, press Preview or Play",
            );
        }
        let mut gone = None;
        for (name, strength) in &mut animator.face {
            let is_known = face.find(name).is_some();
            // Resetting one takes it off.
            let row = ui.scope(|ui| number(ui, name, strength, 0.0, faces::STRENGTHS, false));
            row.response.on_hover_text(match is_known {
                true => "How strong this is, in addition to what its animations do. 1 is as it was modelled",
                false => "The model has no such shape any more",
            });
            if *strength == 0.0 && !ui.ctx().egui_is_using_pointer() {
                gone = Some(name.clone());
            }
        }
        if let Some(name) = gone {
            animator.face.remove(&name);
        }
        if is_searching(ui) {
            return;
        }
        let left = face.shapes.iter();
        let left: Vec<_> = left
            .filter(|name| !animator.face.contains_key(*name))
            .collect();
        if left.is_empty() {
            return;
        }
        Frame::new()
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                let width = ui.available_width() - 12.0;
                let button = wide_button(ui, icons::PLUS, "Change the Face", false, width);
                let button = button.on_hover_text(
                    "Shapes that the model has, such as a smile. Blender calls them shape keys, and Unreal \
                     morph targets. Scripts change them with set_face, and let it talk with say",
                );
                let menu = Popup::menu(&button);
                let menu = menu.close_behavior(PopupCloseBehavior::CloseOnClickOutside);
                menu.show(|ui| {
                    let id = ui.scope_id().with("search");
                    let mut wanted: String = ui.data(|data| data.get_temp(id)).unwrap_or_default();
                    let field = TextEdit::singleline(&mut wanted).hint_text("Search");
                    ui.add(field.desired_width(220.0));
                    let plain = wanted.trim().to_lowercase();
                    ui.data_mut(|data| data.insert_temp(id, wanted));
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        let fits = |name: &&&String| name.to_lowercase().contains(&plain);
                        for name in left.iter().filter(fits) {
                            if menu_item(ui, name, "", false, true) {
                                animator.face.insert(name.to_string(), 1.0);
                            }
                        }
                    });
                });
            });
    });
}

/// The inspector's section for the parts of a character that swing.
fn loose_section(ui: &mut Ui, cast: &Cast, loose: &mut Vec<Loose>) {
    section(ui, "Cloth and Hair", |ui| {
        let mut gone = None;
        for (place, one) in loose.iter_mut().enumerate() {
            ui.push_id(place, |ui| {
                if place > 0 && !is_searching(ui) {
                    ui.add_space(6.0);
                }
                let usual = one.kind.usual(&one.part);
                property(ui, "Part", false, |ui| {
                    let room = (ui.available_width() - 34.0).max(20.0);
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(egui::vec2(room, 22.0), left, |ui| {
                        ui.set_min_width(room);
                        ui.add(egui::Label::new(part_name(&one.part)).truncate());
                    });
                    let hint = "Let this part follow the bones again";
                    if icon_button(ui, icons::CLOSE, hint, Look::Plain, true).clicked() {
                        gone = Some(place);
                    }
                });
                if !cast.parts.contains(&one.part) {
                    ui.label(soft("The model has no such part any more."));
                }
                property(ui, "Kind", false, |ui| {
                    let chosen = Kind::ALL.iter().position(|kind| *kind == one.kind);
                    let row = ui.scope(|ui| choices(ui, &Kind::ALL.map(Kind::name), chosen));
                    row.response.on_hover_text(
                        "Cloth is one sheet that is held at its top. Hair is many strips that are each \
                         held at their own top, and light acts on it as on hair",
                    );
                    if let Some(kind) = row.inner.map(|index| Kind::ALL[index])
                        && kind != one.kind
                    {
                        *one = kind.usual(&one.part);
                    }
                });
                let mut value = |name, value: &mut f32, usual, limits, hint| {
                    let row = ui.scope(|ui| number(ui, name, value, usual, limits, false));
                    row.response.on_hover_text(hint);
                };
                let parts = cloth::PARTS;
                value(
                    "Held",
                    &mut one.held,
                    usual.held,
                    cloth::HELD,
                    "How much of its height doesn't swing, from the top down",
                );
                value(
                    "Stiffness",
                    &mut one.stiffness,
                    usual.stiffness,
                    parts.clone(),
                    "How much it resists being bent. Silk has little, and leather a lot",
                );
                value(
                    "Shape",
                    &mut one.keeps_shape,
                    usual.keeps_shape,
                    parts.clone(),
                    "How much it goes back to how it was modelled, to keep a hairstyle",
                );
                value(
                    "Damping",
                    &mut one.damping,
                    usual.damping,
                    parts,
                    "How quickly it comes to rest",
                );
                value(
                    "Wind",
                    &mut one.wind,
                    usual.wind,
                    cloth::WINDS,
                    "How much the wind and the air that it moves through take it along",
                );
                value(
                    "Gap",
                    &mut one.gap,
                    usual.gap,
                    cloth::GAPS,
                    "How far it stays away from the body, in meters",
                );
            });
        }
        if let Some(place) = gone {
            loose.remove(place);
        }
        if is_searching(ui) {
            return;
        }
        let is_loose = |part: &&String| loose.iter().any(|one| one.part == **part);
        let left: Vec<_> = cast.parts.iter().filter(|part| !is_loose(part)).collect();
        if left.is_empty() {
            return;
        }
        Frame::new()
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                let width = ui.available_width() - 12.0;
                let button = wide_button(ui, icons::PLUS, "Let a Part Swing", false, width);
                let button = button.on_hover_text(
                    "Lets a cloak, a skirt or hair swing as the character moves and in the wind. Parts are told apart \
                     by their materials in the file of the model. To see it, press Preview or Play",
                );
                Popup::menu(&button).show(|ui| {
                    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for part in left {
                            let kind = Kind::of_name(part).unwrap_or_default();
                            if menu_item(ui, part_name(part), kind.name(), false, true) {
                                loose.push(kind.usual(part));
                            }
                        }
                    });
                });
            });
    });
}

/// The names of files for AI tools.
pub fn file_names(files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|file| file.display().to_string())
        .collect()
}
