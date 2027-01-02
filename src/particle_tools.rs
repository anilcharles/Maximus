//! What AI tools can do with smoke, fire, rain and the like.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    document::Object,
    editor::Editor,
    particle_settings::{Kind, ParticleSettings},
    tools::{Outcome, find, needs_editing, shown},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeParticles {
    /// The name of an object with the shape smoke, fire, sparks, dust, rain or snow.
    object: String,
    /// When they come: steady, once, repeat, or script, which is when a script calls burst().
    timing: Option<String>,
    /// How many come at once if they aren't steady, from 1 to 50000. The object's power multiplies it.
    burst: Option<f32>,
    /// Seconds between two bursts with repeat, from 0.05 to 600.
    every: Option<f32>,
    /// After how many seconds the first ones come, up to 600.
    start: Option<f32>,
    /// How many times as long as usual each one lasts, from 0.1 to 10.
    lifetime: Option<f32>,
    /// How many times as large as usual each one is, from 0.05 to 20.
    size: Option<f32>,
    /// From 0 for straight up (along the object's own y) to 1 for all sides, as in an explosion.
    spread: Option<f32>,
    /// How much they are pulled down, from -2 to 4. 1 is like a stone, and less than 0 rises.
    weight: Option<f32>,
    /// How quickly air slows them down and the wind takes them along, from 0 to 20.
    drag: Option<f32>,
    /// How far air whirls them around, in meters, up to 5.
    swirl: Option<f32>,
    /// What they do where they hit something: pass, bounce, stay or vanish. Rain that vanishes splashes, and
    /// snow that stays melts after some seconds.
    on_hit: Option<String>,
    /// How much of their speed they keep when they bounce, from 0 to 1.
    bounce: Option<f32>,
    /// How long the line behind each one is, in seconds, up to 2.
    trail: Option<f32>,
    /// How bright the light is that they throw on what is around them, up to 1000, where 8 is a usual lamp.
    light: Option<f32>,
    /// The color that they have in the end, red, green and blue from 0 to 1. null for the same as at first.
    #[serde(default, deserialize_with = "given")]
    #[schemars(with = "Option<[f32; 3]>")]
    end_color: Option<Option<[f32; 3]>>,
    /// How many times as large as at first each one is in the end, from 0 to 10.
    end_size: Option<f32>,
    /// How much of each one can still be seen in the end, from 0 to 1.
    end_opacity: Option<f32>,
    /// For rain and snow: they fall around the camera wherever it is, and the scale says how far. Without it,
    /// they only fall in the object's box.
    around_camera: Option<bool>,
    /// For smoke and fire: air that really flows and curls, instead of soft balls. With a graphics card that
    /// traces rays, it goes around what is in its way. Only the four nearest to the camera, and not in Path
    /// Traced. Then burst, trail, end_size, end_opacity, on_hit and bounce do nothing.
    volume: Option<bool>,
    /// How many times as fine as usual a volume is, from 0.25 to 2. 2 takes about eight times as long.
    detail: Option<f32>,
    /// For rain and snow around the camera: surfaces below the sky get wet, or snow comes to lie on them.
    settles: Option<bool>,
}

/// So that null is something else than nothing.
fn given<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Option<Option<[f32; 3]>>, D::Error> {
    Option::deserialize(from).map(Some)
}

pub fn change_particles(editor: &mut Editor, given: ChangeParticles) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let place = find(editor, &given.object)?;
    let mut object = editor.document.objects[place].clone();
    let name = &given.object;
    let kind = object.shape.particles();
    let kind = kind.ok_or_else(|| format!("{name:?} has no particles."))?;
    let mut new = object.particle_settings().unwrap_or_default();
    let only_come_out = [
        ("timing", given.timing.is_some()),
        ("burst", given.burst.is_some()),
        ("every", given.every.is_some()),
        ("start", given.start.is_some()),
        ("lifetime", given.lifetime.is_some()),
        ("spread", given.spread.is_some()),
        ("bounce", given.bounce.is_some()),
        ("trail", given.trail.is_some()),
        ("light", given.light.is_some()),
        ("end_color", given.end_color.is_some()),
        ("end_size", given.end_size.is_some()),
        ("end_opacity", given.end_opacity.is_some()),
    ];
    let only_fall = [
        ("weight", given.weight.is_some()),
        ("drag", given.drag.is_some()),
        ("swirl", given.swirl.is_some()),
        ("on_hit", given.on_hit.is_some()),
    ];
    let useless = [
        (kind.fills(), &only_come_out[..]),
        (kind == Kind::Dust, &only_fall[..]),
        (
            !kind.falls(),
            &[
                ("around_camera", given.around_camera.is_some()),
                ("settles", given.settles.is_some()),
            ],
        ),
    ];
    if (given.volume.is_some() || given.detail.is_some())
        && !matches!(kind, Kind::Smoke | Kind::Fire)
    {
        return Err("Only smoke and fire can be a volume.".into());
    }
    let mut useless =
        (useless.iter().filter(|(is_useless, _)| *is_useless)).flat_map(|(_, all)| *all);
    if let Some((useless, _)) = useless.find(|(_, is_given)| *is_given) {
        let kind = object.shape.name().to_lowercase();
        return Err(format!("{useless} does nothing for {kind}."));
    }
    let wrong = |error: serde_json::Error| error.to_string();
    if let Some(timing) = given.timing {
        new.timing = serde_json::from_value(timing.into()).map_err(wrong)?;
    }
    if let Some(on_hit) = given.on_hit {
        new.on_hit = serde_json::from_value(on_hit.into()).map_err(wrong)?;
    }
    for (value, given) in [
        (&mut new.burst, given.burst),
        (&mut new.every, given.every),
        (&mut new.start, given.start),
        (&mut new.lifetime, given.lifetime),
        (&mut new.size, given.size),
        (&mut new.spread, given.spread),
        (&mut new.weight, given.weight),
        (&mut new.drag, given.drag),
        (&mut new.swirl, given.swirl),
        (&mut new.bounce, given.bounce),
        (&mut new.trail, given.trail),
        (&mut new.light, given.light),
        (&mut new.end_size, given.end_size),
        (&mut new.end_opacity, given.end_opacity),
        (&mut new.detail, given.detail),
    ] {
        *value = given.unwrap_or(*value);
    }
    new.end_color = given.end_color.unwrap_or(new.end_color);
    new.around_camera = given.around_camera.unwrap_or(new.around_camera);
    new.volume = given.volume.unwrap_or(new.volume);
    new.settles = given.settles.unwrap_or(new.settles);
    object.particles = Some(new);
    object.check()?;
    let answer = shown_particles(&object).unwrap_or_default();
    editor.document.objects[place] = object;
    Ok(Outcome::Done(format!("Changed {}", given.object), answer))
}

/// How its particles behave. Nothing for other objects.
pub fn shown_particles(object: &Object) -> Option<Value> {
    let settings: ParticleSettings = object.particle_settings()?;
    Some(shown(&settings))
}
