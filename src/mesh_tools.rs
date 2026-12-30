//! What AI tools can do to the mesh of an object. tools.rs has the list of all tools.
//!
//! These use the same mesh_edit.rs and solid.rs as a person does, but name the points, edges and
//! faces by their numbers. Places are in the world, and sizes in meters.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use glam::{Mat4, Vec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    document::{Object, Shape},
    editor::Editor,
    mesh_edit::{self, Kind, MeshCommand, Selection, Shaper},
    solid::{self, SMOOTH, SharedSolid, Solid},
    tools::{Outcome, add, find, needs_editing, point},
};

/// How many points and faces are listed at once.
const PAGE: usize = 400;
/// The most steps, points or faces in one call.
const MOST: usize = 5000;
/// The window stands still while a call runs, so it starts no other step after this.
const LONGEST: Duration = Duration::from_secs(3);
/// The most corners that all faces of a mesh can have. Every tool takes time for each of them, and
/// the window stands still until all steps are done.
const MOST_CORNERS: usize = 200_000;
/// How large faces can be: the sum of the corners of each to the third power, because it takes that
/// long to split a face into triangles. One with 500 corners, or many smaller ones.
const MOST_WORK: usize = 500 * 500 * 500;
/// Finer than anyone needs to see it. Shorter numbers are quicker to read.
const DIGITS: f32 = 1e4;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetMesh {
    /// The name of the object.
    object: String,
    /// How many points and faces to leave out at the start, to get the next part of a large mesh.
    #[serde(default)]
    skip: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddMesh {
    /// What the new object is called.
    name: String,
    /// Where each point is, in meters.
    points: Vec<[f32; 3]>,
    /// The numbers of the points around each face, counted from 0. Counter-clockwise as seen from
    /// outside, or the face looks inwards. Three or more, flat, and without holes.
    faces: Vec<Vec<u32>>,
    /// Faces that meet at less than this many degrees look like one round surface. 35 if left out.
    smooth: Option<f32>,
    /// What the object turns around and grows from. The middle of the points if left out.
    position: Option<[f32; 3]>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditMesh {
    /// The name of the object.
    object: String,
    /// Done one after the other. If one fails, nothing is changed.
    #[serde(default)]
    steps: Vec<Step>,
    /// Faces that meet at less than this many degrees look like one round surface: 0 for hard
    /// edges, 180 for all round.
    smooth: Option<f32>,
}

/// A step works on `points`, `edges`, `faces`, `facing` or `all`. Without any of them, it works on
/// what the step before it made or used.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Step {
    tool: MeshTool,
    /// The numbers of points.
    #[serde(default)]
    points: Vec<u32>,
    /// Edges, each as the numbers of its two points.
    #[serde(default)]
    edges: Vec<[u32; 2]>,
    /// The numbers of faces.
    #[serde(default)]
    faces: Vec<u32>,
    /// All faces that look this way, give or take 45 degrees. [0, 1, 0] is the top, but also the
    /// bottom of a hole, unless `within` leaves it out.
    facing: Option<[f32; 3]>,
    /// Everything, as faces.
    #[serde(default)]
    all: bool,
    /// For facing and all: only faces with their middle in this box, given as its lowest and
    /// highest corner in the world.
    within: Option<[[f32; 3]; 2]>,
    /// For extrude: how far, where less than 0 goes inwards. For inset and bevel: how wide. In
    /// meters.
    amount: Option<f32>,
    /// For bevel: how many faces make it round. For cut: how many cuts. From 1 to 12, 1 if left
    /// out.
    segments: Option<u32>,
    /// For one cut: where along the edge, from 0.01 at its first point to 0.99. 0.5 if left out.
    place: Option<f32>,
    /// For symmetrize: "x", "y" or "z".
    axis: Option<Axis>,
    /// For move: how far, in meters.
    by: Option<[f32; 3]>,
    /// For move: turns around x, y and z in degrees, around the middle of what moves.
    turn: Option<[f32; 3]>,
    /// For move: how many times as large along x, y and z, from the middle of what moves.
    scale: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
    Z,
}

#[derive(Clone, Copy, PartialEq, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum MeshTool {
    /// Changes nothing. For the next step, or to find numbers.
    Select,
    /// Selects everything that goes on in the same line as some edges.
    SelectLoop,
    /// Moves, turns or scales points, edges or faces.
    Move,
    /// Pulls faces out with new sides around them, or edges on the border of the surface.
    Extrude,
    /// Makes a smaller copy of faces inside of them.
    Inset,
    /// Replaces edges with a slope, or a round one.
    Bevel,
    /// Cuts around the mesh, across one edge, which has to be in `edges` of this step.
    Cut,
    /// Splits faces into smaller squares.
    Subdivide,
    /// Splits every face into squares and rounds the whole mesh (Catmull-Clark).
    SubdivideSmooth,
    /// Keeps the half of the mesh on the positive side of `axis` and mirrors it to the other,
    /// through the object's position and along its own axes.
    Symmetrize,
    /// Joins two faces, or the edges around two holes, with a ring of squares.
    Bridge,
    /// Puts edges between points of the same face.
    Connect,
    /// Joins points into one.
    Merge,
    /// Closes the holes at some points or edges.
    Fill,
    /// Takes edges away and joins the faces beside them.
    Dissolve,
    /// Makes faces look the other way.
    Flip,
    /// Takes away faces, or all faces at some points or edges, and leaves a hole.
    Delete,
}

