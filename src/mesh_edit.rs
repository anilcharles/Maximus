//! Modelling an object in the viewport: what is selected of its mesh, and the tools for it.
//!
//! solid.rs has what the tools do to a mesh. mesh_ui.rs draws all of this.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use egui::{Key, Modifiers, Pos2, Rect, Vec2, vec2};
use glam::{Mat4, Vec3};

use crate::{
    camera::Camera,
    document::{Object, Shape},
    editor::{Command, Editor, Level, Play, Tool},
    solid::{Change, Edge, MOST_POINTS, SharedSolid, Solid},
};

/// What a click selects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Points,
    Edges,
    Faces,
}

impl Kind {
    pub const ALL: [(Self, &str); 3] = [
        (Self::Points, "Points"),
        (Self::Edges, "Edges"),
        (Self::Faces, "Faces"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Element {
    Point(u32),
    Edge(Edge),
    Face(u32),
}

/// The selected parts of a mesh. Only the list for `kind` has something in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Selection {
    pub kind: Kind,
    pub points: BTreeSet<u32>,
    pub edges: BTreeSet<Edge>,
    pub faces: BTreeSet<u32>,
}

impl Selection {
    pub fn nothing(kind: Kind) -> Self {
        Self {
            kind,
            points: BTreeSet::new(),
            edges: BTreeSet::new(),
            faces: BTreeSet::new(),
        }
    }

    pub fn of_points(points: BTreeSet<u32>) -> Self {
        Self {
            points,
            ..Self::nothing(Kind::Points)
        }
    }

    pub fn of_edges(edges: BTreeSet<Edge>) -> Self {
        Self {
            edges,
            ..Self::nothing(Kind::Edges)
        }
    }

    pub fn of_faces(faces: BTreeSet<u32>) -> Self {
        Self {
            faces,
            ..Self::nothing(Kind::Faces)
        }
    }

    fn all(kind: Kind, mesh: &SharedSolid) -> Self {
        match kind {
            Kind::Points => Self::of_points((0..mesh.points.len() as u32).collect()),
            Kind::Edges => Self::of_edges(mesh.links().edges.keys().copied().collect()),
            Kind::Faces => Self::of_faces((0..mesh.faces.len() as u32).collect()),
        }
    }

    pub fn len(&self) -> usize {
        self.points.len() + self.edges.len() + self.faces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every point that a selected part has.
    pub fn all_points(&self, solid: &Solid) -> BTreeSet<u32> {
        let of_faces = self.faces.iter().flat_map(|&f| &solid.faces[f as usize]);
        let points = self.points.iter().chain(self.edges.iter().flatten());
        points.chain(of_faces).copied().collect()
    }

    /// The parts of another kind that are selected completely.
    pub fn to(&self, kind: Kind, mesh: &SharedSolid) -> Self {
        if kind == self.kind {
            return self.clone();
        }
        let points = self.all_points(mesh);
        let is_whole = |corners: &[u32]| corners.iter().all(|corner| points.contains(corner));
        match kind {
            Kind::Points => Self::of_points(points),
            // Not the edges between two selected faces that only touch at their corners.
            Kind::Edges if self.kind == Kind::Faces => {
                let edges = mesh.links().edges.iter();
                let edges = edges.filter(|(_, near)| near.iter().any(|f| self.faces.contains(f)));
                Self::of_edges(edges.map(|(edge, _)| *edge).collect())
            }
            Kind::Edges => {
                let edges = mesh.links().edges.keys().copied();
                Self::of_edges(edges.filter(|edge| is_whole(edge)).collect())
            }
            Kind::Faces => {
                let faces = mesh.faces.iter().enumerate();
                let whole = faces.filter(|(_, face)| is_whole(face));
                Self::of_faces(whole.map(|(index, _)| index as u32).collect())
            }
        }
    }

    pub fn has(&self, element: Element) -> bool {
        match element {
            Element::Point(point) => self.points.contains(&point),
            Element::Edge(edge) => self.edges.contains(&edge),
            Element::Face(face) => self.faces.contains(&face),
        }
    }

    fn add(&mut self, element: Element) {
        match element {
            Element::Point(point) => self.points.insert(point),
            Element::Edge(edge) => self.edges.insert(edge),
            Element::Face(face) => self.faces.insert(face),
        };
    }

    fn remove(&mut self, element: Element) {
        match element {
            Element::Point(point) => self.points.remove(&point),
            Element::Edge(edge) => self.edges.remove(&edge),
            Element::Face(face) => self.faces.remove(&face),
        };
    }
}

/// The tools with numbers that can still be changed afterwards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shaper {
    Extrude,
    Inset,
    Bevel,
    Cut,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MeshCommand {
    /// Starts to model the selected object, or stops.
    Toggle,
    Choose(Kind),
    SelectAll,
    /// Everything that goes on in the same line as an edge.
    SelectLoop(Edge),
    /// With a place in the window, the size follows the mouse from there until a click.
    Start(Shaper, Option<Pos2>),
    /// Waits for a click on the edge to cut around, or stops waiting.
    ToggleCut,
    /// Across this edge, and how far along it.
    Cut(Edge, f32),
    Subdivide,
    /// Splits every face and rounds the whole shape.
    SubdivideSmooth,
    /// Along x, y or z, counted from 0.
    Symmetrize(usize),
    Bridge,
    Connect,
    Merge,
    Fill,
    Dissolve,
    Flip,
    Delete,
}

/// The last use of a tool. Its numbers can be changed until something else changes the mesh.
pub struct Step {
    pub shaper: Shaper,
    pub amount: f32,
    /// Of a bevel, or how many cuts.
    pub segments: u32,
    before: SharedSolid,
    selected_before: Selection,
    after: SharedSolid,
    /// Of the object, when the step started. Amounts are in meters because of it.
    scale: Vec3,
    /// Nothing for a cut, which has an edge instead.
    change: Option<Change>,
    edge: Edge,
    /// While the mouse decides the amount: where it started, and how much each point of the
    /// window counts.
    following: Option<(Pos2, Vec2)>,
}

impl Step {
    /// The amounts that make sense.
    pub fn limits(&self) -> std::ops::RangeInclusive<f32> {
        limits(self.shaper, self.change.as_ref())
    }
}

/// Points that follow the mouse, as a part of `Drag`.
pub struct Held {
    before: SharedSolid,
    /// `before`, or with the selected faces extruded.
    start: SharedSolid,
    selected_before: Selection,
    points: BTreeSet<u32>,
}

/// Which parts of the mesh can be seen, by their place in the mesh.
pub struct Seen {
    pub points: Vec<bool>,
    pub edges: BTreeSet<Edge>,
    pub faces: Vec<bool>,
}

/// What `Seen` depends on.
type SeenFrom = (Camera, Rect, Mat4, SharedSolid);

/// An object that is being modelled.
pub struct MeshEdit {
    index: usize,
    shape: Shape,
    /// The object's shape as a mesh. The object only gets a mesh of its own when that changes.
    converted: Option<SharedSolid>,
    /// The version of the mesh that everything else here is about.
    known: SharedSolid,
    pub selection: Selection,
    pub step: Option<Step>,
    /// Waiting for a click on an edge to cut.
    pub cutting: bool,
    /// True from the click that ended a step until the button is let go.
    pub ending_click: bool,
    /// Where a box around the parts to select was started.
    pub box_from: Option<Pos2>,
    /// Why the last tool did nothing.
    pub note: Option<&'static str>,
    /// What was selected in earlier versions of the mesh, for undo.
    earlier: Vec<(SharedSolid, Selection)>,
    seen: RefCell<Option<(SeenFrom, Rc<Seen>)>>,
}

impl MeshEdit {
    /// Follows its object when others before it in the list are deleted.
    pub fn move_up(&mut self, places: usize) {
        self.index -= places;
    }
}

/// How many triangles may be tested to find out what can be seen. Beyond that, only parts that
/// face away are hidden.
const SEEN_TESTS: usize = 1_000_000;
/// How close to a part a click has to be, in points of the window.
const REACH: f32 = 10.0;
/// For a cut there is nothing else to click, so it takes the nearest edge from further away.
const CUT_REACH: f32 = 60.0;

/// The amounts that make sense for a tool.
pub fn limits(shaper: Shaper, change: Option<&Change>) -> std::ops::RangeInclusive<f32> {
    match (shaper, change) {
        (Shaper::Extrude, _) => -1000.0..=1000.0,
        (Shaper::Cut, _) => 0.01..=0.99,
        (_, Some(change)) => 0.0..=change.limit.min(1000.0),
        (_, None) => 0.0..=1000.0,
    }
}

/// What is selected after a tool, if this kind was before.
pub fn changed_parts(shaper: Shaper, kind: Kind, change: &Change) -> Selection {
    match (shaper, kind) {
        (Shaper::Extrude, Kind::Edges) | (Shaper::Bevel, Kind::Points | Kind::Edges) => {
            Selection::of_edges(change.edges.clone())
        }
        _ => Selection::of_faces(change.faces.clone()),
    }
}

/// What a tool without numbers makes of a mesh, and what is selected then.
pub fn change(
    command: &MeshCommand,
    mesh: &SharedSolid,
    selection: &Selection,
) -> Result<(Solid, Selection), &'static str> {
    let kind = selection.kind;
    let faces = || selection.to(Kind::Faces, mesh).faces;
    match command {
        MeshCommand::Subdivide => match faces() {
            faces if faces.is_empty() => Err("Select one or more faces to subdivide."),
            faces => {
                let (solid, new) = mesh.subdivide(&faces);
                Ok((solid, Selection::of_faces(new)))
            }
        },
        MeshCommand::SubdivideSmooth | MeshCommand::Symmetrize(_) => {
            let corners: usize = mesh.faces.iter().map(Vec::len).sum();
            let most = match command {
                MeshCommand::Symmetrize(_) => mesh.points.len() * 2 + corners,
                // A point for each old one, each edge and each face.
                _ => mesh.points.len() + corners * 2,
            };
            if most > MOST_POINTS {
                return Err("The mesh would get too large.");
            }
            let solid = match command {
                MeshCommand::Symmetrize(axis) => mesh.symmetrize(*axis),
                _ => mesh.subdivide_smooth(),
            };
            Ok((solid, Selection::nothing(kind)))
        }
        MeshCommand::Bridge => {
            let (faces, edges) = match kind {
                Kind::Faces => (faces(), BTreeSet::new()),
                _ => (BTreeSet::new(), selection.to(Kind::Edges, mesh).edges),
            };
            let bridged = mesh.bridge(&faces, &edges);
            bridged.map(|(solid, new)| (solid, Selection::of_faces(new)))
        }
        MeshCommand::Connect => {
            let edges = mesh.connect(&selection.all_points(mesh));
            edges.map(|(solid, new)| (solid, Selection::of_edges(new)))
        }
        MeshCommand::Merge => {
            let point = mesh.merge(&selection.all_points(mesh));
            point.map(|(solid, new)| (solid, Selection::of_points(new.into_iter().collect())))
        }
        MeshCommand::Fill => {
            let new = mesh.fill(&selection.all_points(mesh));
            new.map(|(solid, new)| (solid, Selection::of_faces(new)))
        }
        MeshCommand::Dissolve => {
            let solid = match kind {
                Kind::Edges => mesh.dissolve(&selection.edges),
                _ => Err("Choose Edges, and select the edges to take away."),
            };
            solid.map(|solid| (solid, Selection::nothing(kind)))
        }
        MeshCommand::Flip => match faces() {
            faces if faces.is_empty() => Err("Select one or more faces to turn around."),
            faces => Ok((mesh.flip(&faces), selection.clone())),
        },
        MeshCommand::Delete => {
            let links = mesh.links();
            let faces: BTreeSet<u32> = match kind {
                Kind::Points => (selection.points.iter())
                    .flat_map(|&point| links.around[point as usize].iter().copied())
                    .collect(),
                Kind::Edges => (selection.edges.iter())
                    .flat_map(|edge| links.edges[edge].iter().copied())
                    .collect(),
                Kind::Faces => selection.faces.clone(),
            };
            match faces.is_empty() {
                true => Err("Nothing of the mesh is selected."),
                false => Ok((mesh.without(&faces), Selection::nothing(kind))),
            }
        }
        _ => Err("This only works in the viewport."),
    }
}

/// What a tool does to the mesh, in meters.
pub fn use_tool(
    shaper: Shaper,
    mesh: &SharedSolid,
    selection: &Selection,
    segments: u32,
    scale: Vec3,
) -> Result<Change, &'static str> {
    let solid = Solid::clone(mesh).scaled(scale);
    match shaper {
        Shaper::Extrude if selection.kind == Kind::Edges => solid.extrude_edges(&selection.edges),
        Shaper::Extrude => solid.extrude(&selection.to(Kind::Faces, mesh).faces),
        Shaper::Inset => solid.inset(&selection.to(Kind::Faces, mesh).faces),
        Shaper::Bevel => solid.bevel(&selection.to(Kind::Edges, mesh).edges, segments),
        Shaper::Cut => Err(""),
    }
}

impl Editor {
    /// What is being modelled, if it can be changed right now.
    pub fn modelling(&self) -> Option<&MeshEdit> {
        self.editing.as_ref().filter(|_| self.can_edit())
    }

