//! Objects that are made once and used many times, in every scene of a project.
//!
//! Each one in a scene is a whole object that knows which reusable object it came from. It follows
//! that in everything it has the same, and keeps what was changed for it alone. A variant follows
//! another reusable object in the same way. Nothing is looked up while drawing or playing.

use std::{collections::HashSet, sync::Arc};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    document::{Document, Object, Shape},
    scripts::AttachedScript,
};

/// Something that can be put into any scene, as often as needed.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Reusable {
    /// Never 0.
    pub id: u32,
    pub name: String,
    /// Which of `Document::asset_folders` it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The one that it is a variant of, and that it follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<u32>,
    /// All of it, also what a variant has from the other one. It has no place of its own.
    pub object: Object,
}

/// Everything that can be done with reusable objects. They are named by their id, and the objects of the
/// scene by their place in the list.
#[derive(Clone, PartialEq, Debug)]
pub enum ReuseAct {
    /// Makes a reusable object of an object, which is the first one that follows it.
    Save(usize),
    /// Puts one into the scene, below this point of the picture or in front of the camera.
    Place(u32, Option<egui::Pos2>),
    /// Makes a variant, which follows this one.
    Variant(u32),
    /// Makes one that is the same, and doesn't follow this one.
    Duplicate(u32),
    /// Makes a variant of an object with its own changes, which the object follows from now on.
    SaveVariant(usize),
    /// Gives the changes of one object to the reusable object, and so to all that follow it.
    Update(usize),
    /// Takes back what was changed for these objects alone. With a name, only that.
    Reset(Vec<usize>, Option<&'static str>),
    /// They don't follow it any more.
    Unlink(Vec<usize>),
    Rename(u32, String),
    /// Those that follow it stay, as objects of their own.
    Delete(u32),
    /// Selects all objects of the scene that follow it.
    SelectAll(u32),
}

/// Something about an object that it can have from the reusable one, or for itself.
pub struct Part {
    /// What files call it.
    pub name: &'static str,
    /// What people call it.
    pub label: &'static str,
    is_same: fn(&Object, &Object) -> bool,
    take: fn(&mut Object, &Object),
}

macro_rules! parts {
    ($($name:literal $label:literal $($field:ident)+;)*) => {
        /// Everything but its name, its place, what it is attached to, its folder, its keys and if it is hidden.
        pub const PARTS: &[Part] = &[$(Part {
            name: $name,
            label: $label,
            is_same: |a, b| $(a.$field == b.$field)&&+,
            take: |to, from| { $(to.$field.clone_from(&from.$field);)+ },
        }),*];
        #[cfg(test)]
        const FIELDS: &[&str] = &[$($(stringify!($field)),+),*];
    };
}

parts! {
    "shape" "Shape" shape mesh model piece;
    "scale" "Scale" scale;
    "material" "Material" material;
    "color" "Color" color;
    "roughness" "Roughness" roughness;
    "metallic" "Metallic" metallic;
    "translucent" "Translucency" translucent;
    "subsurface" "Scatter Radius" subsurface;
    "glow" "Emissive" glow;
    "motion" "Motion" turning tumbling circle circling circle_start;
    "sway" "Wind" sway;
    "soft" "Soft Ground" soft;
    "body" "Body" body;
    "mass" "Mass" mass;
    "bounce" "Bounce" bounce;
    "breaks" "Breakable" breaks;
    "explodes" "Explosive" explodes;
    "explosion_damage" "Explosion Damage" explosion_damage;
    "sounds_like" "Sounds Like" sounds_like;
    "power" "Intensity" power;
    "reach" "Range" reach;
    "light_size" "Source Radius" light_size;
    "light_type" "Light Type" light_type;
    "cone" "Cone" cone_angle cone_softness;
    "lamp_visible" "Visible Lamp" lamp_visible;
    "terrain" "Terrain" terrain;
    "volume" "Volume" volume;
    "lens" "Lens" filmback focal_length f_stop focus straight panorama;
    "animation" "Animation" animator;
    "scripts" "Scripts" scripts;
    "sound" "Sound" sound;
    "particles" "Particles" particles;
    "daylight" "Place and Time" daylight;
    "sky" "Sky" sky;
    "generation" "Rules" generation;
}

impl Object {
    /// There is one sun and one sky in each scene, and the rules of a generator name objects of its
    /// scene.
    pub fn can_be_reused(&self) -> bool {
        !self.shape.is_far() && self.shape != Shape::Generator
    }