/// The mesh that an object has, or would get when a person starts to model it.
fn mesh_of(editor: &Editor, object: &Object) -> Result<SharedSolid, String> {
    let own = object.mesh.clone();
    own.or_else(|| editor.library.solid(object.shape).map(SharedSolid::new))
        .ok_or_else(|| {
            let shape = object.kind().to_lowercase();
            format!(
                "{} is a {shape}, which has no mesh that can be edited.",
                object.name
            )
        })
}

fn rounded(place: Vec3) -> Value {
    let numbers = place.to_array();
    // Adding 0 turns -0 into 0.
    json!(numbers.map(|n| f64::from((n * DIGITS).round() + 0.0) / f64::from(DIGITS)))
}

/// The way that a face looks in the world.
fn direction(object: &Object, mesh: &Solid, face: u32) -> Vec3 {
    (object.turn() * (mesh.normal(face) / object.scale)).normalize_or_zero()
}

pub fn get_mesh(editor: &mut Editor, given: GetMesh) -> Result<Outcome, String> {
    let object = &editor.document.objects[find(editor, &given.object)?];
    let mesh = mesh_of(editor, object)?;
    let transform = object.transform();
    let points = mesh.points.iter().skip(given.skip).take(PAGE);
    let points: Vec<_> = points
        .map(|&point| rounded(transform.transform_point3(point)))
        .collect();
    let faces = mesh.faces.iter().enumerate().skip(given.skip).take(PAGE);
    let faces: Vec<_> = faces
        .map(|(index, face)| {
            let facing = direction(object, &mesh, index as u32);
            json!({ "points": face, "facing": rounded(facing) })
        })
        .collect();
    let mut answer = json!({
        "point_count": mesh.points.len(),
        "face_count": mesh.faces.len(),
        "smooth": mesh.smooth,
        "first_number": given.skip,
        "points": points,
        "faces": faces,
    });
    let end = given.skip + PAGE;
    if end < mesh.points.len().max(mesh.faces.len()) {
        answer["more"] = format!("Use skip {end} for the next ones.").into();
    }
    Ok(Outcome::Tell(answer))
}

