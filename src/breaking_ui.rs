//! How an object breaks and explodes, in the inspector.

use egui::{Popup, Ui};

use crate::{
    destruction::can_break,
    document::{Body, Object, Shape},
    fracture::{Breaks, Substance},
    material_ui::{Choice, pick, wide_drop},
    widgets::{
        Room, Scale, check, drop_button, menu_item, property, short_number, soft, value_bar,
        value_bar_as,
    },
};

/// What is known about the pieces of an object: how many, if its surface has holes, and how many other objects
/// are one building with it, if it stands.
pub type Pieces = Option<(usize, bool, Option<usize>)>;

pub fn breaking_settings(ui: &mut Ui, object: &mut Object, pieces: Pieces, materials: &[Choice]) {
    if object.body == Body::None || !object.shape.has_material() || object.shape == Shape::Terrain {
        return;
    }
    if can_break(object) || object.breaks.is_some() {
        property(ui, "Breakable", false, |ui| {
            let mut breaks = object.breaks.is_some();
            let text = "Breaks into pieces in the game when something hits it hard, explodes near it, or it has \
                        to carry too much. Breakable objects that are fixed and touch each other hold together \
                        as one building";
            if check(ui, &mut breaks, "").on_hover_text(text).changed() {
                object.breaks = breaks.then(Breaks::default);
            }
        });
    }
    if let Some(breaks) = &mut object.breaks {
        property(ui, "Made Of", false, |ui| {
            let button = drop_button(ui, breaks.substance.name());
            let button =
                button.on_hover_text("How strong, stiff and heavy it is, and how it looks inside");
            Popup::menu(&button).show(|ui| {
                for substance in Substance::ALL {
                    if menu_item(
                        ui,
                        substance.name(),
                        "",
                        breaks.substance == substance,
                        true,
                    ) {
                        breaks.substance = substance;
                    }
                }
            });
        });
        let usual = Breaks::default();
        let automatic = Breaks {
            size: 0.0,
            ..*breaks
        }
        .piece_size();
        let reset = property(ui, "Piece Size", breaks.size != 0.0, |ui| {
            let words = |size: f32| match size < *Breaks::SIZES.start() {
                true => format!("Automatic, {} m", short_number(f64::from(automatic))),
                false => format!("{} m", short_number(f64::from(size))),
            };
            let scale = Scale {
                limits: 0.0..=3.0,
                room: Room::Even,
            };
            let bar = value_bar_as(ui, &mut breaks.size, scale, " m", None, &words);
            let bar = bar.on_hover_text("How large its pieces are. Small ones cost more time");
            if bar.changed() && breaks.size < *Breaks::SIZES.start() {
                breaks.size = 0.0;
            }
        });
        if reset {
            breaks.size = 0.0;
        }
        for (name, value, usual, limits, about) in [
            (
                "Strength",
                &mut breaks.strength,
                usual.strength,
                Breaks::STRENGTHS,
                "How many times as strong as usual for what it is made of",
            ),
            (
                "Joints",
                &mut breaks.joints,
                usual.joints,
                Breaks::JOINTS,
                "How strongly it holds on to what is beside it, compared with itself. Around 0.3, a part of a \
                 building falls and the rest stands. Near 1, one part pulls the next one down",
            ),
        ] {
            let reset = property(ui, name, *value != usual, |ui| {
                value_bar(ui, value, limits, name == "Strength", "", Some(usual))
                    .on_hover_text(about);
            });
            if reset {
                *value = usual;
            }
        }
        let reset = property(ui, "Inside", breaks.inside.is_some(), |ui| {
            let plain = Choice {
                id: 0,
                name: format!("Plain {}", breaks.substance.name()),
                picture: None,
            };
            let mut choices = vec![plain];
            choices.extend(materials.iter().cloned());
            let chosen = breaks.inside.unwrap_or(0);
            let known = choices.iter().find(|choice| choice.id == chosen);
            let button = wide_drop(ui, known.map_or("", |known| &known.name));
            let button = button.on_hover_text("The material that is seen where it broke");
            if let Some(id) = pick(ui, &button, &choices, Some(chosen)) {
                breaks.inside = Some(id).filter(|id| *id != 0);
            }
        });
        if reset {
            breaks.inside = None;
        }
        match pieces {
            _ if object.animator.is_some() || object.attached.is_some() => {
                ui.label(soft("What is animated or attached doesn't break."));
            }
            Some((count, has_holes, others)) => {
                let about = match others {
                    None => String::new(),
                    Some(0) => {
                        " It touches nothing else that is breakable and fixed, so it stands alone."
                            .into()
                    }
                    Some(1) => " One building with 1 other object.".into(),
                    Some(others) => format!(" One building with {others} other objects."),
                };
                ui.label(soft(format!("{count} pieces.{about}")));
                if has_holes {
                    ui.label(soft("Its surface has holes, so pieces may look hollow."));
                }
            }
            None => {}
        }
    }
    let reset = property(ui, "Explosion", object.explodes != 0.0, |ui| {
        let words = |radius: f32| match radius > 0.0 {
            true => format!("{} m", short_number(f64::from(radius))),
            false => "None".into(),
        };
        let scale = Scale {
            limits: 0.0..=20.0,
            room: Room::Even,
        };
        value_bar_as(ui, &mut object.explodes, scale, " m", Some(0.0), &words).on_hover_text(
            "How far its explosion reaches when something hits it in the game, or something else explodes \
             near it. Concrete breaks up to about half of that",
        );
    });
    if reset {
        object.explodes = 0.0;
    }
    if object.explodes > 0.0 {
        let usual = Object::new(Shape::Cube).explosion_damage;
        let damage = &mut object.explosion_damage;
        let reset = property(ui, "Damage", *damage != usual, |ui| {
            value_bar(ui, damage, 0.0..=500.0, false, "", Some(usual)).on_hover_text(
                "How much health its explosion takes from everything with a script in the middle of it, and less \
                 further away. Walls protect",
            );
        });
        if reset {
            object.explosion_damage = usual;
        }
    }
}
