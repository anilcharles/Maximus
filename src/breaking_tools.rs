//! What AI tools can do with objects that break and explode.

use glam::Vec3;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    destruction::can_break,
    document::{Body, Document, Object},
    editor::Editor,
    fracture::{Breaks, Substance},
    material_tools::{find_material, material_name},
    physics::{Physics, STEP},
    tools::{Outcome, find_all, needs_editing, shown},
};

/// How long a test can be, in seconds.
const LONGEST: f32 = 30.0;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeBreaking {
    /// The names of the objects to change. Leave it out to only try something.
    objects: Option<Vec<String>>,
    /// If they break. Breakable objects with a fixed body that touch each other hold together as one building,
    /// so build a house of many: columns, floors and walls.
    breaks: Option<bool>,
    /// What they are made of, which says how strong, heavy and stiff they are: concrete, brick, stone, wood or
    /// glass.
    substance: Option<String>,
    /// How large the pieces are, in meters, from 0.1 to 10. 0 is what is usual for the substance.
    size: Option<f32>,
    /// How many times as strong as usual, from 0.05 to 20.
    strength: Option<f32>,
    /// How strong it holds on to what is beside it, compared with itself, from 0 to 1. Around 0.3, a part of a
    /// building falls and the rest stands. Near 1, one part pulls the next one down.
    joints: Option<f32>,
    /// The name of the material that is seen where it broke. An empty name for the color of the substance.
    inside: Option<String>,
    /// How far its explosion reaches when something hits it, in meters, up to 50. 0 if it doesn't explode.
    explodes: Option<f32>,
    /// How much health that takes from everything with a script in the middle of it, less further away. Usually
    /// 80. Walls protect.
    explosion_damage: Option<f32>,
    /// Explosions to try on the scene as it is then, without showing them. Nothing stays broken. Answers with
    /// how many pieces fell. Scripts don't run.
    explosions: Option<Vec<Explosion>>,
    /// How long to watch after the last one, in seconds, up to 30. Usually 8. A house can go on falling for a
    /// while.
    seconds: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Explosion {
    /// Where, in meters.
    at: [f32; 3],
    /// How far it reaches, in meters. It breaks concrete up to about half of that.
    radius: f32,
    /// How many seconds after the start. Usually 1 second after the one before.
    time: Option<f32>,
}

pub fn change_breaking(editor: &mut Editor, given: ChangeBreaking) -> Result<Outcome, String> {
    needs_editing(editor)?;
    let mut document = editor.document.clone();
    let names = given.objects.clone().unwrap_or_default();
    if !names.is_empty() {
        for place in find_all(editor, &names)? {
            change(&mut document, place, &given)?;
        }
    }
    let mut answer = json!({});
    if let Some(explosions) = &given.explosions {
        answer = tried(editor, &document, explosions, given.seconds.unwrap_or(8.0))?;
    } else if names.is_empty() {
        return Err("Name objects to change, or explosions to try.".into());
    }
    let changed = names.len();
    if changed > 0 {
        let pieces = find_all(editor, &names)?.into_iter().map(|place| {
            let object = &document.objects[place];
            let cut = object
                .breaks
                .and_then(|breaks| editor.library.cut(object, &breaks));
            let count = cut.as_ref().map(|cut| cut.fragments.len());
            let holes = cut.is_some_and(|cut| !cut.is_closed);
            let mut about =
                json!({ "name": object.name, "pieces": count, "explodes": object.explodes });
            if holes {
                about["note"] =
                    "Its surface has holes, so the inside of its pieces may be missing.".into();
            }
            about
        });
        answer["objects"] = pieces.collect();
        editor.document = document;
    }
    let text = match changed {
        0 => "Tried an explosion".into(),
        1 => format!("Changed how {} breaks", names[0]),
        count => format!("Changed how {count} objects break"),
    };
    Ok(Outcome::Done(text, answer))
}

fn change(document: &mut Document, place: usize, given: &ChangeBreaking) -> Result<(), String> {
    let mut object = document.objects[place].clone();
    let has_details = given.substance.is_some()
        || given.size.is_some()
        || given.strength.is_some()
        || given.joints.is_some()
        || given.inside.is_some();
    let breaks = given
        .breaks
        .unwrap_or(object.breaks.is_some() || has_details);
    if breaks {
        if !can_break(&object) {
            return Err(format!(
                "{} can't break. That takes a solid shape or a model with the body fixed or moving, and no \
                 animation.",
                object.name
            ));
        }
        let mut new = object.breaks.unwrap_or_default();
        if let Some(name) = &given.substance {
            let known = Substance::ALL.into_iter();
            let mut known = known.filter(|known| known.name().eq_ignore_ascii_case(name));
            new.substance = known
                .next()
                .ok_or("The substances are concrete, brick, stone, wood and glass.")?;
        }
        new.size = given.size.unwrap_or(new.size);
        new.strength = given.strength.unwrap_or(new.strength);
        new.joints = given.joints.unwrap_or(new.joints);
        match given.inside.as_deref() {
            Some("") => new.inside = None,
            Some(name) => new.inside = Some(find_material(document, name)?),
            None => {}
        }
        object.breaks = Some(new);
    } else if has_details {
        return Err("breaks is false, so the rest would do nothing.".into());
    } else {
        object.breaks = None;
    }
    if let Some(radius) = given.explodes {
        if radius > 0.0 && (!object.shape.has_material() || object.body == Body::None) {
            return Err(format!(
                "Nothing can hit {}, so it can't explode.",
                object.name
            ));
        }
        object.explodes = radius;
    }
    object.explosion_damage = given.explosion_damage.unwrap_or(object.explosion_damage);
    object.check()?;
    document.objects[place] = object;
    Ok(())
}

/// What is left of a scene after explosions.
fn tried(
    editor: &Editor,
    document: &Document,
    explosions: &[Explosion],
    seconds: f32,
) -> Result<Value, String> {
    if explosions.len() > 50 || !(0.0..=LONGEST).contains(&seconds) {
        return Err(format!(
            "Up to 50 explosions and {LONGEST} seconds can be tried."
        ));
    }
    let mut physics = Physics::new(document, &editor.library)
        .filter(|physics| physics.breaking().is_some())
        .ok_or("Nothing in the scene can break.")?;
    let mut now = 0.0;
    let mut orders = Vec::new();
    for explosion in explosions {
        now = explosion.time.unwrap_or(now + 1.0);
        let at = Vec3::from(explosion.at);
        if !at.is_finite()
            || !(0.1..=50.0).contains(&explosion.radius)
            || !(0.0..=LONGEST).contains(&now)
        {
            return Err("An explosion has an impossible place, radius or time.".into());
        }
        orders.push((now, at, explosion.radius));
    }
    orders.sort_by(|a, b| a.0.total_cmp(&b.0));
    let count = |physics: &Physics| physics.breaking().map_or([0; 2], |known| known.count());
    let mut steps = Vec::new();
    for (time, at, radius) in orders {
        physics.advance(time);
        steps.push(count(&physics)[1]);
        physics.explode(at, radius);
        now = time;
    }
    physics.advance(now + seconds);
    let [all, fallen] = count(&physics);
    let objects = document.objects.iter().enumerate();
    let broken = objects.filter(|(index, _)| physics.is_broken(*index));
    let broken: Vec<_> = broken.map(|(_, object)| object.name.clone()).collect();
    let more = broken.len().saturating_sub(40);
    Ok(json!({
        "pieces_of_buildings": all,
        "fallen_before_each_explosion": steps,
        "fallen": fallen,
        "broken_objects": broken.into_iter().take(40).collect::<Vec<_>>(),
        "and_more": more,
        "seconds_for_one_step": physics.cost().as_secs_f32(),
        "a_step_should_take_less_than": STEP,
    }))
}

/// How it breaks, as AI tools see it.
pub fn shown_breaks(document: &Document, object: &Object) -> Option<Value> {
    let breaks: Breaks = object.breaks?;
    let mut value = shown(&breaks);
    value["inside"] = (breaks.inside).map_or(Value::Null, |id| material_name(document, id));
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_makes_things_breakable_and_tries_an_explosion() {
        let mut editor = Editor::new(None, None);
        editor.document = crate::destruction::tests::house(1, [1, 1]);
        for object in &mut editor.document.objects {
            object.breaks = None;
        }
        let names = editor.document.objects.iter().skip(1);
        let names: Vec<_> = names.map(|object| object.name.clone()).collect();
        let given = |value: Value| serde_json::from_value::<ChangeBreaking>(value).unwrap();
        let change = given(json!({ "objects": names, "substance": "brick", "strength": 0.5 }));
        assert!(change_breaking(&mut editor, change).is_ok());
        let breaks = editor.document.objects[1].breaks.unwrap();
        assert_eq!((breaks.substance, breaks.strength), (Substance::Brick, 0.5));
        let before = editor.document.clone();
        let tried =
            given(json!({ "explosions": [{ "at": [0, 1.5, 0], "radius": 5 }], "seconds": 1 }));
        let Ok(Outcome::Done(_, answer)) = change_breaking(&mut editor, tried) else {
            panic!("it can be tried");
        };
        assert_eq!(answer["fallen_before_each_explosion"], json!([0]));
        assert!(answer["fallen"].as_u64().unwrap() > 0);
        assert!(editor.document == before);
        let wrong = given(json!({ "objects": ["Ground"], "substance": "cheese" }));
        assert!(change_breaking(&mut editor, wrong).is_err());
    }
}