/// Makes sure that it doesn't take long to work with a mesh and to draw it.
fn check_size(mesh: &Solid) -> Result<(), String> {
    let corners = mesh.faces.iter().map(Vec::len);
    if corners.clone().sum::<usize>() > MOST_CORNERS {
        return Err(format!(
            "the faces would have more than {MOST_CORNERS} corners."
        ));
    }
    let work = corners.map(|count| count.saturating_pow(3));
    if work.fold(0, usize::saturating_add) > MOST_WORK {
        return Err("some faces would have too many corners. Split them into smaller ones.".into());
    }
    Ok(())
}

fn smooth(given: Option<f32>, usual: f32) -> Result<f32, String> {
    let smooth = given.unwrap_or(usual);
    match (0.0..=180.0).contains(&smooth) {
        true => Ok(smooth),
        false => Err("smooth should be from 0 to 180 degrees.".into()),
    }
}

pub fn add_mesh(editor: &mut Editor, given: AddMesh) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if given.name.trim().is_empty() {
        return Err("The object needs a name.".into());
    }
    if given.faces.is_empty() || given.points.len() > MOST || given.faces.len() > MOST {
        return Err(format!(
            "A new mesh has from 1 to {MOST} faces and up to {MOST} points."
        ));
    }
    let points: Vec<_> = given
        .points
        .into_iter()
        .map(point)
        .collect::<Result<_, _>>()?;
    let low = points.iter().copied().fold(Vec3::INFINITY, Vec3::min);
    let high = points.iter().copied().fold(Vec3::NEG_INFINITY, Vec3::max);
    let position = match given.position {
        Some(position) => point(position)?,
        None if points.is_empty() => Vec3::ZERO,
        None => (low + high) / 2.0,
    };
    let mesh = Solid {
        points: points.into_iter().map(|point| point - position).collect(),
        faces: given.faces,
        smooth: smooth(given.smooth, SMOOTH)?,
    };
    check_size(&mesh)?;
    let object = Object {
        name: given.name,
        position,
        mesh: Some(SharedSolid::new(mesh.check()?)),
        ..Object::new(Shape::Cube)
    };
    let names = add(editor, vec![object]);
    Ok(Outcome::Done(
        format!("Added {}", names[0]),
        json!({ "added": names }),
    ))
}

pub fn edit_mesh(editor: &mut Editor, given: EditMesh) -> Result<Outcome, String> {
    needs_editing(editor)?;
    if given.steps.len() > MOST {
        return Err(format!("One call can have up to {MOST} steps."));
    }
    let place = find(editor, &given.object)?;
    let object = &editor.document.objects[place];
    let before = mesh_of(editor, object)?;
    let mut mesh = before.clone();
    let mut selection = Selection::nothing(Kind::Faces);
    let start = Instant::now();
    for (number, step) in given.steps.iter().enumerate() {
        if start.elapsed() > LONGEST {
            let error = "These steps take too long. Use fewer in one call. Nothing was changed.";
            return Err(error.into());
        }
        let wrong = |error| format!("Step {}: {error} Nothing was changed.", number + 1);
        (mesh, selection) = step.apply(object, &mesh, selection).map_err(wrong)?;
    }
    let smooth = smooth(given.smooth, mesh.smooth)?;
    if smooth != mesh.smooth {
        mesh = SharedSolid::new(Solid {
            smooth,
            ..Solid::clone(&mesh)
        });
    }
    let answer = json!({
        "point_count": mesh.points.len(),
        "face_count": mesh.faces.len(),
        "selected": selected(&selection),
    });
    if mesh.is(&before) {
        return Ok(Outcome::Tell(answer));
    }
    editor.document.objects[place].mesh = Some(mesh);
    let what = format!("Changed the mesh of {}", given.object);
    Ok(Outcome::Done(what, answer))
}

/// What the last step made or used.
fn selected(selection: &Selection) -> Value {
    fn first<T: Serialize>(all: &BTreeSet<T>) -> Value {
        json!(all.iter().take(PAGE).collect::<Vec<_>>())
    }
    let (name, list) = match selection.kind {
        Kind::Points => ("points", first(&selection.points)),
        Kind::Edges => ("edges", first(&selection.edges)),
        Kind::Faces => ("faces", first(&selection.faces)),
    };
    json!({ "count": selection.len(), name: list })
}

