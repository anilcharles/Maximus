//! Objects that a character holds or wears: they stay with one of its bones, wherever its animations
//! move that.
//!
//! An object keeps its own place in the scene, so that everything in the editor works with it as with
//! any other. Besides, it knows where it is as seen from the bone. Whichever of the two somebody changes,
//! the other one follows.

use std::{collections::HashMap, sync::Arc};

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    characters::{Actor, Animator, Cast},
    document::{Document, Library, Object, Shape, angles_of, turn_of},
};

/// Differences that are only from rounding: in meters, for each meter away from the center, and between
/// two turns.
const SAME_PLACE: f32 = 1e-5;
const SAME_FAR: f32 = 1e-6;
const SAME_TURN: f32 = 2e-5;

/// Where something is, and how it is turned.
pub type Place = (Vec3, Quat);

/// What an object is attached to.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Attached {
    /// The name of the character.
    pub to: String,
    pub bone: String,
    /// Where the object is as seen from the bone, in meters, and how it is turned, in degrees.
    #[serde(default)]
    pub position: Vec3,
    #[serde(default)]
    pub rotation: Vec3,
}

impl Attached {
    pub fn check(&self) -> Result<(), String> {
        let is_number = self.position.is_finite() && self.rotation.is_finite();
        is_number
            .then_some(())
            .ok_or_else(|| "is attached at a place that is no number".into())
    }

    pub fn place(&self) -> Place {
        (self.position, turn_of(self.rotation))
    }

    fn set_place(&mut self, (position, turn): Place) {
        (self.position, self.rotation) = (position, angles_of(turn));
    }
}

/// Where a bone is in the scene. What is attached keeps its size, however large the character is.
pub fn bone_in_scene(owner: Mat4, bone: Mat4) -> Place {
    let (_, turn, position) = (owner * bone).to_scale_rotation_translation();
    // A bone without a size, which is how some files hide a part, has no turn.
    let turn = turn.normalize();
    let turn = if turn.is_finite() {
        turn
    } else {
        Quat::IDENTITY
    };
    (position, turn)
}

/// Where something is that is at `place` as seen from `from`.
pub fn outward(from: Place, place: Place) -> Place {
    (from.0 + from.1 * place.0, (from.1 * place.1).normalize())
}

/// The other way around: how something in the scene is seen from there.
pub fn inward(from: Place, place: Place) -> Place {
    let back = from.1.inverse();
    (back * (place.0 - from.0), (back * place.1).normalize())
}

fn is_same(a: Place, b: Place) -> bool {
    let apart = (a.1 - b.1).length().min((a.1 + b.1).length());
    a.0.distance(b.0) < SAME_PLACE + SAME_FAR * a.0.length() && apart < SAME_TURN
}

/// Something that is attached, by the places of both in the document.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hold {
    pub owner: usize,
    /// Its place among the bones of the character.
    pub bone: usize,
    pub place: Place,
}

impl Object {
    /// If it can be attached to a character. Others have no place, or are drawn in ways that can't follow.
    pub fn can_be_attached(&self) -> bool {
        let is_drawn = !matches!(
            self.shape,
            Shape::Camera
                | Shape::Generator
                | Shape::Volume
                | Shape::Sound
                | Shape::Terrain
                | Shape::Grass
                | Shape::Decal
                | Shape::Water
        );
        self.mesh.is_some() || is_drawn && !self.shape.is_far() && !self.shape.is_particles()
    }

    pub fn place(&self) -> Place {
        (self.position, self.turn())
    }
}

impl Library {
    /// What holds an object, if that is there and has the bone. Only what isn't attached itself can hold
    /// others, so that nothing goes around in a circle.
    pub fn hold(&self, document: &Document, object: &Object) -> Option<(Hold, Arc<Cast>)> {
        let attached = object.attached.as_ref()?;
        if !object.can_be_attached() {
            return None;
        }
        let mut objects = document.objects.iter();
        let owner = objects.position(|other| other.name == attached.to)?;
        let character = &document.objects[owner];
        if character.attached.is_some() || std::ptr::eq(character, object) {
            return None;
        }
        let cast = self.cast(character)?;
        let bone = cast.rig.find(&attached.bone)?;
        let place = attached.place();
        Some((Hold { owner, bone, place }, cast))
    }