    /// Without what belongs to one place in one scene.
    fn without_place(&self) -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            hidden: false,
            folder: None,
            attached: None,
            tracks: Vec::new(),
            reusable: None,
            own: Vec::new(),
            ..self.clone()
        }
    }

    /// What it has for itself, instead of from `usual`.
    pub fn differences(&self, usual: &Self) -> impl Iterator<Item = &'static Part> {
        let parts = PARTS.iter();
        parts.filter(|part| !(part.is_same)(self, usual))
    }

    /// Follows a change of what it is made from. What it has for itself stays.
    pub fn follow(&mut self, old: &Self, new: &Self) {
        for part in PARTS {
            if part.name == "scripts" {
                follow_scripts(&mut self.scripts, &old.scripts, &new.scripts);
            } else if !(part.is_same)(old, new) && (part.is_same)(self, old) {
                (part.take)(self, new);
            }
        }
    }
}

/// The same for scripts. Each setting of each script is for itself.
fn follow_scripts(own: &mut Vec<AttachedScript>, old: &[AttachedScript], new: &[AttachedScript]) {
    if old == new {
        return;
    }
    if own == old {
        *own = new.to_vec();
        return;
    }
    let find = |all: &[AttachedScript], id: u32| all.iter().find(|one| one.script == id).cloned();
    own.retain(|one| find(old, one.script).is_none() || find(new, one.script).is_some());
    for next in new {
        let before = find(old, next.script);
        let mine = own.iter_mut().find(|one| one.script == next.script);
        match (mine, before) {
            (None, None) => own.push(next.clone()),
            (Some(mine), Some(before)) => {
                let names: HashSet<_> = before.values.keys().chain(next.values.keys()).collect();
                for name in names {
                    if mine.values.get(name) != before.values.get(name) {
                        continue;
                    }
                    match next.values.get(name) {
                        Some(value) => mine.values.insert(name.clone(), value.clone()),
                        None => mine.values.remove(name),
                    };
                }
            }
            // Somebody took it off, or had it already.
            _ => {}
        }
    }
}

impl Document {
    pub fn reusable(&self, id: u32) -> Option<&Arc<Reusable>> {
        self.reusables.iter().find(|known| known.id == id)
    }

    pub fn reusable_called(&self, name: &str) -> Option<&Arc<Reusable>> {
        self.reusables.iter().find(|known| known.name == name)
    }

    pub fn reusable_mut(&mut self, id: u32) -> Result<&mut Reusable, String> {
        let known = self.reusables.iter_mut().find(|known| known.id == id);
        let known = known.ok_or_else(|| format!("There is no reusable object {id}."))?;
        Ok(Arc::make_mut(known))
    }

    /// What an object follows.
    pub fn source_of(&self, object: &Object) -> Option<&Arc<Reusable>> {
        self.reusable(object.reusable?)
    }

    /// The objects of this scene that follow a reusable object.
    pub fn followers(&self, id: u32) -> impl Iterator<Item = usize> {
        let objects = self.objects.iter().enumerate();
        let follows = objects.filter(move |(_, object)| object.reusable == Some(id));
        follows.map(|(index, _)| index)
    }

    pub fn variants(&self, id: u32) -> impl Iterator<Item = &Arc<Reusable>> {
        let all = self.reusables.iter();
        all.filter(move |known| known.base == Some(id))
    }

    /// The objects of the scene, and those that any scene can have.
    pub fn all_objects(&self) -> impl Iterator<Item = &Object> {
        let reusables = self.reusables.iter().map(|known| &known.object);
        self.objects.iter().chain(reusables)
    }

    fn free_reusable_name(&self, name: &str, except: Option<u32>) -> String {
        let name = match name.trim() {
            "" => "Object",
            name => name,
        };
        // A copy called `Crate.001` makes a `Crate`.
        let name = match name.rsplit_once('.') {
            Some((base, end)) if end.len() == 3 && end.parse::<u32>().is_ok() => base,
            _ => name,
        };
        let is_taken = |name: &str| {
            let mut all = self.reusables.iter();
            all.any(|known| known.name == name && Some(known.id) != except)
        };
        let mut names =
            std::iter::once(name.to_string()).chain((2..).map(|number| format!("{name} {number}")));
        names
            .find(|name| !is_taken(name))
            .expect("there are more numbers than objects")
    }