    /// The mesh that is being modelled. Nothing if it was changed from somewhere else and
    /// `check_editing` doesn't know that yet, because what is selected may not be there any more.
    pub fn mesh(&self) -> Option<SharedSolid> {
        let editing = self.modelling()?;
        self.current_mesh().filter(|mesh| mesh.is(&editing.known))
    }

    fn current_mesh(&self) -> Option<SharedSolid> {
        let editing = self.editing.as_ref()?;
        let object = self.document.objects.get(editing.index)?;
        object.mesh.clone().or_else(|| editing.converted.clone())
    }

    /// True if Delete takes away a part of the mesh, and not an object or keys. Keys can only be
    /// selected if that was done after the last change to the mesh or its selection.
    pub fn deletes_from_mesh(&self) -> bool {
        self.editing.is_some() && !self.timeline.has_selected_keys()
    }

    /// The object that is being modelled.
    fn modelled(&self) -> Option<Object> {
        let object = self.document.objects.get(self.modelling()?.index)?;
        Some(self.shown(object))
    }

    /// From the mesh to the world.
    pub fn mesh_transform(&self) -> Mat4 {
        self.modelled()
            .map_or(Mat4::IDENTITY, |object| object.transform_at(self.time))
    }

    pub fn can_model(&self) -> bool {
        self.can_edit()
            && self.is_scene_seen()
            && self.selected_object().is_some_and(Object::can_be_modelled)
    }