    fn still_bone(&self, character: &Object, cast: Arc<Cast>, bone: usize) -> Place {
        let usual = Animator::default();
        let animator = character.animator.as_ref().unwrap_or(&usual);
        let places = Actor::new(cast, animator, 0.0).places(0.0);
        bone_in_scene(character.transform(), places[bone])
    }

    /// Attaches an object. It stays where it is, or goes to the bone. Says what is wrong if that can't be.
    pub fn attach(
        &self,
        document: &mut Document,
        index: usize,
        to: &str,
        bone: &str,
        at_bone: bool,
    ) -> Result<(), String> {
        let object = document.objects.get(index).ok_or("No such object.")?;
        let name = &object.name;
        if !object.can_be_attached() {
            return Err(format!("{name:?} can't be attached to a character."));
        }
        let mut objects = document.objects.iter();
        let owner = objects
            .find(|other| other.name == to)
            .ok_or_else(|| format!("There is no object called {to:?}."))?;
        if std::ptr::eq(owner, object) || owner.attached.is_some() {
            return Err(format!(
                "{to:?} can't hold {name:?}, because it is attached itself."
            ));
        }
        let holds = |other: &Object| other.attached.as_ref().is_some_and(|own| own.to == *name);
        if document.objects.iter().any(holds) {
            return Err(format!(
                "{name:?} can't be attached, because it holds something."
            ));
        }
        let cast = (self.cast(owner)).ok_or_else(|| format!("{to:?} has no skeleton."))?;
        let Some(found) = cast.rig.find(bone) else {
            let known = cast.rig.bones.iter().map(|bone| bone.name.as_str());
            let known = known.collect::<Vec<_>>().join(", ");
            return Err(format!("{to:?} has no bone {bone:?}. It has: {known}"));
        };
        let mut attached = Attached {
            to: to.into(),
            bone: cast.rig.bones[found].name.clone(),
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
        };
        let from = self.still_bone(owner, cast, found);
        if !at_bone {
            attached.set_place(inward(from, object.place()));
        }
        let (position, turn) = outward(from, attached.place());
        let object = &mut document.objects[index];
        object.attached = Some(attached);
        if at_bone {
            object.position = position;
            object.set_turn(turn);
        }
        Ok(())
    }
}

/// Where everything that is attached was when the editor looked last. It tells who moved: the object or
/// what holds it.
#[derive(Default)]
pub struct Known(HashMap<String, Place>);

impl Document {
    /// Keeps what is attached where it is on its character. `before` is how the scene was at the last
    /// step, in case a character has another name now.
    pub fn follow_bones(&mut self, library: &Library, before: &Self, known: &mut Known) {
        if self.objects.iter().all(|object| object.attached.is_none()) {
            known.0.clear();
            return;
        }
        self.follow_renamed_holders(before);
        let mut next = HashMap::new();
        for index in 0..self.objects.len() {
            let object = &self.objects[index];
            let Some((hold, cast)) = library.hold(self, object) else {
                continue;
            };
            let from = library.still_bone(&self.objects[hold.owner], cast, hold.bone);
            let (own, wanted) = (object.place(), outward(from, hold.place));
            let last = known.0.get(&object.name).copied();
            let object = &mut self.objects[index];
            // Until something follows, the last place stays, so that many tiny steps add up.
            let mut settled = last.unwrap_or(own);
            if !is_same(own, wanted) {
                let has_moved = last.is_some_and(|last| !is_same(last, own));
                match &mut object.attached {
                    Some(attached) if has_moved => attached.set_place(inward(from, own)),
                    _ => {
                        object.position = wanted.0;
                        object.set_turn(wanted.1);
                    }
                }
                settled = object.place();
            }
            next.insert(object.name.clone(), settled);
        }
        known.0 = next;
    }