    /// Adds a reusable object, and returns its id.
    pub fn add_reusable(&mut self, name: &str, object: &Object, base: Option<u32>) -> u32 {
        let id = self.reusables.iter().map(|known| known.id).max();
        let id = id.unwrap_or(0) + 1;
        let name = self.free_reusable_name(name, None);
        let mut object = object.without_place();
        object.name.clone_from(&name);
        self.reusables.push(Arc::new(Reusable {
            id,
            name,
            folder: None,
            base,
            object,
        }));
        id
    }

    fn object_mut(&mut self, index: usize) -> Result<&mut Object, String> {
        self.objects.get_mut(index).ok_or("No such object.".into())
    }

    /// Makes a reusable object of one in the scene, which follows it then.
    pub fn save_reusable(&mut self, index: usize) -> Result<u32, String> {
        let object = self.object_mut(index)?.clone();
        if !object.can_be_reused() {
            return Err(format!(
                "{} can't be a reusable object, because it belongs to its scene.",
                object.name
            ));
        }
        let id = self.add_reusable(&object.name, &object, None);
        self.objects[index].reusable = Some(id);
        Ok(id)
    }

    /// Makes a variant that looks like the one it follows.
    pub fn add_variant(&mut self, id: u32) -> Result<u32, String> {
        let base = self.reusable_mut(id)?.clone();
        Ok(self.add_reusable(&format!("{} Variant", base.name), &base.object, Some(id)))
    }

    /// Makes a variant of what an object is now.
    pub fn save_variant(&mut self, index: usize) -> Result<u32, String> {
        let object = self.object_mut(index)?.clone();
        let base = self
            .source_of(&object)
            .map(|base| (base.id, base.name.clone()));
        let (base, name) =
            base.ok_or_else(|| format!("{} follows no reusable object.", object.name))?;
        let id = self.add_reusable(&format!("{name} Variant"), &object, Some(base));
        self.objects[index].reusable = Some(id);
        Ok(id)
    }

    /// Gives a reusable object what an object of the scene has now.
    pub fn update_reusable(&mut self, index: usize) -> Result<u32, String> {
        let object = self.object_mut(index)?.clone();
        let source = self.source_of(&object).map(|source| source.id);
        let id = source.ok_or_else(|| format!("{} follows no reusable object.", object.name))?;
        self.set_reusable(id, &object)?;
        Ok(id)
    }

    /// Changes a reusable object, and all that follow it, in this scene. Other scenes follow when they
    /// are opened: see shared.rs.
    pub fn set_reusable(&mut self, id: u32, object: &Object) -> Result<(), String> {
        let mut waiting = vec![(id, object.without_place())];
        while let Some((id, mut new)) = waiting.pop() {
            let known = self.reusable_mut(id)?;
            new.name.clone_from(&known.name);
            let old = std::mem::replace(&mut known.object, new.clone());
            for object in &mut self.objects {
                if object.reusable == Some(id) {
                    object.follow(&old, &new);
                }
            }
            let variants = self.variants(id).map(|variant| {
                let mut next = variant.object.clone();
                next.follow(&old, &new);
                (variant.id, next)
            });
            waiting.extend(variants.collect::<Vec<_>>());
        }
        Ok(())
    }

    /// Takes back what an object has for itself. With a name, only that part.
    pub fn reset_object(&mut self, index: usize, only: Option<&str>) -> Result<(), String> {
        let object = self.object_mut(index)?.clone();
        let source = self.source_of(&object).cloned();
        let source =
            source.ok_or_else(|| format!("{} follows no reusable object.", object.name))?;
        let parts = PARTS.iter();
        for part in parts.filter(|part| only.is_none_or(|only| part.name == only)) {
            (part.take)(&mut self.objects[index], &source.object);
        }
        Ok(())
    }

    /// Deletes a reusable object. What follows it stays as it is, and its variants follow the one that it
    /// followed.
    pub fn delete_reusable(&mut self, id: u32) -> Result<(), String> {
        let base = self.reusable_mut(id)?.base;
        self.reusables.retain(|known| known.id != id);
        for known in &mut self.reusables {
            if known.base == Some(id) {
                Arc::make_mut(known).base = base;
            }
        }
        self.forget_sources();
        Ok(())
    }

    pub fn rename_reusable(&mut self, id: u32, name: &str) -> Result<(), String> {
        let name = self.free_reusable_name(name, Some(id));
        let known = self.reusable_mut(id)?;
        known.object.name.clone_from(&name);
        known.name = name;
        Ok(())
    }