    /// True while a click or a movement of the mouse belongs to a tool.
    pub fn is_following(&self) -> bool {
        let step = self
            .editing
            .as_ref()
            .and_then(|editing| editing.step.as_ref());
        step.is_some_and(|step| step.following.is_some())
    }

    /// Stops modelling if the object is not there or not selected any more, and starts with an
    /// empty selection if something else changed its mesh.
    pub fn check_editing(&mut self) {
        let Some(editing) = &self.editing else { return };
        let object = self.document.objects.get(editing.index);
        let is_same =
            object.is_some_and(|object| object.mesh.is_some() || object.shape == editing.shape);
        let mesh = self.current_mesh().filter(|_| is_same);
        let is_here = self.selected == [editing.index] && self.example.is_none();
        let Some(mesh) = mesh.filter(|_| is_here) else {
            self.editing = None;
            return;
        };
        if let Some(editing) = &mut self.editing
            && !editing.known.is(&mesh)
        {
            editing.known = mesh;
            editing.selection = Selection::nothing(editing.selection.kind);
            editing.step = None;
            editing.note = None;
        }
    }

    fn toggle_modelling(&mut self) {
        if self.editing.take().is_some() {
            return;
        }
        let (Some(&index), Some(object)) = (self.selected.last(), self.selected_object()) else {
            return;
        };
        let shape = object.shape;
        let (converted, known) = match &object.mesh {
            Some(mesh) => (None, mesh.clone()),
            None => match self.library.solid(shape) {
                Some(solid) => {
                    let mesh = SharedSolid::new(solid);
                    (Some(mesh.clone()), mesh)
                }
                None => {
                    let text = "Trees, grass, lamps, cameras and imported models can't be edited. \
                                Choose another object or shape.";
                    self.say(Level::Warning, text);
                    self.alert = Some(text.into());
                    return;
                }
            },
        };
        self.selected = vec![index];
        self.editing = Some(MeshEdit {
            index,
            shape,
            converted,
            known,
            selection: Selection::nothing(Kind::Faces),
            step: None,
            cutting: false,
            ending_click: false,
            box_from: None,
            note: None,
            earlier: Vec::new(),
            seen: RefCell::new(None),
        });
    }

    /// Changes the mesh, without remembering anything.
    fn put(&mut self, mesh: SharedSolid) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        if let Some(object) = self.document.objects.get_mut(editing.index) {
            editing.known = mesh.clone();
            let is_shape = editing
                .converted
                .as_ref()
                .is_some_and(|shape| shape.is(&mesh));
            object.mesh = (!is_shape).then_some(mesh);
        }
    }

    /// Writes down what is selected, for when undo brings this mesh back.
    pub fn remember_selection(&mut self) {
        if let (Some(mesh), Some(editing)) = (self.mesh(), &mut self.editing) {
            editing.earlier.retain(|(known, _)| !known.is(&mesh));
            editing.earlier.push((mesh, editing.selection.clone()));
            let points = |(mesh, _): &(SharedSolid, _)| mesh.points.len();
            while editing.earlier.len() > 200
                || editing.earlier.len() > 10
                    && editing.earlier.iter().map(points).sum::<usize>() > MOST_POINTS
            {
                editing.earlier.remove(0);
            }
        }
    }

    /// Call when undo or redo changed the document.
    pub fn recall_selection(&mut self) {
        self.check_editing();
        let mesh = self.mesh();
        if let (Some(mesh), Some(editing)) = (mesh, &mut self.editing) {
            let known = editing.earlier.iter().find(|(known, _)| known.is(&mesh));
            if let Some((_, selection)) = known {
                editing.selection = selection.clone();
            }
            editing.step = None;
            editing.note = None;
        }
    }

    fn change_mesh(&mut self, solid: Solid, selection: Selection) {
        self.remember_selection();
        self.put(SharedSolid::new(solid));
        if let Some(editing) = &mut self.editing {
            editing.selection = selection;
            editing.step = None;
            editing.note = None;
        }
    }

    pub fn set_smooth(&mut self, smooth: f32) {
        if let (Some(mesh), Some(editing)) = (self.mesh(), &self.editing) {
            let selection = editing.selection.clone();
            let solid = Solid {
                smooth,
                ..Solid::clone(&mesh)
            };
            self.change_mesh(solid, selection);
        }
    }

    pub fn run_mesh_command(&mut self, command: MeshCommand) {
        if command == MeshCommand::Toggle {
            return self.toggle_modelling();
        }
        self.timeline.select_nothing();
        let Some(mesh) = self.mesh() else { return };
        let Some(editing) = &mut self.editing else {
            return;
        };
        editing.note = None;
        let kind = editing.selection.kind;
        let selection = editing.selection.clone();
        let result = match command {
            MeshCommand::Toggle => return,
            MeshCommand::Choose(kind) => {
                editing.selection = selection.to(kind, &mesh);
                return;
            }
            MeshCommand::SelectAll => {
                editing.selection = Selection::all(kind, &mesh);
                return;
            }
            MeshCommand::SelectLoop(edge) => {
                editing
                    .selection
                    .edges
                    .extend(mesh.loop_of(edge, mesh.links()));
                return;
            }
            MeshCommand::ToggleCut => {
                editing.cutting = !editing.cutting;
                return;
            }
            MeshCommand::Start(shaper, from) => {
                editing.cutting = false;
                self.start_step(shaper, from, [0, 0]);
                return;
            }
            MeshCommand::Cut(edge, place) => {
                editing.cutting = false;
                self.start_step(Shaper::Cut, None, edge);
                self.adjust_step(place, 1);
                return;
            }
            _ => change(&command, &mesh, &selection),
        };
        match result {
            Ok((solid, selection)) => self.change_mesh(solid, selection),
            Err(note) => editing.note = Some(note),
        }
    }

