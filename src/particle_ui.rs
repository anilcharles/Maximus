//! How smoke, fire, rain and the like look in the inspector. particle_settings.rs says what can be set.

use egui::{Popup, Ui};

use crate::{
    document::Object,
    particle_settings::{self as limits, Kind, OnHit, ParticleSettings, Timing},
    widgets::{
        check, drop_button, flag, menu_item, property, section, soft, wide_color, wide_number,
    },
};

/// Room for the names.
const NAME: f32 = 84.0;

const TIMINGS: [(&str, Timing, &str); 4] = [
    ("Steady", Timing::Steady, "All the time"),
    ("Once", Timing::Once, "All at once"),
    ("Repeat", Timing::Repeat, "All at once, again and again"),
    ("By Script", Timing::Script, "With burst() in a script"),
];
const ON_HIT: [(&str, OnHit, &str); 4] = [
    ("Go Through", OnHit::Pass, "Nothing stops them"),
    ("Bounce", OnHit::Bounce, "And lie still in the end"),
    ("Stay", OnHit::Stay, "Where they hit"),
    ("Vanish", OnHit::Vanish, "Drops splash"),
];

/// The name, the value, what is usual, the limits, whether small values need more room, and what it is.
type Row<'a> = (&'a str, &'a mut f32, f32, [f32; 2], bool, &'a str);

fn rows<const COUNT: usize>(ui: &mut Ui, rows: [Row; COUNT]) {
    for (name, value, usual, [low, high], fine, about) in rows {
        let row = ui.scope(|ui| wide_number(ui, name, NAME, value, usual, low..=high, fine));
        row.response.on_hover_text(about);
    }
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    usual: T,
    all: &[(&str, T, &str)],
) {
    let reset = property(ui, name, *value != usual, |ui| {
        let shown = all.iter().find(|(_, known, _)| known == value);
        Popup::menu(&drop_button(ui, shown.map_or("", |(name, ..)| name))).show(|ui| {
            for (name, other, about) in all {
                if menu_item(ui, name, about, other == value, true) {
                    *value = *other;
                }
            }
        });
    });
    if reset {
        *value = usual;
    }
}