    /// Another one of a reusable object, which follows it. It is in no list yet.
    pub fn one_of(&self, id: u32, position: Vec3) -> Result<Object, String> {
        let known = self.reusable(id);
        let known = known.ok_or_else(|| format!("There is no reusable object {id}."))?;
        Ok(Object {
            position,
            reusable: Some(id),
            ..known.object.clone()
        })
    }

    /// Objects whose reusable object is gone are on their own.
    pub fn forget_sources(&mut self) {
        let ids: HashSet<u32> = self.reusables.iter().map(|known| known.id).collect();
        for object in &mut self.objects {
            object.reusable = object.reusable.filter(|id| ids.contains(id));
        }
    }

    /// The scene with every reusable object behind its own ones, hidden, for scripts to copy from.
    /// Returns where those begin, too.
    pub fn for_game(&self) -> (Self, usize) {
        let mut played = self.clone();
        let first = played.objects.len();
        played
            .objects
            .extend(self.reusables.iter().map(|known| Object {
                hidden: true,
                reusable: Some(known.id),
                ..known.object.clone()
            }));
        (played, first)
    }

    /// Leaves out what objects have from their reusable object, for a file.
    pub fn shorten(&mut self, reusables: &[Arc<Reusable>]) {
        let usual = Object::default();
        for object in &mut self.objects {
            let source = reusables.iter().find(|one| Some(one.id) == object.reusable);
            let Some(source) = source else { continue };
            let own: HashSet<_> = (object.differences(&source.object))
                .map(|part| part.name)
                .collect();
            for part in PARTS.iter().filter(|part| !own.contains(part.name)) {
                (part.take)(object, &usual);
            }
            let own = PARTS.iter().filter(|part| own.contains(part.name));
            object.own = own.map(|part| part.name.to_string()).collect();
        }
    }

    /// Puts back what `shorten` left out.
    pub fn lengthen(&mut self) {
        let Self {
            objects, reusables, ..
        } = self;
        for object in objects {
            let own = std::mem::take(&mut object.own);
            let source = reusables.iter().find(|one| Some(one.id) == object.reusable);
            let Some(source) = source else { continue };
            for part in PARTS {
                if !own.iter().any(|own| own == part.name) {
                    (part.take)(object, &source.object);
                }
            }
        }
    }