    fn start_step(&mut self, shaper: Shaper, from: Option<Pos2>, edge: Edge) {
        let (Some(mesh), Some(editing)) = (self.mesh(), &self.editing) else {
            return;
        };
        let selection = editing.selection.clone();
        let scale = self.modelled().map_or(Vec3::ONE, |object| object.scale);
        let change = match shaper {
            Shaper::Cut => None,
            _ => match use_tool(shaper, &mesh, &selection, 1, scale) {
                Ok(change) => Some(change),
                Err(note) => {
                    if let Some(editing) = &mut self.editing {
                        editing.note = Some(note);
                    }
                    return;
                }
            },
        };
        let following = from.map(|from| (from, self.follow(shaper, change.as_ref())));
        self.remember_selection();
        let mut step = Step {
            shaper,
            amount: 0.0,
            segments: 1,
            before: mesh.clone(),
            selected_before: selection,
            after: mesh,
            scale,
            change,
            edge,
            following,
        };
        let limit = *step.limits().end();
        // From a menu, a size that can be seen and then changed.
        step.amount = match shaper {
            _ if from.is_some() => 0.0,
            Shaper::Extrude => 0.25,
            _ => 0.1_f32.min(limit / 2.0),
        };
        let (amount, segments) = (step.amount, step.segments);
        if let Some(editing) = &mut self.editing {
            editing.step = Some(step);
        }
        if shaper != Shaper::Cut {
            self.adjust_step(amount, segments);
        }
    }

    /// How much the amount changes for each point that the mouse moves.
    fn follow(&self, shaper: Shaper, change: Option<&Change>) -> Vec2 {
        let place = self.middle_of_selection().unwrap_or(Vec3::ZERO);
        let size = self.viewport.point_size(place);
        if shaper != Shaper::Extrude {
            return vec2(size, -size) / 2.0_f32.sqrt();
        }
        // Along the way that the first face goes, as it is seen in the window.
        let turn = self
            .modelled()
            .map_or(glam::Quat::IDENTITY, |object| object.turn());
        let direction = turn * change.map_or(Vec3::Y, Change::direction);
        let length = 100.0 * size;
        let ends = [Vec3::ZERO, direction * length].map(|by| self.viewport.project(place + by));
        match ends {
            [Some(from), Some(to)] if (to - from).length() > 25.0 => {
                (to - from) * length / (to - from).length_sq()
            }
            // Towards the camera, so up is as good as any other way.
            _ => vec2(0.0, -size),
        }
    }

    /// Uses other numbers for the last step.
    pub fn adjust_step(&mut self, amount: f32, segments: u32) {
        let Some(mesh) = self.mesh() else { return };
        let Some(mut step) = self
            .editing
            .as_mut()
            .and_then(|editing| editing.step.take())
        else {
            return;
        };
        if !step.after.is(&mesh) {
            return;
        }
        if step.shaper == Shaper::Bevel && segments != step.segments {
            let (before, selected) = (&step.before, &step.selected_before);
            let change = use_tool(step.shaper, before, selected, segments, step.scale);
            step.change = change.ok().or(step.change);
        }
        step.segments = segments;
        let limits = step.limits();
        step.amount = amount.clamp(*limits.start(), *limits.end());
        let kind = step.selected_before.kind;
        let (solid, selection) = match &step.change {
            Some(change) => {
                let selection = changed_parts(step.shaper, kind, change);
                (change.at(step.amount).scaled(1.0 / step.scale), selection)
            }
            None => {
                let (solid, new) = step.before.cut(step.edge, step.amount, segments);
                (solid, Selection::of_edges(new))
            }
        };
        // At 0 nothing has happened yet, so that stopping there leaves nothing to undo.
        step.after = if step.amount == 0.0 && step.following.is_some() {
            step.before.clone()
        } else {
            SharedSolid::new(solid)
        };
        self.put(step.after.clone());
        if let Some(editing) = &mut self.editing {
            editing.selection = if step.after.is(&step.before) {
                step.selected_before.clone()
            } else {
                selection
            };
            editing.step = Some(step);
        }
    }

    /// Lets the size of the last step follow the mouse.
    pub fn follow_mouse(&mut self, pointer: Pos2, snap: bool) {
        let step = self
            .editing
            .as_ref()
            .and_then(|editing| editing.step.as_ref());
        let Some((step, (from, each))) = step.and_then(|step| Some((step, step.following?))) else {
            return;
        };
        let mut amount = (pointer - from).dot(each);
        if snap {
            let grid = if step.shaper == Shaper::Extrude {
                0.25
            } else {
                0.05
            };
            amount = (amount / grid).round() * grid;
        }
        if amount != step.amount {
            let segments = step.segments;
            self.adjust_step(amount, segments);
        }
    }

    /// Keeps a size that follows the mouse, or takes the step back.
    pub fn end_step(&mut self, keep: bool) {
        if !self.is_following() {
            return;
        }
        let Some(step) = self
            .editing
            .as_mut()
            .and_then(|editing| editing.step.take())
        else {
            return;
        };
        if keep && !step.after.is(&step.before) {
            if let Some(editing) = &mut self.editing {
                editing.step = Some(Step {
                    following: None,
                    ..step
                });
            }
        } else {
            self.put(step.before);
            if let Some(editing) = &mut self.editing {
                editing.selection = step.selected_before;
            }
        }
    }

    /// The last step, if its numbers can still be changed.
    pub fn last_step(&self) -> Option<&Step> {
        let mesh = self.mesh()?;
        let step = self.modelling()?.step.as_ref()?;
        step.after.is(&mesh).then_some(step)
    }

    /// The middle of the selected points, in the world.
    fn middle_of_selection(&self) -> Option<Vec3> {
        let mesh = self.mesh()?;
        let points = self.modelling()?.selection.all_points(&mesh);
        if points.is_empty() {
            return None;
        }
        let middle = mesh.center(points);
        Some(self.mesh_transform().transform_point3(middle))
    }

    /// An object in place of the selected points, so that the same handles move both.
    pub fn stand_in(&self) -> Option<Object> {
        if self.is_following() || self.modelling()?.cutting {
            return None;
        }
        Some(Object {
            position: self.middle_of_selection()?,
            rotation: self.modelled()?.rotation,
            ..Object::default()
        })
    }

    /// Takes hold of the selected points. With `extrude`, of new faces in the same place.
    pub fn hold_points(&mut self, extrude: bool) -> Option<Held> {
        let before = self.mesh()?;
        let selected_before = self.modelling()?.selection.clone();
        self.remember_selection();
        let mut start = before.clone();
        let scale = self.modelled()?.scale;
        if extrude
            && let Ok(change) = use_tool(Shaper::Extrude, &before, &selected_before, 1, scale)
        {
            start = SharedSolid::new(change.at(0.0).scaled(1.0 / scale));
            let editing = self.editing.as_mut()?;
            editing.selection = match selected_before.kind {
                Kind::Edges => Selection::of_edges(change.edges),
                _ => Selection::of_faces(change.faces),
            };
        }
        self.put(start.clone());
        self.timeline.select_nothing();
        let editing = self.editing.as_mut()?;
        editing.step = None;
        editing.note = None;
        Some(Held {
            points: editing.selection.all_points(&start),
            before,
            start,
            selected_before,
        })
    }