    fn follow_renamed_holders(&mut self, before: &Self) {
        // Only then is each object where it was in the list.
        if before.objects.len() != self.objects.len() {
            return;
        }
        for index in 0..self.objects.len() {
            let Some(attached) = &self.objects[index].attached else {
                continue;
            };
            let to = &attached.to;
            if self.objects.iter().any(|object| object.name == *to) {
                continue;
            }
            let was = before.objects.iter().position(|object| object.name == *to);
            let name = was.map(|was| self.objects[was].name.clone());
            if let (Some(name), Some(attached)) = (name, &mut self.objects[index].attached) {
                attached.to = name;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        animation::Moves,
        editor::{Command, Editor},
        model::tests::write_pillar,
        scene::Scene,
        tools::tests::{call, editor},
    };
    use glam::vec3;
    use serde_json::json;

    /// A scene with a pillar whose upper half bends to -x in "Lean", and a cube beside it.
    fn with_pillar(name: &str) -> Editor {
        let mut editor = editor();
        editor.run_for_tool(Command::New);
        let file = write_pillar(name);
        call(&mut editor, "import_model", json!({ "file": file })).unwrap();
        let (mut objects, _) = editor.library.import(&file).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        objects[0].name = "Hero".into();
        objects[0].position = Vec3::ZERO;
        let sword = Object {
            name: "Sword".into(),
            position: vec3(0.5, 1.5, 0.0),
            scale: Vec3::splat(0.1),
            ..Object::new(Shape::Cube)
        };
        editor.document.objects.truncate(1);
        editor.document.objects.extend([objects.remove(0), sword]);
        editor.finish_frame(false);
        editor
    }

    fn sword_at(scene: &Scene, time: f32) -> Vec3 {
        let held = |object: &&crate::scene::Object| {
            matches!(object.motion, Some(crate::scene::Motion::Held(_)))
        };
        let sword = scene.objects.iter().find(held).unwrap();
        sword.transform_at(time).w_axis.truncate()
    }

    #[test]
    fn what_a_character_holds_follows_its_bone() {
        let mut editor = with_pillar("holds");
        let hold = json!({ "objects": ["Hero"], "plays": "Lean",
            "attach": [{ "object": "Sword", "bone": "Spine" }] });
        call(&mut editor, "change_characters", hold).unwrap();
        editor.finish_frame(false);
        // It stays where it is, until the bone moves.
        let sword = || vec3(0.5, 1.5, 0.0);
        assert!(
            editor.document.objects[2]
                .position
                .abs_diff_eq(sword(), 1e-3)
        );
        let scene = editor.library.scene(&editor.document, Moves::Game);
        assert!(sword_at(&scene, 0.0).abs_diff_eq(sword(), 1e-3));
        let later = sword_at(&scene, 0.9);
        assert!(later.distance(sword()) > 0.2, "{later}");
        // As far from the bone as before.
        let from = |time| {
            let cast = editor.library.cast(&editor.document.objects[1]).unwrap();
            let animator = editor.document.objects[1].animator.clone().unwrap();
            let bone = cast.rig.find("Spine").unwrap();
            let bone = Actor::new(cast, &animator, 0.0).places(time)[bone];
            bone.w_axis.truncate()
        };
        let far = [0.0, 0.9].map(|time| sword_at(&scene, time).distance(from(time)));
        assert!((far[0] - far[1]).abs() < 1e-3, "{far:?}");
    }

    #[test]
    fn in_the_editor_it_goes_along_and_can_be_moved() {
        let mut editor = with_pillar("along");
        let hold =
            json!({ "objects": ["Hero"], "attach": [{ "object": "Sword", "bone": "Spine" }] });
        call(&mut editor, "change_characters", hold).unwrap();
        editor.finish_frame(false);
        // The character moves, in several frames as with the mouse.
        for _ in 0..3 {
            editor.document.objects[1].position.x += 1.0;
            editor.finish_frame(true);
        }
        let at = |editor: &Editor| editor.document.objects[2].position;
        assert!(at(&editor).abs_diff_eq(vec3(3.5, 1.5, 0.0), 1e-3));
        // Then the sword, and the character again.
        for _ in 0..3 {
            editor.document.objects[2].position.y += 0.1;
            editor.finish_frame(true);
        }
        editor.document.objects[1].rotation.y = 180.0;
        editor.finish_frame(false);
        assert!(
            at(&editor).abs_diff_eq(vec3(2.5, 1.8, 0.0), 1e-3),
            "{}",
            at(&editor)
        );
        // One step back takes back all of it, and nothing new comes of that.
        call(&mut editor, "undo", json!({})).unwrap();
        editor.finish_frame(false);
        assert!(
            at(&editor).abs_diff_eq(vec3(0.5, 1.5, 0.0), 1e-3),
            "{}",
            at(&editor)
        );
        assert!(editor.can_redo());
        editor.document.objects[1].name = "Heroine".into();
        editor.finish_frame(false);
        let attached = editor.document.objects[2].attached.clone();
        assert_eq!(attached.unwrap().to, "Heroine");
        // Copies of both belong together.
        let both = editor.document.objects[1..].to_vec();
        editor.document.add(both);
        let copy = &editor.document.objects[4];
        assert_eq!(
            copy.attached.as_ref().unwrap().to,
            editor.document.objects[3].name
        );
        // Files keep it.
        let text = serde_json::to_string(&editor.document).unwrap();
        let again = Document::parse(&text).unwrap();
        assert_eq!(
            again.objects[2].attached,
            editor.document.objects[2].attached
        );
    }

    #[test]
    fn many_tiny_steps_add_up() {
        let mut editor = with_pillar("tiny");
        let hold =
            json!({ "objects": ["Hero"], "attach": [{ "object": "Sword", "bone": "Spine" }] });
        call(&mut editor, "change_characters", hold).unwrap();
        editor.finish_frame(false);
        for _ in 0..100 {
            editor.document.objects[2].rotation.y += 0.1;
            editor.document.objects[2].position.x += 8e-5;
            editor.finish_frame(true);
        }
        editor.document.objects[1].position.x += 1.0;
        editor.finish_frame(false);
        let sword = &editor.document.objects[2];
        assert!((sword.rotation.y - 10.0).abs() < 0.01, "{}", sword.rotation);
        assert!(
            (sword.position.x - 1.508).abs() < 1e-4,
            "{}",
            sword.position
        );
    }

    #[test]
    fn a_bone_without_a_size_still_has_a_turn() {
        let bone = Mat4::from_scale_rotation_translation(Vec3::ZERO, Quat::IDENTITY, Vec3::Y);
        let (position, turn) = bone_in_scene(Mat4::IDENTITY, bone);
        assert_eq!((position, turn), (Vec3::Y, Quat::IDENTITY));
    }

    #[test]
    fn what_cannot_be_attached_says_why() {
        let mut editor = with_pillar("why");
        let before = editor.document.clone();
        for (object, bone) in [("Sword", "Tail"), ("Hero", "Spine"), ("Ground", "Tail")] {
            let hold =
                json!({ "objects": ["Hero"], "attach": [{ "object": object, "bone": bone }] });
            assert!(
                call(&mut editor, "change_characters", hold).is_err(),
                "{object}"
            );
            assert!(editor.document == before);
        }
        let hold = json!({ "objects": ["Hero"],
            "attach": [{ "object": "Sword", "bone": "Spine", "at_bone": true }] });
        call(&mut editor, "change_characters", hold).unwrap();
        let sword = &editor.document.objects[2];
        assert!(
            sword.position.abs_diff_eq(Vec3::Y, 1e-3),
            "{}",
            sword.position
        );
        let get = json!({ "objects": ["Sword"] });
        let seen = call(&mut editor, "get_objects", get).unwrap();
        assert_eq!(
            seen[0]["attached"],
            json!({ "to": "Hero", "bone": "Spine" })
        );
        let free = json!({ "objects": ["Hero"], "detach": ["Sword"] });
        call(&mut editor, "change_characters", free.clone()).unwrap();
        assert!(call(&mut editor, "change_characters", free).is_err());
    }
}