    /// Finds what a file can have wrong.
    pub fn check_reusables(&mut self) -> Result<(), String> {
        let mut ids = HashSet::from([0]);
        for known in &mut self.reusables {
            if !ids.insert(known.id) {
                return Err(format!("two reusable objects have the id {}", known.id));
            }
            let plain = known.object.without_place();
            if plain != known.object {
                Arc::make_mut(known).object = plain;
            }
            known.object.check()?;
            if !known.object.can_be_reused() {
                return Err(format!("{:?} can't be a reusable object", known.name));
            }
        }
        // Whoever has more above it than there are is in a loop.
        for known in &self.reusables {
            let mut above = known.base;
            let mut left = self.reusables.len();
            while let Some(base) = above {
                let next = self.reusable(base);
                left = match next {
                    Some(_) if left > 0 => left - 1,
                    _ => return Err(format!("{:?} follows nothing", known.name)),
                };
                above = next.and_then(|next| next.base);
            }
        }
        self.forget_sources();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripts::Value;

    fn crate_at(position: Vec3) -> Object {
        Object {
            name: "Crate".into(),
            position,
            ..Object::new(Shape::Cube)
        }
    }

    /// Three objects that follow a crate, and the crate's id.
    fn crates() -> (Document, [usize; 3], u32) {
        let mut document = Document::default();
        document.add(vec![crate_at(Vec3::X)]);
        let first = document.objects.len() - 1;
        let id = document.save_reusable(first).unwrap();
        for side in [2.0, 3.0] {
            let one = document.one_of(id, Vec3::X * side).unwrap();
            document.add(vec![one]);
        }
        (document, [first, first + 1, first + 2], id)
    }

    #[test]
    fn every_field_of_an_object_is_shared_or_its_own() {
        let object = Object {
            mesh: None,
            ..Object::default()
        };
        let own = [
            "name", "position", "rotation", "hidden", "tracks", "folder", "attached", "reusable",
            "own",
        ];
        // `Debug` names all of them, also those that files leave out.
        let text = format!("{object:#?}");
        let fields = text.lines().filter_map(|line| {
            let field = line.strip_prefix("    ")?;
            let is_field = field.starts_with(|first: char| first.is_ascii_lowercase());
            is_field.then(|| field.split(':').next().unwrap())
        });
        let mut found = 0;
        for field in fields {
            found += 1;
            let places = FIELDS.iter().chain(&own).filter(|known| **known == field);
            assert_eq!(places.count(), 1, "{field} is in no list, or in two");
        }
        assert_eq!(found, FIELDS.len() + own.len());
    }

    #[test]
    fn a_change_reaches_everyone_who_has_none_of_their_own() {
        let (mut document, [first, second, third], id) = crates();
        document.objects[second].color = [1.0, 0.0, 0.0];
        document.objects[third].mass = 50.0;
        document.objects[first].color = [0.0, 0.0, 1.0];
        document.objects[first].scale = Vec3::splat(2.0);
        document.update_reusable(first).unwrap();
        let [a, b, c] = [first, second, third].map(|index| &document.objects[index]);
        assert_eq!(
            (a.color, b.color, c.color),
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
        );
        assert!([a, b, c].iter().all(|one| one.scale == Vec3::splat(2.0)));
        assert_eq!(
            (b.position, c.position, c.mass),
            (Vec3::X * 2.0, Vec3::X * 3.0, 50.0)
        );
        let source = &document.reusable(id).unwrap().object;
        let differences = |object: &Object| -> Vec<_> {
            object.differences(source).map(|part| part.name).collect()
        };
        assert!(differences(a).is_empty());
        assert_eq!(differences(b), ["color"]);
        document.reset_object(second, Some("mass")).unwrap();
        assert_eq!(document.objects[second].color, [1.0, 0.0, 0.0]);
        document.reset_object(second, None).unwrap();
        assert_eq!(document.objects[second].color, [0.0, 0.0, 1.0]);
        assert_eq!(document.objects[second].position, Vec3::X * 2.0);
    }

    #[test]
    fn variants_follow_what_they_are_made_from() {
        let (mut document, [first, second, _], id) = crates();
        document.objects[second].color = [1.0, 0.0, 0.0];
        let red = document.save_variant(second).unwrap();
        let big = document.add_variant(red).unwrap();
        let mut object = document.reusable(big).unwrap().object.clone();
        object.scale = Vec3::splat(3.0);
        document.set_reusable(big, &object).unwrap();
        document.objects[first].glow = 2.0;
        document.objects[first].color = [0.0, 1.0, 0.0];
        document.update_reusable(first).unwrap();
        let big = &document.reusable(big).unwrap().object;
        assert_eq!(
            (big.glow, big.color, big.scale.x),
            (2.0, [1.0, 0.0, 0.0], 3.0)
        );
        assert_eq!(document.objects[second].glow, 2.0);
        // Without the one in between, its variant follows the first one.
        document.delete_reusable(red).unwrap();
        assert_eq!(document.objects[second].reusable, None);
        assert_eq!(document.reusables.last().unwrap().base, Some(id));
        document.check_reusables().unwrap();
    }

    #[test]
    fn each_setting_of_a_script_is_for_itself() {
        let given = |script, values: &[(&str, i32)]| AttachedScript {
            script,
            values: (values.iter())
                .map(|(name, value)| (name.to_string(), Value::Whole(*value)))
                .collect(),
        };
        let old = [given(1, &[("health", 10), ("speed", 2)]), given(2, &[])];
        let new = [given(1, &[("health", 20), ("sight", 9)]), given(3, &[])];
        let mut own = vec![
            given(1, &[("health", 99), ("speed", 2), ("pause", 1)]),
            given(2, &[]),
        ];
        follow_scripts(&mut own, &old, &new);
        let right = [
            given(1, &[("health", 99), ("sight", 9), ("pause", 1)]),
            given(3, &[]),
        ];
        assert_eq!(own, right);
    }

    #[test]
    fn a_file_only_has_what_is_different() {
        let (mut document, [first, second, _], _) = crates();
        document.objects[second].material = None;
        document.objects[second].mass = 7.0;
        document.objects[first].hidden = true;
        let whole = document.clone();
        let reusables = document.reusables.clone();
        document.shorten(&reusables);
        assert_eq!(document.objects[second].own, ["mass"]);
        document.lengthen();
        assert!(document == whole);
    }
}