/// The sections below the color and the amount. `has_rays` says if this computer finds what particles hit.
pub fn particle_sections(ui: &mut Ui, object: &mut Object, has_rays: bool) {
    let (Some(kind), Some(known)) = (object.shape.particles(), object.particle_settings()) else {
        return;
    };
    let usual = ParticleSettings::new(kind);
    let mut new = known;
    let can_flow = matches!(kind, Kind::Smoke | Kind::Fire);
    let flows = can_flow && known.volume;
    section(ui, "Particles", |ui| {
        if can_flow {
            flag(ui, "Volume", &mut new.volume, usual.volume);
            ui.label(soft(match new.volume {
                true => {
                    "Air that really flows: it curls, and goes around what is in its way. The four \
                     nearest are drawn like that, and Path Traced shows particles."
                }
                false => "Soft balls. With Volume, it is air that really flows, which costs more.",
            }));
        }
        rows(
            ui,
            [(
                "Size",
                &mut new.size,
                usual.size,
                limits::SIZE,
                true,
                "How many times as large as usual each one is",
            )],
        );
        if flows {
            let about = "How fine it is. 2 takes about eight times as long as 1";
            let (detail, usual) = (&mut new.detail, usual.detail);
            rows(ui, [("Detail", detail, usual, limits::DETAIL, true, about)]);
        }
        if kind.fills() {
            if kind != Kind::Dust {
                flag(
                    ui,
                    "Follow View",
                    &mut new.around_camera,
                    usual.around_camera,
                );
                ui.label(soft(match new.around_camera {
                    true => "Falls around the camera wherever it is. The scale says how far.",
                    false => "Falls only in its box.",
                }));
                if new.around_camera {
                    flag(ui, "Settle", &mut new.settles, usual.settles);
                    ui.label(soft(match (new.settles, kind) {
                        (true, Kind::Snow) => {
                            "Snow comes to lie on all that faces up and has nothing above it."
                        }
                        (true, _) => "All below the sky gets wet, with puddles where it is level.",
                        (false, _) => "Leaves the ground as it is.",
                    }));
                    if new.settles && !has_rays {
                        ui.label(soft(
                            "This graphics card can't trace rays, so here it gets below roofs too.",
                        ));
                    }
                }
            }
            return;
        }
        rows(
            ui,
            [
                (
                    "Lifetime",
                    &mut new.lifetime,
                    usual.lifetime,
                    limits::LIFETIME,
                    true,
                    "How many times as long as usual each one lasts",
                ),
                (
                    "Light",
                    &mut new.light,
                    usual.light,
                    limits::LIGHT,
                    true,
                    "How bright it lights what is around it, as the Power of a lamp",
                ),
            ],
        );
        if !flows {
            rows(
                ui,
                [
                    (
                        "Trail",
                        &mut new.trail,
                        usual.trail,
                        limits::TRAIL,
                        true,
                        "How long the line behind each one is, in seconds",
                    ),
                    (
                        "End Size",
                        &mut new.end_size,
                        usual.end_size,
                        limits::END_SIZE,
                        true,
                        "How many times as large as at first each one is in the end",
                    ),
                    (
                        "End Opacity",
                        &mut new.end_opacity,
                        usual.end_opacity,
                        limits::PART,
                        false,
                        "How much of each one can still be seen in the end",
                    ),
                ],
            );
        }
        property(ui, "End Color", false, |ui| {
            let mut on = new.end_color.is_some();
            if check(ui, &mut on, "").changed() {
                new.end_color = on.then_some(object.color);
            }
        });
        if let Some(end) = &mut new.end_color {
            wide_color(ui, "", NAME, end, object.color);
        }
    });
    if !kind.fills() {
        section(ui, "Timing", |ui| {
            choice(ui, "Come", &mut new.timing, usual.timing, &TIMINGS);
            if new.timing != Timing::Steady && !flows {
                rows(
                    ui,
                    [(
                        "Burst",
                        &mut new.burst,
                        usual.burst,
                        limits::BURST,
                        true,
                        "How many come at once, with an Amount of 1",
                    )],
                );
            }
            if new.timing == Timing::Repeat {
                let about = "How many seconds are between two bursts";
                let (every, usual) = (&mut new.every, usual.every);
                rows(ui, [("Every", every, usual, limits::EVERY, true, about)]);
            }
            if new.timing != Timing::Script {
                let about = "After how many seconds the first ones come";
                let (start, usual) = (&mut new.start, usual.start);
                rows(ui, [("Start", start, usual, limits::SECONDS, true, about)]);
            }
        });
    }
    if kind != Kind::Dust {
        section(ui, "Movement", |ui| {
            if !kind.fills() {
                let about = "0 is straight up, and 1 to all sides. Turn the object for another way";
                let (spread, usual) = (&mut new.spread, usual.spread);
                rows(ui, [("Spread", spread, usual, limits::PART, false, about)]);
            }
            rows(
                ui,
                [
                    (
                        "Weight",
                        &mut new.weight,
                        usual.weight,
                        limits::WEIGHT,
                        false,
                        "How much they are pulled down. Less than 0 lets them rise",
                    ),
                    (
                        "Air Drag",
                        &mut new.drag,
                        usual.drag,
                        limits::DRAG,
                        true,
                        "How quickly air slows them down",
                    ),
                    (
                        "Swirl",
                        &mut new.swirl,
                        usual.swirl,
                        limits::SWIRL,
                        true,
                        "How far air whirls them around, in meters",
                    ),
                ],
            );
        });
        section(ui, "Collision", |ui| {
            if flows {
                ui.label(soft(match has_rays {
                    true => "It goes around what is solid, but not around leaves and what glows.",
                    false => {
                        "This graphics card can't trace rays, so here it goes through everything."
                    }
                }));
                return;
            }
            choice(ui, "On Hit", &mut new.on_hit, usual.on_hit, &ON_HIT);
            if new.on_hit == OnHit::Bounce {
                let about = "How much of their speed they keep";
                let (bounce, usual) = (&mut new.bounce, usual.bounce);
                rows(ui, [("Bounce", bounce, usual, limits::PART, false, about)]);
            }
            if new.on_hit != OnHit::Pass && !has_rays {
                ui.label(soft(
                    "This graphics card can't trace rays, so here they go through everything.",
                ));
            }
        });
    }
    if new != known {
        object.particles = Some(new);
    }
}