impl Step {
    /// What this step works on.
    fn choose(
        &self,
        object: &Object,
        mesh: &SharedSolid,
        before: Selection,
    ) -> Result<Selection, String> {
        let ways = [
            !self.points.is_empty(),
            !self.edges.is_empty(),
            !self.faces.is_empty(),
            self.facing.is_some(),
            self.all,
        ];
        if ways.iter().filter(|way| **way).count() > 1 {
            return Err("give only one of points, edges, faces, facing and all.".into());
        }
        let missing = |what: &str| format!("there is no {what}. Numbers change with every step.");
        if self.within.is_some() && self.facing.is_none() && !self.all {
            return Err("within needs facing or all.".into());
        }
        let every = 0..mesh.faces.len() as u32;
        Ok(if !self.points.is_empty() {
            let mut points = self.points.iter();
            if let Some(point) = points.find(|&&point| point as usize >= mesh.points.len()) {
                return Err(missing(&format!("point {point}")));
            }
            Selection::of_points(self.points.iter().copied().collect())
        } else if !self.edges.is_empty() {
            let edges = self.edges.iter().map(|&[a, b]| solid::edge(a, b));
            let edges: BTreeSet<_> = edges.collect();
            if let Some([a, b]) = edges.iter().find(|&e| !mesh.links().edges.contains_key(e)) {
                return Err(missing(&format!("edge from {a} to {b}")));
            }
            Selection::of_edges(edges)
        } else if !self.faces.is_empty() {
            if let Some(face) = self.faces.iter().find(|face| !every.contains(face)) {
                return Err(missing(&format!("face {face}")));
            }
            Selection::of_faces(self.faces.iter().copied().collect())
        } else if let Some(facing) = self.facing {
            let facing = point(facing)?.normalize_or_zero();
            let near = 45_f32.to_radians().cos() - 1e-4;
            let faces = every.filter(|&face| direction(object, mesh, face).dot(facing) >= near);
            Selection::of_faces(self.inside(object, mesh, faces)?)
        } else if self.all {
            Selection::of_faces(self.inside(object, mesh, every)?)
        } else {
            before
        })
    }

    /// The faces that are in the box, if there is one.
    fn inside(
        &self,
        object: &Object,
        mesh: &Solid,
        faces: impl Iterator<Item = u32>,
    ) -> Result<BTreeSet<u32>, String> {
        let faces: BTreeSet<_> = match self.within {
            None => faces.collect(),
            Some([low, high]) => {
                let (low, high) = (point(low)? - 1e-4, point(high)? + 1e-4);
                let transform = object.transform();
                let middle = |face: u32| mesh.center(mesh.faces[face as usize].iter().copied());
                let faces = faces.filter(|&face| {
                    let middle = transform.transform_point3(middle(face));
                    middle.cmpge(low).all() && middle.cmple(high).all()
                });
                faces.collect()
            }
        };
        match faces.is_empty() {
            true => Err("no face looks that way or is there.".into()),
            false => Ok(faces),
        }
    }