    /// Moves held points like the object that stands in for them.
    pub fn move_points(&mut self, held: &Held, from: &Object, to: &Object) {
        if from == to {
            return self.put(held.start.clone());
        }
        let mesh = self.mesh_transform();
        let by = to.transform() * from.transform().inverse();
        let moved = held.start.moved(&held.points, mesh.inverse() * by * mesh);
        if moved.points.iter().all(|point| point.is_finite()) {
            self.put(SharedSolid::new(moved));
        }
    }

    /// Call when the held points are let go. Without `keep` they go back.
    pub fn let_go_of_points(&mut self, held: Held, keep: bool) {
        let moved = self.mesh().is_some_and(|mesh| !mesh.is(&held.start));
        if keep && moved {
            return;
        }
        self.put(held.before);
        if let Some(editing) = &mut self.editing {
            editing.selection = held.selected_before;
        }
    }

    /// Which parts of the mesh can be seen from the camera.
    pub fn seen(&self) -> Option<Rc<Seen>> {
        let (editing, mesh) = (self.modelling()?, self.mesh()?);
        let transform = self.mesh_transform();
        let from = (self.camera, self.viewport.rect, transform, mesh.clone());
        if let Some((known, seen)) = &*editing.seen.borrow()
            && (known.0, known.1, known.2) == (from.0, from.1, from.2)
            && known.3.is(&mesh)
        {
            return Some(seen.clone());
        }
        let camera = transform.inverse().transform_point3(self.camera.position);
        let faces_camera: Vec<bool> = (0..mesh.faces.len() as u32)
            .map(|face| {
                let place = mesh.points[mesh.faces[face as usize][0] as usize];
                mesh.normal(face).dot(camera - place) > 0.0
            })
            .collect();
        let links = mesh.links();
        let drawn = &mesh.drawn().mesh;
        let parts = mesh.points.len() + links.edges.len() + mesh.faces.len();
        let test_all = parts * (drawn.indices.len() / 3) <= SEEN_TESTS;
        let in_front = |place: Vec3| {
            // Not by itself.
            !test_all || !(drawn.hit(camera, place - camera)).is_some_and(|far| far < 0.999)
        };
        let any_faces = |near: &[u32]| near.iter().any(|&face| faces_camera[face as usize]);
        let seen = Rc::new(Seen {
            points: (mesh.points.iter().zip(&links.around))
                .map(|(&place, near)| any_faces(near) && in_front(place))
                .collect(),
            edges: (links.edges.iter())
                .filter(|(edge, near)| any_faces(near) && in_front(mesh.center(**edge)))
                .map(|(edge, _)| *edge)
                .collect(),
            faces: (mesh.faces.iter().enumerate())
                .map(|(index, face)| {
                    faces_camera[index] && in_front(mesh.center(face.iter().copied()))
                })
                .collect(),
        });
        *editing.seen.borrow_mut() = Some((from, seen.clone()));
        Some(seen)
    }