    fn apply(
        &self,
        object: &Object,
        mesh: &SharedSolid,
        before: Selection,
    ) -> Result<(SharedSolid, Selection), String> {
        let selection = self.choose(object, mesh, before)?;
        let whole = matches!(self.tool, MeshTool::SubdivideSmooth | MeshTool::Symmetrize);
        if selection.is_empty() && !whole {
            return Err("say what it works on: points, edges, faces, facing or all.".into());
        }
        self.check_numbers()?;
        let segments = self.segments.unwrap_or(1);
        let at_once = |command| mesh_edit::change(&command, mesh, &selection).map_err(String::from);
        let (solid, new) = match self.tool {
            MeshTool::Select => return Ok((mesh.clone(), selection)),
            MeshTool::SelectLoop => {
                let mut found = BTreeSet::new();
                for edge in selection.to(Kind::Edges, mesh).edges {
                    if !found.contains(&edge) {
                        found.extend(mesh.loop_of(edge, mesh.links()));
                    }
                }
                return Ok((mesh.clone(), Selection::of_edges(found)));
            }
            MeshTool::Move => {
                let points = selection.all_points(mesh);
                let by = self.movement(object, mesh.center(points.iter().copied()))?;
                (mesh.moved(&points, by), selection)
            }
            MeshTool::Extrude => self.shape(Shaper::Extrude, object, mesh, &selection)?,
            MeshTool::Inset => self.shape(Shaper::Inset, object, mesh, &selection)?,
            MeshTool::Bevel => self.shape(Shaper::Bevel, object, mesh, &selection)?,
            MeshTool::Cut => {
                let ([edge], None) = (&self.edges[..], self.place.filter(|_| segments > 1)) else {
                    return Err(
                        "a cut needs exactly one edge, and a place only for one cut.".into(),
                    );
                };
                let place = self.place.unwrap_or(0.5);
                // From the first point as it was given, not from the lower number.
                let place = if edge[0] < edge[1] {
                    place
                } else {
                    1.0 - place
                };
                let (solid, lines) = mesh.cut(solid::edge(edge[0], edge[1]), place, segments);
                (solid, Selection::of_edges(lines))
            }
            MeshTool::Subdivide => at_once(MeshCommand::Subdivide)?,
            MeshTool::SubdivideSmooth => at_once(MeshCommand::SubdivideSmooth)?,
            MeshTool::Symmetrize => {
                let axis = self.axis.ok_or("it needs an axis: x, y or z.")?;
                at_once(MeshCommand::Symmetrize(axis as usize))?
            }
            MeshTool::Bridge => at_once(MeshCommand::Bridge)?,
            MeshTool::Connect => at_once(MeshCommand::Connect)?,
            MeshTool::Merge => at_once(MeshCommand::Merge)?,
            MeshTool::Fill => at_once(MeshCommand::Fill)?,
            MeshTool::Dissolve => at_once(MeshCommand::Dissolve)?,
            MeshTool::Flip => at_once(MeshCommand::Flip)?,
            MeshTool::Delete => at_once(MeshCommand::Delete)?,
        };
        check_size(&solid)?;
        Ok((SharedSolid::new(solid.check()?), new))
    }

    /// A number for another tool is a misunderstanding, so it isn't left out silently.
    fn check_numbers(&self) -> Result<(), String> {
        use MeshTool::*;
        let given = [
            (
                "amount",
                self.amount.is_some(),
                &[Extrude, Inset, Bevel][..],
            ),
            ("segments", self.segments.is_some(), &[Bevel, Cut]),
            ("place", self.place.is_some(), &[Cut]),
            ("axis", self.axis.is_some(), &[Symmetrize]),
            ("by", self.by.is_some(), &[Move]),
            ("turn", self.turn.is_some(), &[Move]),
            ("scale", self.scale.is_some(), &[Move]),
        ];
        for (name, is_given, tools) in given {
            if is_given && !tools.contains(&self.tool) {
                return Err(format!("this tool has no {name}."));
            }
        }
        if !(1..=12).contains(&self.segments.unwrap_or(1)) {
            return Err("segments should be from 1 to 12.".into());
        }
        if !(0.01..=0.99).contains(&self.place.unwrap_or(0.5)) {
            return Err("place should be from 0.01 to 0.99.".into());
        }
        Ok(())
    }