    /// The part of the mesh at a point in the window.
    pub fn element_at(&self, point: Pos2) -> Option<Element> {
        let mesh = self.mesh()?;
        let transform = self.mesh_transform();
        match self.modelling()?.selection.kind {
            Kind::Points => {
                let seen = self.seen()?;
                let near = mesh
                    .points
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &place)| {
                        let place = self.viewport.project(transform.transform_point3(place))?;
                        let far = place.distance(point);
                        (seen.points[index] && far < REACH).then_some((index as u32, far))
                    });
                let nearest = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
                Some(Element::Point(nearest.0))
            }
            Kind::Edges => Some(Element::Edge(self.edge_at(point, REACH)?.0)),
            Kind::Faces => {
                let inverse = transform.inverse();
                let from = inverse.transform_point3(self.camera.position);
                let along = inverse.transform_vector3(self.viewport.ray(point));
                let drawn = mesh.drawn();
                let (triangle, _) = drawn.mesh.hit_triangle(from, along)?;
                Some(Element::Face(drawn.faces[triangle]))
            }
        }
    }

    /// The edge at a point in the window, and how far along it that is.
    fn edge_at(&self, point: Pos2, reach: f32) -> Option<(Edge, f32)> {
        let (mesh, seen) = (self.mesh()?, self.seen()?);
        let transform = self.mesh_transform();
        let near = seen.edges.iter().filter_map(|&edge| {
            let places = edge.map(|end| transform.transform_point3(mesh.points[end as usize]));
            let [from, to] = [
                self.viewport.project(places[0])?,
                self.viewport.project(places[1])?,
            ];
            let along = to - from;
            let part = ((point - from).dot(along) / along.length_sq().max(1e-3)).clamp(0.0, 1.0);
            let far = point.distance(from + along * part);
            // Further away, the same part of a line looks shorter.
            let depth = |place: Vec3| (place - self.camera.position).dot(self.camera.forward());
            let [near, end] = places.map(depth);
            let real = part * near / (end + part * (near - end)).max(1e-6);
            (far < reach).then_some((edge, real, far))
        });
        let nearest = near.min_by(|a, b| a.2.total_cmp(&b.2))?;
        Some((nearest.0, nearest.1))
    }

    /// Where a click would cut: the edge, how far along it, and the line around the mesh.
    pub fn cut_at(&self, point: Pos2, snap: bool) -> Option<(Edge, f32, Vec<Vec3>)> {
        let (edge, mut place) = self.edge_at(point, CUT_REACH)?;
        if snap {
            place = (place * 10.0).round() / 10.0;
        }
        let place = place.clamp(0.02, 0.98);
        let (mesh, transform) = (self.mesh()?, self.mesh_transform());
        let (ring, closed) = mesh.ring(edge, mesh.links());
        let mut line: Vec<Vec3> = (ring.iter())
            .map(|&(a, b)| {
                let [a, b] = [a, b].map(|end| mesh.points[end as usize]);
                transform.transform_point3(a.lerp(b, place))
            })
            .collect();
        if closed {
            line.push(line[0]);
        }
        Some((edge, place, line))
    }

    /// Selects what was clicked. With `more`, in addition to what already was, or not any more.
    pub fn click_mesh(&mut self, point: Pos2, more: bool) {
        self.timeline.select_nothing();
        let element = self.element_at(point);
        let Some(editing) = &mut self.editing else {
            return;
        };
        editing.note = None;
        let was_selected = element.is_some_and(|element| editing.selection.has(element));
        if !more {
            editing.selection = Selection::nothing(editing.selection.kind);
        }
        match element {
            Some(element) if more && was_selected => editing.selection.remove(element),
            Some(element) => editing.selection.add(element),
            None => {}
        }
    }

    /// Selects everything that can be seen in a part of the window.
    pub fn select_in(&mut self, area: Rect, more: bool) {
        self.timeline.select_nothing();
        let (Some(mesh), Some(seen)) = (self.mesh(), self.seen()) else {
            return;
        };
        let transform = self.mesh_transform();
        let is_in = |place: Vec3| {
            let place = self.viewport.project(transform.transform_point3(place));
            place.is_some_and(|place| area.contains(place))
        };
        let Some(editing) = &self.editing else { return };
        let kind = editing.selection.kind;
        let mut selection = match more {
            true => editing.selection.clone(),
            false => Selection::nothing(kind),
        };
        match kind {
            Kind::Points => selection.points.extend(
                (0..mesh.points.len())
                    .filter(|&i| seen.points[i] && is_in(mesh.points[i]))
                    .map(|i| i as u32),
            ),
            Kind::Edges => selection.edges.extend(
                (seen.edges.iter())
                    .filter(|edge| edge.iter().all(|&end| is_in(mesh.points[end as usize]))),
            ),
            Kind::Faces => selection.faces.extend(
                (0..mesh.faces.len())
                    .filter(|&i| seen.faces[i] && is_in(mesh.center(mesh.faces[i].iter().copied())))
                    .map(|i| i as u32),
            ),
        }
        if let Some(editing) = &mut self.editing {
            editing.selection = selection;
            editing.note = None;
        }
    }

    /// Looks at the selected parts. Returns false if there are none.
    pub fn focus_on_selection(&mut self) -> bool {
        let (Some(mesh), Some(middle)) = (self.mesh(), self.middle_of_selection()) else {
            return false;
        };
        let Some(editing) = self.modelling() else {
            return false;
        };
        let transform = self.mesh_transform();
        let points = editing.selection.all_points(&mesh).into_iter();
        let far = points.map(|point| {
            let place = transform.transform_point3(mesh.points[point as usize]);
            place.distance(middle)
        });
        let size = far.fold(0.1, f32::max);
        self.look_at(middle, size);
        true
    }

    /// The keys while modelling. Returns true if the key was one of them.
    pub fn mesh_key(&mut self, key: Key, modifiers: Modifiers, pointer: Option<Pos2>) -> bool {
        let following = self.is_following();
        let Some(editing) = &mut self.editing else {
            return false;
        };
        if self.play != Play::Stopped || self.drag.is_some() || self.materials.shown.is_some() {
            return false;
        }
        let command = modifiers.command || modifiers.ctrl;
        match key {
            Key::Escape if following => self.end_step(false),
            Key::Enter if following => self.end_step(true),
            Key::Escape if editing.cutting => editing.cutting = false,
            Key::Escape if !editing.selection.is_empty() => {
                editing.selection = Selection::nothing(editing.selection.kind);
                editing.note = None;
            }
            Key::Escape => self.editing = None,
            _ => {
                let command = match (command, modifiers.shift, modifiers.alt, key) {
                    (true, false, false, Key::A) => MeshCommand::SelectAll,
                    (false, true, false, Key::E) => MeshCommand::Start(Shaper::Extrude, pointer),
                    (false, false, false, Key::I) => MeshCommand::Start(Shaper::Inset, pointer),
                    (false, false, false, Key::B) => MeshCommand::Start(Shaper::Bevel, pointer),
                    (false, false, false, Key::C) => MeshCommand::ToggleCut,
                    (false, false, false, Key::J) => MeshCommand::Connect,
                    (false, false, false, Key::M) => MeshCommand::Merge,
                    (false, false, false, Key::Num1) => MeshCommand::Choose(Kind::Points),
                    (false, false, false, Key::Num2) => MeshCommand::Choose(Kind::Edges),
                    (false, false, false, Key::Num3) => MeshCommand::Choose(Kind::Faces),
                    _ => {
                        if let Key::Q | Key::W | Key::E | Key::R = key {
                            editing.cutting = false;
                        }
                        return false;
                    }
                };
                self.commands.push(Command::Mesh(command));
            }
        }
        true
    }

    /// True if a drag in the viewport draws a box around what to select. With Shift that works with
    /// every tool, except on its handles.
    pub fn selects_with_box(&self, shift: bool, from: Option<Pos2>) -> bool {
        let is_free = || from.is_some_and(|from| self.handle_at(from).is_none());
        self.modelling().is_some_and(|editing| !editing.cutting)
            && (self.tool == Tool::Select || shift && is_free())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor::Handle, solid::edge};

    /// An editor in which the cube is being modelled.
    fn editor() -> Editor {
        let mut editor = Editor::new(None, None);
        let rect = Rect::from_min_size(egui::pos2(100.0, 50.0), vec2(800.0, 600.0));
        editor.set_viewport(rect);
        run(&mut editor, MeshCommand::Toggle);
        assert!(editor.mesh().is_some());
        editor
    }

    fn run(editor: &mut Editor, command: MeshCommand) {
        run_any(editor, Command::Mesh(command));
    }

    fn run_any(editor: &mut Editor, command: Command) {
        editor.commands.push(command);
        editor.run_commands();
        editor.finish_frame(false);
    }

    fn window(editor: &Editor, place: Vec3) -> Pos2 {
        editor.viewport.project(place).unwrap()
    }

    /// The middle of the top of the cube, which stands on the ground.
    const TOP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    fn selected(editor: &Editor) -> &Selection {
        &editor.editing.as_ref().unwrap().selection
    }

    #[test]
    fn looking_at_a_mesh_changes_nothing() {
        let mut editor = editor();
        editor.click_mesh(window(&editor, TOP), false);
        assert_eq!(selected(&editor).faces.len(), 1);
        run(&mut editor, MeshCommand::Choose(Kind::Points));
        assert_eq!(selected(&editor).points.len(), 4);
        run(&mut editor, MeshCommand::Toggle);
        assert!(editor.editing.is_none() && !editor.is_unsaved() && !editor.can_undo());
    }

    #[test]
    fn a_click_selects_points_edges_and_faces() {
        let mut editor = editor();
        let corner = Vec3::new(0.5, 1.0, 0.5);
        run(&mut editor, MeshCommand::Choose(Kind::Points));
        editor.click_mesh(window(&editor, corner), false);
        assert_eq!(selected(&editor).points.len(), 1);
        // The corner that is furthest away is behind the cube.
        editor.click_mesh(window(&editor, Vec3::new(-0.5, 0.0, -0.5)), false);
        assert!(selected(&editor).is_empty());

        run(&mut editor, MeshCommand::Choose(Kind::Edges));
        let edge = Vec3::new(0.5, 1.0, 0.0);
        editor.click_mesh(window(&editor, edge), false);
        editor.click_mesh(window(&editor, Vec3::new(0.0, 1.0, 0.5)), true);
        assert_eq!(selected(&editor).edges.len(), 2);
        editor.click_mesh(window(&editor, edge), true);
        assert_eq!(selected(&editor).edges.len(), 1);

        editor.select_in(editor.viewport.rect, false);
        assert_eq!(selected(&editor).edges.len(), 9);
        let (_, place) = editor
            .edge_at(window(&editor, corner.lerp(edge, 0.5)), REACH)
            .unwrap();
        assert!((place - 0.25).abs() < 1e-3 || (place - 0.75).abs() < 1e-3);
    }

    #[test]
    fn a_tool_can_be_changed_afterwards_and_undone() {
        let mut editor = editor();
        editor.document.objects[1].scale = Vec3::new(1.0, 2.0, 1.0);
        editor.document.objects[1].position.y = 1.0;
        editor.finish_frame(false);
        editor.click_mesh(window(&editor, TOP * 2.0), false);
        let height = |editor: &Editor| {
            let object = &editor.document.objects[1];
            let [_, high] = editor.library.corners(object);
            object.transform().transform_point3(high).y
        };
        run(&mut editor, MeshCommand::Start(Shaper::Extrude, None));
        assert!((height(&editor) - 2.25).abs() < 1e-4);
        // In meters, whatever the scale is.
        editor.adjust_step(0.5, 1);
        editor.finish_frame(false);
        assert!((height(&editor) - 2.5).abs() < 1e-4);
        let top = selected(&editor).clone();
        assert_eq!(top.faces.len(), 1);
        run(&mut editor, MeshCommand::Start(Shaper::Bevel, None));
        assert!(selected(&editor).faces.len() == 4 && editor.last_step().is_some());
        run_any(&mut editor, Command::Undo);
        assert!(selected(&editor) == &top && editor.last_step().is_none());
        run_any(&mut editor, Command::Undo);
        run_any(&mut editor, Command::Undo);
        assert!(editor.document.objects[1].mesh.is_none() && editor.editing.is_some());
        assert_eq!(selected(&editor), &top);
    }

    #[test]
    fn a_tool_follows_the_mouse_until_a_click() {
        let mut editor = editor();
        let from = window(&editor, TOP);
        editor.click_mesh(from, false);
        run(&mut editor, MeshCommand::Start(Shaper::Extrude, Some(from)));
        let to = window(&editor, TOP + Vec3::Y);
        editor.follow_mouse(to, true);
        editor.finish_frame(false);
        // It is one step, which isn't over yet.
        assert!(editor.is_following() && !editor.can_undo());
        assert!((editor.last_step().unwrap().amount - 1.0).abs() < 0.3);
        editor.end_step(false);
        editor.finish_frame(false);
        assert!(!editor.is_unsaved() && !editor.can_undo());

        run(&mut editor, MeshCommand::Start(Shaper::Inset, Some(from)));
        editor.follow_mouse(from + vec2(1000.0, 0.0), false);
        editor.end_step(true);
        editor.finish_frame(false);
        assert!(editor.can_undo() && editor.last_step().unwrap().amount < 0.5);
    }

    #[test]
    fn handles_move_the_selected_points() {
        let mut editor = editor();
        editor.click_mesh(window(&editor, TOP), false);
        let (_, ends) = editor.arrows().unwrap();
        let from = window(&editor, ends[1]);
        assert_eq!(editor.handle_at(from), Some(Handle::Axis(1)));
        for (extrude, faces) in [(false, 6), (true, 10)] {
            editor.start_drag(Handle::Axis(1), from, extrude);
            editor.drag_to(from + vec2(0.0, -50.0), false);
            let mesh = editor.mesh().unwrap();
            assert_eq!((mesh.points.len(), mesh.faces.len()), (faces + 2, faces));
            assert!(mesh.drawn().corners[1].y > 0.6);
            editor.end_drag(false);
            editor.finish_frame(false);
            assert!(!editor.is_unsaved());
        }
        editor.start_drag(Handle::Axis(1), from, false);
        editor.drag_to(from + vec2(0.0, -50.0), true);
        editor.end_drag(true);
        editor.finish_frame(false);
        assert!(editor.can_undo());
        // The points snap to the grid, not the middle of the object.
        let place = editor.middle_of_selection().unwrap();
        assert!(place.y > 1.0 && (place.y / 0.25).fract() < 1e-3, "{place}");
    }

    #[test]
    fn the_smaller_tools_work_on_the_selection() {
        let mut editor = editor();
        run(&mut editor, MeshCommand::Merge);
        assert!(editor.editing.as_ref().unwrap().note.is_some() && !editor.can_undo());
        let edge = Vec3::new(0.5, 1.0, 0.0);
        let (edge, place, line) = editor.cut_at(window(&editor, edge), true).unwrap();
        assert!(place == 0.5 && line.len() == 5);
        run(&mut editor, MeshCommand::Cut(edge, place));
        assert_eq!(editor.mesh().unwrap().faces.len(), 10);
        editor.adjust_step(0.5, 3);
        editor.finish_frame(false);
        assert_eq!(editor.mesh().unwrap().faces.len(), 18);
        run(&mut editor, MeshCommand::Dissolve);
        assert_eq!(editor.mesh().unwrap().faces.len(), 6);
        run(&mut editor, MeshCommand::Choose(Kind::Faces));
        editor.click_mesh(window(&editor, TOP), false);
        run_any(&mut editor, Command::Delete);
        assert_eq!(editor.mesh().unwrap().faces.len(), 5);
        assert_eq!(editor.document.objects.len(), 5);
        run(&mut editor, MeshCommand::SelectAll);
        run(&mut editor, MeshCommand::Fill);
        run(&mut editor, MeshCommand::Subdivide);
        assert_eq!(editor.mesh().unwrap().faces.len(), 9);
        run(&mut editor, MeshCommand::SelectAll);
        run(&mut editor, MeshCommand::Delete);
        assert!(editor.mesh().unwrap().faces.is_empty());
        editor.scene();
    }

    #[test]
    fn modelling_ends_with_another_selection() {
        let mut editor = editor();
        run_any(&mut editor, Command::Select(Some(0)));
        assert!(editor.editing.is_none());
        run_any(&mut editor, Command::Select(Some(2)));
        assert!(!editor.can_model());
        run(&mut editor, MeshCommand::Toggle);
        assert!(editor.editing.is_none() && editor.alert.is_some());
    }

    #[test]
    fn edges_beside_a_face_are_its_own() {
        let mesh = SharedSolid::new(Editor::new(None, None).library.solid(Shape::Cube).unwrap());
        let face = Selection::of_faces(BTreeSet::from([0]));
        let edges = face.to(Kind::Edges, &mesh);
        assert_eq!(edges.edges.len(), 4);
        assert_eq!(edges.to(Kind::Faces, &mesh), face);
        let [a, b] = *edges.edges.first().unwrap();
        assert_eq!(edge(b, a), [a, b]);
    }

    /// One frame of the real window.
    fn frame(context: &egui::Context, editor: &mut Editor, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 860.0))),
            events,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            editor.show(ui);
        });
        output.textures_delta.clear();
        editor.run_commands();
        editor.finish_frame(context.input(|input| input.pointer.any_down()));
    }

    fn button(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
        let button = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), button]
    }

    /// The same as `editor`, in a window.
    fn window_with_editor() -> (egui::Context, Editor) {
        let mut editor = editor();
        editor.show_start = false;
        let context = egui::Context::default();
        crate::widgets::apply_style(&context);
        for _ in 0..3 {
            frame(&context, &mut editor, vec![]);
        }
        (context, editor)
    }

    #[test]
    fn the_click_that_ends_a_tool_selects_nothing_else() {
        let (context, mut editor) = window_with_editor();
        let from = window(&editor, TOP);
        editor.click_mesh(from, false);
        let command = MeshCommand::Start(Shaper::Extrude, Some(from));
        run(&mut editor, command);
        let to = from + vec2(150.0, -120.0);
        frame(&context, &mut editor, vec![egui::Event::PointerMoved(to)]);
        assert!(editor.is_following());
        for pressed in [true, false] {
            frame(&context, &mut editor, button(to, pressed));
            assert!(!editor.is_following() && selected(&editor).faces.len() == 1);
        }
        // The next one does.
        for pressed in [true, false] {
            frame(&context, &mut editor, button(to, pressed));
        }
        assert!(selected(&editor).is_empty());
    }

    #[test]
    fn a_mesh_changed_from_elsewhere_has_nothing_selected() {
        let (context, mut editor) = window_with_editor();
        editor.click_mesh(window(&editor, TOP), false);
        run(&mut editor, MeshCommand::Start(Shaper::Bevel, None));
        assert_eq!(selected(&editor).faces.len(), 4);
        editor.document.objects[1].mesh = None;
        assert!(editor.mesh().is_none());
        for _ in 0..2 {
            frame(&context, &mut editor, vec![]);
        }
        assert!(selected(&editor).is_empty() && editor.mesh().unwrap().faces.len() == 6);
        editor.document.objects[1].shape = Shape::Sphere;
        frame(&context, &mut editor, vec![]);
        assert!(editor.editing.is_none());
    }

    #[test]
    fn a_border_that_was_not_pulled_far_goes_back() {
        let mut editor = editor();
        editor.document.objects[1] = Object::new(Shape::Plane);
        editor.editing = None;
        editor.finish_frame(false);
        run(&mut editor, MeshCommand::Toggle);
        run(&mut editor, MeshCommand::Choose(Kind::Edges));
        let edge = *editor.mesh().unwrap().links().edges.keys().next().unwrap();
        editor
            .editing
            .as_mut()
            .unwrap()
            .selection
            .edges
            .insert(edge);
        let (_, ends) = editor.arrows().unwrap();
        let from = window(&editor, ends[1]);
        editor.start_drag(Handle::Axis(1), from, true);
        editor.drag_to(from + vec2(0.0, -3.0), true);
        assert_eq!(editor.mesh().unwrap().faces.len(), 2);
        assert!(editor.arrows().is_some());
        editor.end_drag(true);
        assert_eq!(selected(&editor).edges, BTreeSet::from([edge]));
        assert!(editor.document.objects[1].mesh.is_none());
    }

    #[test]
    fn scaling_the_object_keeps_the_size_of_its_last_step() {
        let mut editor = editor();
        editor.click_mesh(window(&editor, TOP), false);
        run(&mut editor, MeshCommand::Start(Shaper::Extrude, None));
        editor.document.objects[1].scale = Vec3::splat(2.0);
        editor.finish_frame(false);
        editor.adjust_step(0.5, 1);
        let [low, high] = editor.mesh().unwrap().drawn().corners;
        assert!((high - low).distance(Vec3::new(1.0, 1.5, 1.0)) < 1e-4);
    }

    #[test]
    fn large_meshes_have_fewer_earlier_versions() {
        let mut editor = editor();
        let mut solid = Solid::clone(&editor.mesh().unwrap());
        solid.points.resize(MOST_POINTS / 20, Vec3::ZERO);
        for step in 0..60 {
            solid.points[0].x = step as f32;
            editor.change_mesh(solid.clone(), Selection::nothing(Kind::Faces));
            editor.finish_frame(false);
        }
        let mut steps = 0;
        while editor.can_undo() {
            run_any(&mut editor, Command::Undo);
            steps += 1;
        }
        assert!((10..=22).contains(&steps), "{steps}");
        assert!(editor.editing.unwrap().earlier.len() <= 22);
    }

    /// Whatever the tools are used on, the mesh can still be drawn and opened again.
    #[test]
    fn any_order_of_tools_works() {
        let mut random = crate::random::Random::new(3);
        let mut next = |count: usize| random.below(count);
        let mut editor = editor();
        for _ in 0..400 {
            editor.document.objects[1].mesh = None;
            editor.finish_frame(false);
            for _ in 0..4 {
                let mesh = editor.mesh().unwrap();
                if mesh.faces.is_empty() || mesh.faces.len() > 400 {
                    break;
                }
                let edges: Vec<Edge> = mesh.links().edges.keys().copied().collect();
                let mut selection = Selection::nothing(Kind::ALL[next(3)].0);
                for _ in 0..=next(5) {
                    selection.add(match selection.kind {
                        Kind::Points => Element::Point(next(mesh.points.len()) as u32),
                        Kind::Edges => Element::Edge(edges[next(edges.len())]),
                        Kind::Faces => Element::Face(next(mesh.faces.len()) as u32),
                    });
                }
                editor.editing.as_mut().unwrap().selection = selection;
                let edge = edges[next(edges.len())];
                let commands = [
                    MeshCommand::Start(Shaper::Extrude, None),
                    MeshCommand::Start(Shaper::Inset, None),
                    MeshCommand::Start(Shaper::Bevel, None),
                    MeshCommand::Cut(edge, 0.3),
                    MeshCommand::Subdivide,
                    MeshCommand::Connect,
                    MeshCommand::Merge,
                    MeshCommand::Fill,
                    MeshCommand::Dissolve,
                    MeshCommand::Flip,
                    MeshCommand::Delete,
                ];
                run(&mut editor, commands[next(commands.len())]);
                if let Some(amount) = editor.last_step().map(|step| step.amount) {
                    editor.adjust_step(amount, 3);
                }
                editor.seen();
                editor.arrows();
                let mesh = editor.mesh().unwrap();
                let text = serde_json::to_string(&mesh).unwrap();
                let again: Result<SharedSolid, _> = serde_json::from_str(&text);
                assert!(again.is_ok(), "{:?}", again.err());
            }
        }
    }

    #[test]
    fn choosing_a_shape_replaces_the_meshes_of_all_selected_objects() {
        let mut editor = editor();
        editor.click_mesh(window(&editor, TOP), false);
        run(&mut editor, MeshCommand::Delete);
        let before = editor.document.objects[1].clone();
        let mut copy = before.clone();
        let after = Object {
            mesh: None,
            ..before.clone()
        };
        copy.take_changes(&before, &before);
        assert_eq!(copy, before);
        copy.take_changes(&before, &after);
        assert_eq!(copy, after);
        // With several selected, the main one is modelled alone.
        run_any(&mut editor, Command::SelectAll);
        assert!(editor.selected == [1] && !selected(&editor).is_empty());
        run(&mut editor, MeshCommand::Toggle);
        run_any(&mut editor, Command::Select(Some(0)));
        run_any(&mut editor, Command::ToggleSelected(1));
        run(&mut editor, MeshCommand::Toggle);
        assert!(editor.selected == [1] && editor.editing.is_some());
        run_any(&mut editor, Command::ToggleSelected(0));
        assert!(editor.editing.is_none());
    }
}