    fn shape(
        &self,
        shaper: Shaper,
        object: &Object,
        mesh: &SharedSolid,
        selection: &Selection,
    ) -> Result<(Solid, Selection), String> {
        let amount = self.amount.ok_or("it needs an amount, in meters.")?;
        let segments = self.segments.unwrap_or(1);
        let change = mesh_edit::use_tool(shaper, mesh, selection, segments, object.scale)?;
        let limits = mesh_edit::limits(shaper, Some(&change));
        if !limits.contains(&amount) {
            let (low, high) = (limits.start(), limits.end());
            return Err(format!(
                "the amount should be from {low} to {high} meters here."
            ));
        }
        let new = mesh_edit::changed_parts(shaper, selection.kind, &change);
        Ok((change.at(amount).scaled(1.0 / object.scale), new))
    }

    /// How points move in the mesh, around `center`.
    fn movement(&self, object: &Object, center: Vec3) -> Result<Mat4, String> {
        if self.by.is_none() && self.turn.is_none() && self.scale.is_none() {
            return Err("a move needs by, turn or scale.".into());
        }
        let vector = |given: Option<[f32; 3]>, usual| given.map_or(Ok(usual), point);
        let by = vector(self.by, Vec3::ZERO)?;
        let scale = vector(self.scale, Vec3::ONE)?;
        let turn = vector(self.turn, Vec3::ZERO)?;
        let turned = Object {
            rotation: turn,
            ..Object::default()
        };
        let transform = object.transform();
        let center = transform.transform_point3(center);
        let moved = Mat4::from_translation(center + by)
            * Mat4::from_scale_rotation_translation(scale, turned.turn(), Vec3::ZERO)
            * Mat4::from_translation(-center);
        Ok(transform.inverse() * moved * transform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::Command,
        tools::tests::{call, editor},
    };

    fn corners(editor: &mut Editor, name: &str) -> [Vec3; 2] {
        let known = call(editor, "get_objects", json!({ "objects": [name] })).unwrap();
        ["low", "high"].map(|end| serde_json::from_value(known[0]["box"][end].clone()).unwrap())
    }

    fn edit(editor: &mut Editor, steps: Value) -> Result<Value, String> {
        call(
            editor,
            "edit_mesh",
            json!({ "object": "Cube", "steps": steps }),
        )
    }

    #[test]
    fn sizes_and_places_are_in_the_world() {
        let mut editor = editor();
        let cube = &mut editor.document.objects[1];
        cube.scale = Vec3::new(2.0, 4.0, 1.0);
        cube.rotation.y = 90.0;
        let [low, high] = corners(&mut editor, "Cube");
        let up = json!([{ "tool": "extrude", "facing": [0, 1, 0], "amount": 1.5 }]);
        let answer = edit(&mut editor, up).unwrap();
        assert_eq!(answer["face_count"], 10);
        assert_eq!(answer["selected"]["count"], 1);
        let [new_low, new_high] = corners(&mut editor, "Cube");
        assert!(new_low.abs_diff_eq(low, 1e-4));
        assert!(new_high.abs_diff_eq(high + Vec3::Y * 1.5, 1e-4));
        let aside = json!([
            { "tool": "move", "facing": [0, 1, 0], "by": [3, 0, 0], "turn": [0, 90, 0] },
        ]);
        edit(&mut editor, aside).unwrap();
        // The top was 1 wide along x and 2 along z, and is the other way around now.
        let mesh = call(&mut editor, "get_mesh", json!({ "object": "Cube" })).unwrap();
        let points: Vec<Vec3> = serde_json::from_value(mesh["points"].clone()).unwrap();
        let top = points.iter().filter(|point| point.y > high.y + 1.0);
        let right = top.clone().map(|point| point.x).fold(f32::MIN, f32::max);
        let front = top.map(|point| point.z).fold(f32::MIN, f32::max);
        assert!((right - 4.0).abs() < 1e-3 && (front - 0.5).abs() < 1e-3);
        let faces = mesh["faces"].as_array().unwrap();
        assert!(
            faces
                .iter()
                .any(|face| face["facing"] == json!([0.0, 1.0, 0.0]))
        );
    }

    #[test]
    fn a_call_is_all_or_nothing() {
        let mut editor = editor();
        let before = editor.document.clone();
        let top = json!({ "tool": "inset", "facing": [0, 1, 0], "amount": 0.2 });
        let hole = json!([top, { "tool": "extrude", "amount": -0.5 }]);
        edit(&mut editor, hole).unwrap();
        call(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(editor.document, before);
        for wrong in [
            json!({ "tool": "inset", "amount": 5 }),
            json!({ "tool": "inset" }),
            json!({ "tool": "bevel", "faces": [99], "amount": 0.1 }),
            json!({ "tool": "bevel", "edges": [[0, 99]], "amount": 0.1 }),
            json!({ "tool": "flip", "amount": 0.1 }),
            json!({ "tool": "cut", "faces": [0] }),
            json!({ "tool": "move" }),
            json!({ "tool": "flip", "all": true, "faces": [0] }),
            json!({ "tool": "melt" }),
            json!({ "tool": "flip", "faces": [0], "within": [[-9, -9, -9], [9, 9, 9]] }),
            json!({ "tool": "flip", "all": true, "within": [[5, 5, 5], [9, 9, 9]] }),
        ] {
            assert!(edit(&mut editor, json!([top, wrong])).is_err(), "{wrong}");
            assert_eq!(editor.document, before);
        }
        // Too much to do at once.
        let many = vec![json!({ "tool": "subdivide", "all": true }); 12];
        assert!(edit(&mut editor, many.into()).is_err());
        // Looking for numbers makes no mesh.
        let answer = edit(
            &mut editor,
            json!([{ "tool": "select", "facing": [1, 0, 0] }]),
        );
        assert_eq!(answer.unwrap()["selected"]["count"], 1);
        let upper =
            json!([{ "tool": "select", "all": true, "within": [[-9, 0.4, -9], [9, 9, 9]] }]);
        assert_eq!(edit(&mut editor, upper).unwrap()["selected"]["count"], 5);
        assert_eq!(editor.document, before);
    }

    #[test]
    fn every_mesh_tool_works() {
        let mut editor = editor();
        let steps = json!([
            { "tool": "bevel", "all": true, "amount": 0.1, "segments": 3 },
            { "tool": "select", "facing": [0, 1, 0] },
            { "tool": "subdivide" },
            { "tool": "flip", "faces": [0] },
            { "tool": "flip" },
            { "tool": "delete" },
        ]);
        let answer = edit(&mut editor, steps).unwrap();
        assert!(answer["face_count"].as_u64().unwrap() > 20);
        editor.document.objects[1].mesh = None;
        let mesh = call(&mut editor, "get_mesh", json!({ "object": "Cube" })).unwrap();
        let face = mesh["faces"][0]["points"].clone();
        let steps = json!([
            { "tool": "connect", "points": [face[0], face[2]] },
            { "tool": "dissolve" },
            { "tool": "delete", "faces": [0] },
            { "tool": "fill", "points": face },
            { "tool": "select_loop", "edges": [[face[0], face[1]]] },
            { "tool": "cut", "edges": [[face[0], face[1]]], "segments": 2 },
            { "tool": "cut", "edges": [[face[1], face[2]]], "place": 0.2 },
            { "tool": "merge" },
            { "tool": "symmetrize", "axis": "x" },
            { "tool": "subdivide_smooth" },
        ]);
        edit(&mut editor, steps).unwrap();
        let text = serde_json::to_string(&editor.document.objects[1]).unwrap();
        let read: Object = serde_json::from_str(&text).unwrap();
        assert_eq!(read, editor.document.objects[1]);
    }

    #[test]
    fn a_mesh_can_be_made_from_points() {
        let mut editor = editor();
        let points = json!([[1, 0, 1], [3, 0, 1], [3, 0, 3], [1, 0, 3], [2, 2, 2]]);
        let faces = json!([[0, 1, 2, 3], [1, 0, 4], [2, 1, 4], [3, 2, 4], [0, 3, 4]]);
        let given = json!({ "name": "Roof", "points": points, "faces": faces, "smooth": 0 });
        let added = call(&mut editor, "add_mesh", given).unwrap();
        assert_eq!(added["added"], json!(["Roof"]));
        let known = call(&mut editor, "get_mesh", json!({ "object": "Roof" })).unwrap();
        let place = |value: &Value| serde_json::from_value::<Vec<Vec3>>(value.clone()).unwrap();
        assert_eq!(place(&known["points"]), place(&points));
        assert_eq!(known["faces"][0]["facing"], json!([0.0, -1.0, 0.0]));
        let object = call(&mut editor, "get_objects", json!({ "objects": ["Roof"] })).unwrap();
        assert_eq!(object[0]["mesh"], json!({ "points": 5, "faces": 5 }));
        assert_eq!(object[0]["position"], json!([2.0, 1.0, 2.0]));
        for wrong in [json!([[0, 1, 9]]), json!([[0, 1]]), json!([])] {
            let given = json!({ "name": "Bad", "points": points, "faces": wrong });
            assert!(call(&mut editor, "add_mesh", given).is_err());
        }
        // Splitting one large face takes too long.
        let circle = (0..3000).map(|at| (at as f32 / 3000.0 * std::f32::consts::TAU).sin_cos());
        let circle: Vec<_> = circle.map(|(x, z)| [x, 0.0, z]).collect();
        let face: Vec<_> = (0..3000).collect();
        let given = json!({ "name": "Disc", "points": circle, "faces": [face] });
        assert!(call(&mut editor, "add_mesh", given).is_err());
        // Another shape takes the place of the mesh, as in the Inspector.
        let set = json!({ "changes": [{ "object": "Roof", "set": { "shape": "sphere" } }] });
        call(&mut editor, "change_objects", set).unwrap();
        assert!(editor.document.objects.last().unwrap().mesh.is_none());
        let tree = json!({ "objects": [{ "shape": "tree" }] });
        call(&mut editor, "add_objects", tree).unwrap();
        assert!(call(&mut editor, "get_mesh", json!({ "object": "Tree" })).is_err());
    }

    #[test]
    fn a_person_can_model_at_the_same_time() {
        let mut editor = editor();
        editor.run_for_tool(Command::Select(Some(1)));
        editor.run_for_tool(Command::Mesh(MeshCommand::Toggle));
        editor.run_for_tool(Command::Mesh(MeshCommand::SelectAll));
        call(&mut editor, "move_camera", json!({ "object": "Lamp" })).unwrap();
        let lamp = editor.document.objects[2].position;
        assert!(editor.looks_at().abs_diff_eq(lamp, 1e-3));
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Lamp"] }),
        )
        .unwrap();
        assert_eq!(editor.document.objects.len(), 4);
        assert!(editor.document.objects[1].mesh.is_none() && editor.editing.is_some());
        edit(&mut editor, json!([{ "tool": "delete", "faces": [0] }])).unwrap();
        // What was selected may not be there any more.
        assert!(editor.editing.as_ref().unwrap().selection.is_empty());
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Ground"] }),
        )
        .unwrap();
        assert!(editor.editing.is_some() && editor.selected == [0]);
        // Undo moves it down again. The person must not go on with the object that is there now.
        let mut other = editor.document.objects[0].clone();
        other.name = "First".into();
        editor.document.objects.insert(0, other);
        editor.selected = vec![1];
        editor.editing = None;
        editor.run_for_tool(Command::Mesh(MeshCommand::Toggle));
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["First"] }),
        )
        .unwrap();
        assert!(editor.editing.is_some());
        call(&mut editor, "undo", json!({})).unwrap();
        assert!(editor.editing.is_none());
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["First"] }),
        )
        .unwrap();
        call(
            &mut editor,
            "delete_objects",
            json!({ "objects": ["Cube"] }),
        )
        .unwrap();
        assert!(editor.editing.is_none() && editor.document.objects.len() == 2);
    }
}
