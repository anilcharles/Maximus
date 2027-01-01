//! The nodes of a material and the wires between them, in the way of Unreal's material editor.

use std::collections::HashSet;

use egui::{
    Align2, Area, Color32, CornerRadius, Event, Frame, Id, Key, Modifiers, MouseWheelUnit, Order,
    Painter, PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
    ecolor::Hsva, pos2, vec2,
};

use crate::{
    editor::{Command, Editor},
    editor_ui::{COMMAND, SHIFT},
    graph_layout::{Arrange, related},
    icons,
    material_editor::{Act, Asset, Edit},
    material_graph::{
        Checked, GROUPS, Graph, Input, KINDS, Kind, Node, Output, Pin, Setting, Value, Wire,
    },
    widgets::*,
};

/// The part of a graph that is seen: where its origin is in the panel, and how large it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub offset: Vec2,
    pub zoom: f32,
}

/// What follows the mouse until its button is let go.
pub enum Held {
    Nodes {
        start: Pos2,
        places: Vec<(u32, [f32; 2])>,
    },
    /// The corner of a comment.
    Corner {
        node: u32,
        start: Pos2,
        size: [f32; 2],
    },
    Wire {
        from: Pin,
        /// The input that the wire was taken from.
        lifted: Option<Pin>,
        unfit: HashSet<Pin>,
    },
    /// A number in a node, which grows to the right.
    Value {
        node: u32,
        setting: &'static str,
        /// Where the mouse was last.
        from: f32,
        dragged: Dragged,
    },
    /// A box around nodes, and what was selected before.
    Box { start: [f32; 2], before: Vec<u32> },
}

/// An open menu in the graph.
pub struct Menu {
    place: Pos2,
    kind: MenuKind,
    search: String,
    /// The line of the list that Enter would take.
    line: usize,
    is_new: bool,
}

enum MenuKind {
    /// The list of nodes to add there. With a wire, only those that fit.
    Add {
        at: [f32; 2],
        from: Option<Pin>,
        known: Vec<Addition>,
    },
    Pin(Pin),
    /// The wire to an input.
    Wire(Pin),
    Node(u32),
    /// A field in a node to type a number, with its size.
    Number(u32, &'static str, Vec2),
    Color(u32, &'static str, Hsva),
    /// A field over the heading of a node to type its name, with its size.
    Name(u32, Vec2),
}

/// Something that can be added to a graph.
#[derive(Clone)]
pub enum Addition {
    Kind(Kind),
    /// A function, with its name and what it does.
    Function(u32, String, String),
    /// A place where the Named Reroute with this name is used.
    Named(String),
}

impl Addition {
    fn kind(&self) -> Kind {
        match self {
            Self::Kind(kind) => *kind,
            Self::Function(..) => Kind::MaterialFunction,
            Self::Named(_) => Kind::NamedRerouteUsage,
        }
    }

    fn settings(&self) -> Vec<(String, Value)> {
        match self {
            Self::Kind(_) => Vec::new(),
            Self::Function(id, ..) => vec![("function".into(), Value::Number(*id as f32))],
            Self::Named(name) => vec![("name".into(), Value::Text(name.clone()))],
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Kind(kind) => kind.info().name,
            Self::Function(_, name, _) | Self::Named(name) => name,
        }
    }

    fn about(&self) -> &str {
        match self {
            Self::Function(_, _, about) if !about.is_empty() => about,
            _ => self.kind().info().about,
        }
    }

    fn is_found(&self, wanted: &str) -> bool {
        let name = self.name().to_lowercase();
        name.contains(&wanted.trim().to_lowercase()) || is_found(self.kind(), wanted)
    }
}

const WIDTH: f32 = 190.0;
const HEAD: f32 = 30.0;
const ROW: f32 = 24.0;
/// A picture, and below it the room to the next row.
const PICTURE: Vec2 = vec2(128.0, 88.0);
const PICTURE_ROW: f32 = 95.0;
/// The field of a value, at the right end of its row.
const FIELD_SIZE: Vec2 = vec2(62.0, 18.0);
pub const STEP: f32 = 8.0;
/// A point that a wire goes through.
pub const REROUTE: Vec2 = vec2(48.0, 16.0);
/// The parts of a color, each with its own bar.
const PARTS: [(&str, &str); 3] = [("red", "R"), ("green", "G"), ("blue", "B")];
pub const NODE: Color32 = Color32::from_rgb(45, 48, 51);
pub const NODE_EDGE: Color32 = Color32::from_rgb(12, 13, 14);
/// The colors of wires with one to four values.
const WIDTHS: [Color32; 4] = [
    Color32::from_rgb(127, 182, 238),
    Color32::from_rgb(169, 196, 138),
    Color32::from_rgb(240, 242, 244),
    Color32::from_rgb(240, 242, 244),
];
/// The colors that a comment can have.
pub const TINTS: [Color32; 5] = [
    Color32::from_rgb(86, 90, 96),
    Color32::from_rgb(122, 74, 56),
    Color32::from_rgb(74, 102, 54),
    Color32::from_rgb(59, 88, 120),
    Color32::from_rgb(100, 80, 126),
];

pub fn group_color(group: &str) -> Color32 {
    let [r, g, b] = match group {
        "Texture" => [42, 108, 102],
        "Constants" => [106, 112, 119],
        "Parameters" => [74, 115, 64],
        "Coordinates" => [138, 74, 60],
        "Math" => [71, 75, 81],
        "Color" => [52, 98, 128],
        "Vectors" => [92, 79, 140],
        "Patterns" => [125, 94, 48],
        "Functions" => [38, 104, 120],
        // The Material node, where everything ends.
        "" => [47, 102, 163],
        _ => [86, 90, 96],
    };
    Color32::from_rgb(r, g, b)
}

fn width_color(width: u8) -> Color32 {
    WIDTHS[usize::from(width.clamp(1, 4)) - 1]
}

/// What is in a row of a node.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Input(&'static Input),
    Output(&'static Output),
    /// Something that can only be changed, not connected.
    Setting(&'static Setting),
    /// The image, with its single channels beside it.
    Picture,
    /// Which of the four values go through.
    Channels,
    /// One of the `PARTS` of a color.
    Shade(usize),
}

/// The settings that are seen in a node, besides those of its inputs. The others are in the details.
const SEEN: [&str; 22] = [
    "value",
    "x",
    "y",
    "z",
    "u_tiling",
    "v_tiling",
    "speed_x",
    "speed_y",
    "size",
    "vary",
    "scale",
    "levels",
    "radius",
    "period",
    "threshold",
    "bias",
    "times",
    "contrast",
    "depth",
    "columns",
    "rows",
    "height_ratio",
];

/// The rows of a node with the middle of each, and how high the node is. The first output is in the
/// heading.
fn rows_of(node: &Node) -> (Vec<(Part, f32)>, f32) {
    let kind = node.kind;
    let info = kind.info();
    if kind == Kind::Reroute {
        return (
            vec![(Part::Input(&info.inputs[0]), REROUTE.y / 2.0)],
            REROUTE.y,
        );
    }
    let mut parts = Vec::new();
    if kind.has_image() {
        parts.push(Part::Picture);
    } else {
        parts.extend(
            node.outputs()
                .skip(1)
                .map(|(output, _)| Part::Output(output)),
        );
    }
    parts.extend(node.inputs().map(|(input, _)| Part::Input(input)));
    if kind == Kind::ComponentMask {
        parts.push(Part::Channels);
    }
    let is_seen = |setting: &&Setting| {
        if kind == Kind::FunctionInput {
            return node.has_part(setting.id);
        }
        info.input(setting.id).is_none()
            && (SEEN.contains(&setting.id) || setting.id == "sharpness")
    };
    parts.extend(info.settings.iter().filter(is_seen).map(Part::Setting));
    if has_color(kind) {
        parts.extend((0..PARTS.len()).map(Part::Shade));
    }
    let mut top = HEAD + 5.0;
    let rows = parts.into_iter().map(|part| {
        let height = if part == Part::Picture {
            PICTURE_ROW
        } else {
            ROW
        };
        top += height;
        (part, top - height / 2.0)
    });
    let rows: Vec<_> = rows.collect();
    let height = if rows.is_empty() {
        HEAD + 8.0
    } else {
        top + 5.0
    };
    (rows, height)
}

/// Whether it is a node for a color, with a bar for each part of it.
fn has_color(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Constant3Vector | Kind::Constant4Vector | Kind::VectorParameter
    )
}

/// Which setting a field of a node changes, and which part of it, if that is a color.
fn field_setting(id: &'static str) -> (&'static str, Option<usize>) {
    match PARTS.iter().position(|(part, _)| *part == id) {
        Some(part) => ("value", Some(part)),
        None => (id, None),
    }
}

/// The number in a field of a node.
fn number_in(node: &Node, id: &'static str) -> f32 {
    match field_setting(id) {
        (setting, Some(part)) => node.get(setting).color()[part],
        (setting, None) => node.get(setting).number(),
    }
}

/// Puts a number into a field of a node.
fn number_edit(node: &Node, id: &'static str, number: f32) -> Edit {
    let (setting, part) = field_setting(id);
    let value = match part {
        Some(part) => {
            let mut color = node.get(setting).color();
            color[part] = number;
            Value::Color(color)
        }
        None => Value::Number(number),
    };
    Edit::Set(node.id, setting.into(), value)
}

pub fn width_of(kind: Kind) -> f32 {
    if kind == Kind::Reroute {
        REROUTE.x
    } else if kind == Kind::Material {
        // Its inputs have long names.
        WIDTH + 26.0
    } else {
        WIDTH
    }
}

pub fn size_of(node: &Node) -> Vec2 {
    if node.kind == Kind::Comment {
        let [width, height] = ["width", "height"].map(|id| node.get(id).number());
        return vec2(width.max(80.0), height.max(40.0));
    }
    vec2(width_of(node.kind), rows_of(node).1)
}

pub fn rect_of(node: &Node) -> Rect {
    Rect::from_min_size(node.place.into(), size_of(node))
}

/// Makes room in a graph from before nodes had their values in them, when they were smaller.
pub fn give_room(graph: &mut Graph) {
    let [right, top] = graph.main().place;
    let inside = inside_comments(graph);
    for node in &mut graph.nodes {
        let [x, y] = node.place;
        let far = |place: f32| snapped(within_reach(place));
        node.place = [far(right + (x - right) * 1.3), far(top + (y - top) * 1.5)];
        if node.kind == Kind::Comment {
            for (id, by) in [("width", 1.3), ("height", 1.5)] {
                let size = snapped(node.get(id).number() * by);
                node.settings.insert(id.into(), Value::Number(size));
            }
        }
    }
    move_apart(graph, inside);
}

/// Moves nodes that cover each other, for a graph from before some of them got larger.
pub fn uncover(graph: &mut Graph) {
    let nodes = graph.nodes.iter().filter(|node| node.kind != Kind::Comment);
    let rects: Vec<_> = nodes.map(rect_of).collect();
    let mut rest = rects.iter().enumerate();
    if rest.any(|(index, rect)| rects[index + 1..].iter().any(|own| own.intersects(*rect))) {
        let inside = inside_comments(graph);
        for node in &mut graph.nodes {
            node.place = node.place.map(within_reach);
        }
        move_apart(graph, inside);
    }
}

/// Further away than this, adding a little to a place changes nothing, and `move_apart` would
/// never end.
fn within_reach(place: f32) -> f32 {
    place.clamp(-1e6, 1e6)
}

/// Every comment, and the nodes in it.
fn inside_comments(graph: &Graph) -> Vec<(usize, Vec<usize>)> {
    let mut inside = Vec::new();
    for (index, comment) in graph.nodes.iter().enumerate() {
        if comment.kind == Kind::Comment {
            let around = rect_of(comment);
            let nodes = graph.nodes.iter().enumerate();
            let nodes =
                nodes.filter(|(other, node)| *other != index && around.contains(node.place.into()));
            inside.push((index, nodes.map(|(other, _)| other).collect()));
        }
    }
    inside
}

/// From the top down, each goes below those that it would cover. The comments grow with them.
fn move_apart(graph: &mut Graph, inside: Vec<(usize, Vec<usize>)>) {
    let nodes = &graph.nodes;
    let mut order: Vec<_> = (0..nodes.len())
        .filter(|index| nodes[*index].kind != Kind::Comment)
        .collect();
    order.sort_by(|a, b| nodes[*a].place[1].total_cmp(&nodes[*b].place[1]));
    let mut placed: Vec<Rect> = Vec::new();
    for index in order {
        let node = &mut graph.nodes[index];
        while let Some(other) = placed.iter().find(|other| other.intersects(rect_of(node))) {
            node.place[1] = ((other.bottom() + STEP) / STEP).ceil() * STEP;
        }
        placed.push(rect_of(node));
    }
    for (index, nodes) in inside {
        let ends = nodes.iter().map(|other| rect_of(&graph.nodes[*other]).max);
        let end = ends.fold(rect_of(&graph.nodes[index]).max, |end, own| {
            end.max(own + Vec2::splat(12.0))
        });
        let size = end - Pos2::from(graph.nodes[index].place);
        for (id, size) in [("width", size.x), ("height", size.y)] {
            let settings = &mut graph.nodes[index].settings;
            settings.insert(id.into(), Value::Number(snapped(size + STEP / 2.0)));
        }
    }
}

/// Where a pin is in the graph.
pub fn place_of(node: &Node, pin: &Pin) -> Option<Pos2> {
    let own = Pos2::from(node.place);
    let x = if pin.is_output {
        width_of(node.kind)
    } else {
        0.0
    };
    if node.kind == Kind::Reroute {
        return Some(own + vec2(x, REROUTE.y / 2.0));
    }
    if pin.is_output {
        let index = node.outputs().position(|(output, _)| output.id == pin.id)?;
        if index == 0 {
            return Some(own + vec2(x, HEAD / 2.0));
        }
        if node.kind.has_image() {
            let y = HEAD + 19.0 + (index - 1) as f32 * 22.0;
            return Some(own + vec2(x, y));
        }
    }
    let (rows, _) = rows_of(node);
    let (_, y) = rows.into_iter().find(|(part, _)| match part {
        Part::Input(input) => !pin.is_output && input.id == pin.id,
        Part::Output(output) => pin.is_output && output.id == pin.id,
        _ => false,
    })?;
    Some(own + vec2(x, y))
}

/// The values that can be changed right in a node, with their fields in the graph.
fn fields_of(graph: &Graph, node: &Node) -> Vec<(&'static str, Rect)> {
    let info = node.kind.info();
    let own = Pos2::from(node.place);
    let mut fields = Vec::new();
    for (part, y) in rows_of(node).0 {
        let id = match part {
            Part::Input(input) if graph.wire_to(node.id, input.id).is_none() => input.id,
            Part::Setting(setting) => setting.id,
            Part::Shade(part) => {
                // Longer than the others, because colors are found by dragging.
                let at = own + vec2(34.0, y - FIELD_SIZE.y / 2.0);
                let size = vec2(WIDTH - 44.0, FIELD_SIZE.y);
                fields.push((PARTS[part].0, Rect::from_min_size(at, size)));
                continue;
            }
            Part::Channels => {
                for (index, id) in ["r", "g", "b", "a"].into_iter().enumerate() {
                    let at = own + vec2(14.0 + 42.0 * index as f32, y - 10.0);
                    fields.push((id, Rect::from_min_size(at, vec2(36.0, 20.0))));
                }
                continue;
            }
            _ => continue,
        };
        if info.settings.iter().any(|setting| setting.id == id) {
            let at = own
                + vec2(
                    width_of(node.kind) - 10.0 - FIELD_SIZE.x,
                    y - FIELD_SIZE.y / 2.0,
                );
            fields.push((id, Rect::from_min_size(at, FIELD_SIZE)));
        }
    }
    fields
}

/// Between which numbers a value lies, if that is known. Then it is seen as a bar.
fn limits_of(node: &Node, id: &'static str) -> Option<[f32; 2]> {
    let limits = match (node.kind, id) {
        (Kind::ScalarParameter, "value") => ["least", "most"].map(|id| node.get(id).number()),
        (_, "red" | "green" | "blue") => [0.0, 1.0],
        (_, "fraction" | "hardness" | "shift") => [0.0, 1.0],
        (Kind::Material, "anisotropy") => [-1.0, 1.0],
        (Kind::Material, "refraction") => [1.0, 2.5],
        (Kind::Material, _) | (_, "alpha" | "height_a" | "height_b" | "sharpness") => [0.0, 1.0],
        (_, "left" | "top" | "right" | "bottom" | "core_darkness" | "height") => [0.0, 1.0],
        (_, "base_reflect") => [0.0, 1.0],
        _ => return None,
    };
    let value = number_in(node, id);
    (limits[0] < limits[1] && (limits[0]..=limits[1]).contains(&value)).then_some(limits)
}

/// Which numbers a value can have at all.
pub fn bounds_of(node: &Node, id: &str) -> [f32; 2] {
    if node.kind == Kind::ScalarParameter && id == "value" {
        let [least, most] = ["least", "most"].map(|id| node.get(id).number());
        return if least < most {
            [least, most]
        } else {
            [-1e4, 1e4]
        };
    }
    match id {
        "anisotropy" => [-1.0, 1.0],
        "refraction" => [1.0, 4.0],
        _ if node.kind == Kind::Material => [0.0, 1.0],
        "levels" => [1.0, 8.0],
        "number" => [1.0, crate::material_functions::most_pins(node.kind) as f32],
        "scale" | "exponent" | "radius" | "red" | "green" | "blue" => [0.0, 1e4],
        "period" => [1e-3, 1e4],
        "temperature" => [0.0, 15000.0],
        "columns" | "rows" => [1.0, 64.0],
        "fraction" | "hardness" => [0.0, 1.0],
        _ => [-1e4, 1e4],
    }
}

/// A number that is dragged. What it was between at the start counts until it is let go.
#[derive(Clone, Copy)]
pub struct Dragged {
    known: f32,
    /// Where it is now, with more digits than it is given.
    exact: f32,
    limits: Option<[f32; 2]>,
    bounds: [f32; 2],
    /// How wide the bar is, in the graph.
    width: f32,
}

impl Dragged {
    fn new(node: &Node, id: &'static str) -> Self {
        let known = number_in(node, id);
        let limits = limits_of(node, id);
        Self {
            known,
            exact: known,
            limits,
            width: match field_setting(id).1 {
                Some(_) => WIDTH - 44.0,
                None => FIELD_SIZE.x,
            },
            // One that is outside already doesn't jump inside.
            bounds: limits.unwrap_or_else(|| {
                let [least, most] = bounds_of(node, id);
                [least.min(known), most.max(known)]
            }),
        }
    }

    /// Moves it this far to the right, in the graph.
    fn moved(&mut self, by: f32, small: bool) -> f32 {
        let range = self.limits.map(|[least, most]| most - least);
        let step = range.map_or(0.01, |range| range / self.width);
        let step = if small { step * 0.1 } else { step };
        let [least, most] = self.bounds;
        self.exact = (self.exact + by * step).clamp(least, most);
        // Without digits that nobody asked for.
        let digits = 2 - range.unwrap_or(1.0).log10().floor() as i32 + i32::from(small);
        let tens = 10f64.powi(digits.clamp(0, 6));
        let value = (f64::from(self.exact) * tens).round() / tens;
        (value as f32).clamp(least, most)
    }
}

fn pins_of(node: &Node) -> impl Iterator<Item = Pin> {
    let id = node.id;
    let inputs = node
        .inputs()
        .map(move |(input, _)| Pin::input(id, input.id));
    let outputs = node.outputs();
    inputs.chain(outputs.map(move |(output, _)| Pin::output(id, output.id)))
}

fn snapped(value: f32) -> f32 {
    (value / STEP).round() * STEP
}

/// The box around some nodes, or around all if there are none of them.
pub fn bounds(graph: &Graph, nodes: &[u32]) -> Rect {
    let chosen = |node: &&Node| nodes.contains(&node.id);
    let mut rects: Vec<_> = graph.nodes.iter().filter(chosen).map(rect_of).collect();
    if rects.is_empty() {
        rects = graph.nodes.iter().map(rect_of).collect();
    }
    rects.into_iter().reduce(Rect::union).unwrap_or(Rect::ZERO)
}

/// Whether a kind of node is found by what was typed.
pub fn is_found(kind: Kind, wanted: &str) -> bool {
    let info = kind.info();
    let text = format!("{} {} {}", info.name, info.words, info.group).to_lowercase();
    text.contains(&wanted.trim().to_lowercase())
}

/// The keys that add a kind of node, as menus show them.
fn key_of(kind: Kind) -> String {
    kind.info().key.replace("Shift ", SHIFT)
}

/// The kind of node whose key is held.
fn held_kind(keys: &HashSet<Key>, modifiers: Modifiers) -> Option<Kind> {
    if modifiers.command || modifiers.ctrl || modifiers.alt {
        return None;
    }
    let mut kinds = KINDS.iter();
    let found = kinds.find(|info| {
        let (shift, key) = match info.key.strip_prefix("Shift ") {
            Some(key) => (true, key),
            None => (false, info.key),
        };
        let key = Key::from_name(key);
        shift == modifiers.shift && key.is_some_and(|key| keys.contains(&key))
    });
    found.map(|info| info.kind)
}

/// A line between two pins, as points that are close enough to look round.
pub fn curve(from: Pos2, to: Pos2) -> Vec<Pos2> {
    const POINTS: usize = 28;
    let reach = ((to.x - from.x).abs() * 0.5).clamp(24.0, 160.0);
    let (a, b) = (from + vec2(reach, 0.0), to - vec2(reach, 0.0));
    let point = |index: usize| {
        let t = index as f32 / (POINTS - 1) as f32;
        let u = 1.0 - t;
        let sum = from.to_vec2() * u * u * u
            + a.to_vec2() * 3.0 * u * u * t
            + b.to_vec2() * 3.0 * u * t * t
            + to.to_vec2() * t * t * t;
        sum.to_pos2()
    };
    (0..POINTS).map(point).collect()
}

/// How far a point is from a line.
pub fn distance(point: Pos2, line: &[Pos2]) -> f32 {
    let pieces = line.windows(2).map(|ends| {
        let along = ends[1] - ends[0];
        let part = (point - ends[0]).dot(along) / along.length_sq().max(1e-6);
        point.distance(ends[0] + along * part.clamp(0.0, 1.0))
    });
    pieces.fold(f32::INFINITY, f32::min)
}

fn wire_line(graph: &Graph, wire: &Wire) -> Option<Vec<Pos2>> {
    let from = place_of(
        graph.node(wire.from)?,
        &Pin::output(wire.from, &wire.output),
    )?;
    let to = place_of(graph.node(wire.to)?, &Pin::input(wire.to, &wire.input))?;
    Some(curve(from, to))
}

/// What is at a point of the graph.
enum Target {
    Pin(Pin),
    /// A value of a node.
    Value(u32, &'static str),
    Node(u32),
    /// The corner of a comment, which changes its size.
    Corner(u32),
    Wire(Pin),
    Nothing,
}

fn target(graph: &Graph, point: Pos2, zoom: f32) -> Target {
    // The last ones are in front.
    for node in graph.nodes.iter().rev() {
        for pin in pins_of(node) {
            let away = place_of(node, &pin).map_or(Vec2::INFINITY, |place| point - place);
            if away.x.abs() < 11.0 && away.y.abs() < ROW / 2.0 {
                return Target::Pin(pin);
            }
        }
    }
    let nodes = || graph.nodes.iter().rev();
    let mut others = nodes().filter(|node| node.kind != Kind::Comment);
    if let Some(node) = others.find(|node| rect_of(node).contains(point)) {
        let mut fields = fields_of(graph, node).into_iter();
        if let Some((id, _)) = fields.find(|(_, field)| field.contains(point)) {
            return Target::Value(node.id, id);
        }
        return Target::Node(node.id);
    }
    let wire = graph.wires.iter().find(|wire| {
        wire_line(graph, wire).is_some_and(|line| distance(point, &line) * zoom < 6.0)
    });
    if let Some(wire) = wire {
        return Target::Wire(Pin::input(wire.to, &wire.input));
    }
    for node in nodes().filter(|node| node.kind == Kind::Comment) {
        let rect = rect_of(node);
        if Rect::from_min_size(rect.max - Vec2::splat(16.0), Vec2::splat(18.0)).contains(point) {
            return Target::Corner(node.id);
        }
        if rect.with_max_y(rect.top() + 24.0).contains(point) {
            return Target::Node(node.id);
        }
    }
    Target::Nothing
}

/// The pin nearest to a point, a little further away than for a click.
fn near_pin(graph: &Graph, point: Pos2, zoom: f32) -> Option<Pin> {
    let pins = graph.nodes.iter().flat_map(|node| {
        pins_of(node).filter_map(move |pin| Some((place_of(node, &pin)?.distance(point), pin)))
    });
    let near = pins.min_by(|a, b| a.0.total_cmp(&b.0))?;
    (near.0 * zoom < 20.0).then_some(near.1)
}

impl Editor {
    /// The nodes, in all the room that is left.
    pub fn graph_area(&mut self, ui: &mut Ui) {
        let Some((material, graph)) = self.shown_graph() else {
            return;
        };
        let graph = graph.clone();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        // The first time, everything is in it.
        if !self.materials.views.contains_key(&material) {
            self.show_nodes(rect, &[], 0.6);
        }
        self.graph_rect = rect;
        self.move_graph(ui, &response, material);
        let view = self.materials.views[&material];
        if self.is_in_graph() {
            self.use_mouse(ui, &response, &graph, view);
        }
        self.materials.pointer = response
            .hover_pos()
            .map(|at| view.to_graph(rect, at).into());
        self.paint_graph(ui, rect, &graph, view);
        let dragged = response.dnd_hover_payload::<Kind>().is_some()
            || (response.dnd_hover_payload::<Asset>())
                .is_some_and(|asset| matches!(*asset, Asset::Image(_) | Asset::Material(_)));
        if dragged && self.is_in_graph() {
            let stroke = Stroke::new(2.0, FOCUS);
            (ui.painter()).rect_stroke(rect, 0.0, stroke, StrokeKind::Inside);
        }
        self.graph_menu(ui, &graph);
    }

    /// Moves the view so that some nodes, or all, are in it.
    fn show_nodes(&mut self, rect: Rect, nodes: &[u32], least: f32) {
        let Some((material, graph)) = self.shown_graph() else {
            return;
        };
        let around = bounds(graph, nodes);
        let room = rect.shrink(24.0).size().max(Vec2::splat(1.0));
        let zoom = (room / around.size().max(Vec2::splat(1.0))).min_elem();
        let zoom = zoom.clamp(least, 1.0);
        let mut offset = rect.size() / 2.0 - around.center().to_vec2() * zoom;
        // The Material node is on the right, and matters most if not all of it fits.
        if around.width() * zoom > room.x {
            offset.x = rect.width() - 24.0 - around.right() * zoom;
        }
        (self.materials.views).insert(material, View { offset, zoom });
    }

    pub fn fit_graph(&mut self) {
        let nodes = self.materials.nodes.clone();
        self.show_nodes(self.graph_rect, &nodes, 0.25);
    }

    /// Selects a node and shows it in the middle.
    pub fn go_to_node(&mut self, id: u32) {
        let rect = self.graph_rect;
        if let Some((material, graph)) = self.shown_graph()
            && let Some(node) = graph.node(id)
        {
            let center = rect_of(node).center().to_vec2();
            if let Some(view) = self.materials.views.get_mut(&material) {
                view.offset = rect.size() / 2.0 - center * view.zoom;
            }
            self.materials.nodes = vec![id];
        }
    }

    pub fn zoom_graph(&mut self, zoom: f32, around: Option<Pos2>) {
        let rect = self.graph_rect;
        let around = around.unwrap_or(rect.center()) - rect.min;
        if let Some(material) = self.materials.shown
            && let Some(view) = self.materials.views.get_mut(&material)
        {
            let zoom = zoom.clamp(0.25, 2.0);
            view.offset = around - (around - view.offset) * zoom / view.zoom;
            view.zoom = zoom;
        }
    }

    fn move_graph(&mut self, ui: &Ui, response: &egui::Response, material: u32) {
        let (moved, space) = ui.input(|input| (input.pointer.delta(), input.key_down(Key::Space)));
        let is_moving = response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Primary)
                && space
                && self.materials.held.is_none();
        if is_moving {
            if let Some(view) = self.materials.views.get_mut(&material) {
                view.offset += moved;
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !response.contains_pointer() {
            return;
        }
        let pointer = response.hover_pos();
        let zoom = |editor: &mut Self, factor: f32| {
            let known = editor.materials.views[&material].zoom;
            editor.zoom_graph(known * factor, pointer);
        };
        for event in ui.input(|input| input.events.clone()) {
            match event {
                Event::Zoom(factor) => zoom(self, factor),
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => match unit {
                    MouseWheelUnit::Point if modifiers.command || modifiers.ctrl => {
                        zoom(self, (delta.y * 0.01).exp());
                    }
                    // Two fingers on a trackpad. Only a mouse wheel moves in whole lines.
                    MouseWheelUnit::Point => {
                        if let Some(view) = self.materials.views.get_mut(&material) {
                            view.offset += delta;
                        }
                    }
                    _ => zoom(self, (delta.y * 0.12).exp()),
                },
                _ => {}
            }
        }
    }

    fn use_mouse(&mut self, ui: &Ui, response: &egui::Response, graph: &Graph, view: View) {
        let rect = response.rect;
        let (pointer, modifiers, keys) = ui.input(|input| {
            let keys = input.keys_down.clone();
            (input.pointer.clone(), input.modifiers, keys)
        });
        let control = modifiers.command || modifiers.ctrl;
        let adds = modifiers.shift || control;
        let on_graph = |point: Pos2| view.to_graph(rect, point);

        if response.clicked()
            && let Some(point) = pointer.interact_pos()
        {
            let at = on_graph(point);
            let found = target(graph, at, view.zoom);
            match found {
                Target::Pin(pin) if modifiers.alt => self.edit_nodes(Edit::Disconnect(pin)),
                Target::Wire(pin) if modifiers.alt => self.edit_nodes(Edit::Disconnect(pin)),
                Target::Value(id, setting) if !adds => {
                    self.select_node(id, false);
                    self.click_value(graph, id, setting, view);
                }
                Target::Node(id) if response.double_clicked() => {
                    self.materials.nodes = vec![id];
                    self.rename_node(graph, id, view);
                }
                Target::Wire(pin) if response.double_clicked() => {
                    self.edit_nodes(Edit::Reroute(pin, at.into()));
                }
                Target::Pin(Pin { node: id, .. })
                | Target::Node(id)
                | Target::Value(id, _)
                | Target::Corner(id) => {
                    self.select_node(id, adds);
                }
                _ => {
                    if let Some(kind) = held_kind(&keys, modifiers) {
                        self.add_node(kind, [at.x, at.y], None);
                    } else if !adds {
                        self.materials.nodes.clear();
                    }
                }
            }
        }
        if response.secondary_clicked()
            && let Some(point) = pointer.interact_pos()
        {
            let at = on_graph(point);
            let kind = match target(graph, at, view.zoom) {
                Target::Pin(pin) => MenuKind::Pin(pin),
                Target::Wire(pin) => MenuKind::Wire(pin),
                Target::Node(id) | Target::Value(id, _) | Target::Corner(id) => {
                    if !self.materials.nodes.contains(&id) {
                        self.materials.nodes = vec![id];
                    }
                    MenuKind::Node(id)
                }
                Target::Nothing => self.add_menu(graph, at, None),
            };
            self.materials.menu = Some(Menu::new(point, kind));
        }
        if response.drag_started_by(PointerButton::Primary)
            && !keys.contains(&Key::Space)
            && let Some(point) = pointer.press_origin()
        {
            let at = on_graph(point);
            self.materials.held = self.hold(graph, at, view.zoom, point, control, adds);
        }
        if self.materials.held.is_some() {
            let point = pointer.latest_pos().unwrap_or(rect.center());
            let lands = !pointer.primary_down();
            self.move_held(
                graph,
                view,
                [point, on_graph(point)],
                [lands, modifiers.shift],
            );
            if lands {
                self.let_go(graph, point, on_graph(point));
            }
        }
        self.take_dropped(ui, response, graph, view);
    }

    /// A click on a value: a number can be typed, a color picked, and the rest is on or off.
    fn click_value(&mut self, graph: &Graph, id: u32, setting: &'static str, view: View) {
        let Some(node) = graph.node(id) else { return };
        let fields = fields_of(graph, node);
        let Some((_, field)) = fields.into_iter().find(|(known, _)| *known == setting) else {
            return;
        };
        let place = view.to_window(self.graph_rect, field.min);
        let part = field_setting(setting).1;
        let known = match part {
            Some(_) => Value::Number(number_in(node, setting)),
            None => node.get(setting),
        };
        let (kind, place, text) = match known {
            Value::Flag(on) => {
                self.edit_nodes(Edit::Set(id, setting.into(), Value::Flag(!on)));
                return;
            }
            Value::Number(number) => {
                // Small nodes still get a field that can be read.
                let size = field.size() * view.zoom.max(1.0);
                let text = short_number(number.into());
                (MenuKind::Number(id, setting, size), place, text)
            }
            Value::Color([r, g, b]) => {
                let below = place + vec2(0.0, (field.height() + 4.0) * view.zoom);
                let color = Hsva::from_rgb([r, g, b]);
                (MenuKind::Color(id, setting, color), below, String::new())
            }
            Value::Text(_) => return,
        };
        let mut menu = Menu::new(place, kind);
        menu.search = text;
        self.materials.menu = Some(menu);
    }

    /// Takes a number that was typed in a node.
    fn take_number(&mut self, graph: &Graph, id: u32, setting: &'static str, text: &str) {
        let Some(node) = graph.node(id) else { return };
        let known = number_in(node, setting);
        // Germans type a comma.
        let text = text.trim().replace(',', ".").replace('\u{2212}', "-");
        if text == short_number(known.into()) {
            return;
        }
        if let Ok(number) = text.parse::<f32>()
            && number.is_finite()
        {
            let [least, most] = bounds_of(node, setting);
            self.edit_nodes(number_edit(node, setting, number.clamp(least, most)));
        }
    }

    /// Lets the person type a name over the heading of a node.
    fn rename_node(&mut self, graph: &Graph, id: u32, view: View) {
        let Some(node) = graph.node(id).filter(|node| node.kind != Kind::Material) else {
            return;
        };
        // The heading of these has no room for it, or isn't there.
        if matches!(node.kind, Kind::Comment | Kind::Reroute) || view.zoom < 0.5 {
            self.materials.rename = true;
            return;
        }
        let place = Pos2::from(node.place) + vec2(6.0, 4.0);
        let size = vec2(width_of(node.kind) - 20.0, HEAD - 8.0) * view.zoom;
        let kind = MenuKind::Name(id, size.max(vec2(120.0, 20.0)));
        let mut menu = Menu::new(view.to_window(self.graph_rect, place), kind);
        menu.search = node.title();
        self.materials.menu = Some(menu);
    }

    fn select_node(&mut self, id: u32, adds: bool) {
        let nodes = &mut self.materials.nodes;
        if !adds {
            *nodes = vec![id];
        } else if let Some(known) = nodes.iter().position(|known| *known == id) {
            nodes.remove(known);
        } else {
            nodes.push(id);
        }
    }

    /// What the mouse takes hold of when it starts to drag.
    fn hold(
        &mut self,
        graph: &Graph,
        at: Pos2,
        zoom: f32,
        start: Pos2,
        control: bool,
        adds: bool,
    ) -> Option<Held> {
        Some(match target(graph, at, zoom) {
            Target::Pin(pin) => {
                let wire = graph.wires.iter().find(|wire| pin.has(wire));
                let wire = wire.filter(|_| control && !pin.is_output);
                let from = wire.map(|wire| Pin::output(wire.from, &wire.output));
                let lifted = from.is_some().then(|| pin.clone());
                let from = from.unwrap_or(pin);
                let mut trial = graph.clone();
                if let Some(pin) = &lifted {
                    trial.disconnect(pin.node, &pin.id);
                }
                let fits = |other: &Pin| trial.clone().join(&from, other).is_ok();
                let pins = graph.nodes.iter().flat_map(pins_of);
                let unfit = pins.filter(|other| *other != from && !fits(other));
                Held::Wire {
                    unfit: unfit.collect(),
                    from,
                    lifted,
                }
            }
            Target::Corner(id) => {
                self.materials.nodes = vec![id];
                let size = size_of(graph.node(id)?).into();
                Held::Corner {
                    node: id,
                    start,
                    size,
                }
            }
            Target::Value(node, setting)
                if matches!(graph.node(node)?.get(setting), Value::Number(_)) =>
            {
                self.materials.nodes = vec![node];
                Held::Value {
                    node,
                    setting,
                    from: start.x,
                    dragged: Dragged::new(graph.node(node)?, setting),
                }
            }
            Target::Node(id) | Target::Value(id, _) => {
                if !self.materials.nodes.contains(&id) {
                    self.select_node(id, adds);
                }
                let mut moving = self.materials.nodes.clone();
                // A comment takes along what is in it.
                for id in &self.materials.nodes {
                    let comment = graph.node(*id).filter(|node| node.kind == Kind::Comment);
                    let Some(around) = comment.map(rect_of) else {
                        continue;
                    };
                    let inside = graph.nodes.iter();
                    let inside = inside.filter(|node| match node.kind {
                        Kind::Comment => around.contains_rect(rect_of(node)),
                        _ => around.contains(rect_of(node).center()),
                    });
                    moving.extend(inside.map(|node| node.id));
                }
                moving.sort_unstable();
                moving.dedup();
                let places = moving
                    .iter()
                    .filter_map(|id| Some((*id, graph.node(*id)?.place)));
                Held::Nodes {
                    start,
                    places: places.collect(),
                }
            }
            _ => Held::Box {
                start: at.into(),
                before: match adds {
                    true => self.materials.nodes.clone(),
                    false => Vec::new(),
                },
            },
        })
    }

    fn move_held(
        &mut self,
        graph: &Graph,
        view: View,
        [point, at]: [Pos2; 2],
        [lands, small]: [bool; 2],
    ) {
        if let Some(Held::Value {
            node,
            setting,
            from,
            dragged,
        }) = &mut self.materials.held
        {
            let moved = point.x - std::mem::replace(from, point.x);
            let (id, setting) = (*node, *setting);
            if moved != 0.0
                && let Some(node) = graph.node(id)
            {
                let value = dragged.moved(moved / view.zoom, small);
                if number_in(node, setting) != value {
                    self.edit_nodes(number_edit(node, setting, value));
                }
            }
            return;
        }
        match &self.materials.held {
            Some(Held::Nodes { start, places }) => {
                let mut moved = (point - *start) / view.zoom;
                // They follow the mouse exactly, and only land on the grid.
                if lands {
                    moved = vec2(snapped(moved.x), snapped(moved.y));
                }
                let places: Vec<_> = (places.iter())
                    .map(|(id, [x, y])| (*id, [x + moved.x, y + moved.y]))
                    .collect();
                let is_there = |(id, place): &(u32, [f32; 2])| {
                    graph.node(*id).is_none_or(|node| node.place == *place)
                };
                if !places.iter().all(is_there) {
                    self.edit_nodes(Edit::Place(places));
                }
            }
            Some(Held::Corner { node, start, size }) => {
                let moved = (point - *start) / view.zoom;
                let (node, size) = (*node, vec2(size[0], size[1]) + moved);
                for (setting, value) in [("width", size.x.max(120.0)), ("height", size.y.max(64.0))]
                {
                    let value = if lands { snapped(value) } else { value };
                    self.edit_nodes(Edit::Set(node, setting.into(), Value::Number(value)));
                }
            }
            Some(Held::Box { start, before }) => {
                let around = Rect::from_two_pos((*start).into(), at);
                let inside = graph.nodes.iter().filter(|node| match node.kind {
                    Kind::Comment => around.contains_rect(rect_of(node)),
                    _ => around.intersects(rect_of(node)),
                });
                let mut nodes = before.clone();
                nodes.extend(inside.map(|node| node.id));
                nodes.sort_unstable();
                nodes.dedup();
                self.materials.nodes = nodes;
            }
            Some(Held::Wire { .. } | Held::Value { .. }) | None => {}
        }
    }

    fn let_go(&mut self, graph: &Graph, point: Pos2, at: Pos2) {
        let Some(Held::Wire { from, lifted, .. }) = self.materials.held.take() else {
            return;
        };
        let zoom = self.graph_zoom();
        let near = near_pin(graph, at, zoom).filter(|pin| *pin != from);
        match (near, lifted) {
            (Some(pin), Some(lifted)) if pin == lifted => {}
            (Some(pin), Some(lifted)) => self.edit_nodes(Edit::Reconnect(lifted, pin)),
            (Some(pin), None) => self.edit_nodes(Edit::Connect(from, pin)),
            (None, Some(lifted)) => self.edit_nodes(Edit::Disconnect(lifted)),
            (None, None) => {
                let is_free = matches!(
                    target(graph, at, zoom),
                    Target::Nothing | Target::Corner(_) | Target::Wire(_)
                );
                if is_free && self.graph_rect.contains(point) {
                    let menu = Menu::new(point, self.add_menu(graph, at, Some(from)));
                    self.materials.menu = Some(menu);
                }
            }
        }
    }

    /// Puts back what the mouse holds. Returns false if there is nothing.
    pub fn cancel_graph(&mut self) -> bool {
        if self.materials.menu.take().is_some() {
            return true;
        }
        match self.materials.held.take() {
            Some(Held::Nodes { places, .. }) => self.edit_nodes(Edit::Place(places)),
            Some(Held::Corner { node, size, .. }) => {
                for (setting, value) in ["width", "height"].into_iter().zip(size) {
                    self.edit_nodes(Edit::Set(node, setting.into(), Value::Number(value)));
                }
            }
            Some(Held::Value {
                node,
                setting,
                dragged,
                ..
            }) => {
                let edit = self
                    .shown_graph()
                    .and_then(|(_, graph)| graph.node(node))
                    .map(|node| number_edit(node, setting, dragged.known));
                if let Some(edit) = edit {
                    self.edit_nodes(edit);
                }
            }
            Some(Held::Box { before, .. }) => self.materials.nodes = before,
            Some(Held::Wire { .. }) => {}
            None => return false,
        }
        true
    }

    /// Something from the palette or the assets.
    fn take_dropped(&mut self, ui: &Ui, response: &egui::Response, graph: &Graph, view: View) {
        let point = ui.input(|input| input.pointer.latest_pos());
        let Some(point) = point else { return };
        let at = view.to_graph(response.rect, point);
        // Letting go takes what is held, also if it is something else.
        if response.dnd_hover_payload::<Kind>().is_some()
            && let Some(kind) = response.dnd_release_payload::<Kind>()
        {
            self.add_node(*kind, [at.x, at.y], None);
        }
        let asset = response.dnd_release_payload::<Asset>();
        if let Some(Asset::Material(id)) = asset.as_deref() {
            self.drop_function(*id, [at.x, at.y]);
        }
        if let Some(asset) = asset
            && let Asset::Image(image) = *asset
        {
            let node = match target(graph, at, view.zoom) {
                Target::Node(id) | Target::Value(id, _) => graph.node(id),
                _ => None,
            };
            match node.filter(|node| node.kind.has_image()) {
                Some(node) => self.edit_nodes(self.image_edit(node.id, image)),
                None => self.edit_nodes(self.image_node(image, at.into())),
            }
        }
    }

    /// Uses a function that was dragged into the graph.
    fn drop_function(&mut self, id: u32, at: [f32; 2]) {
        let shown = self.materials.shown.unwrap_or(0);
        let functions = self.document.functions_for(shown);
        if functions.iter().any(|(known, _)| *known == id) {
            let addition = Addition::Function(id, String::new(), String::new());
            self.add_to_graph(&addition, at, None);
        } else {
            let text = "Only a Material Function can be a node here, and none that uses this one.";
            self.materials.say(text, true);
        }
    }

    /// What adds a node that reads an image.
    pub fn image_node(&self, image: u32, place: [f32; 2]) -> Edit {
        let reading = self.document.image(image).map(|image| image.reading());
        let reading = reading.unwrap_or("Color").to_string();
        Edit::Add {
            kind: Kind::TextureSample,
            place: place.map(snapped),
            settings: vec![
                ("image".into(), Value::Number(image as f32)),
                ("read_as".into(), Value::Text(reading)),
            ],
            wire: None,
        }
    }

    /// Adds a node, connected to a pin if one is given, next to which it goes then.
    fn add_node(&mut self, kind: Kind, place: [f32; 2], wire: Option<Pin>) {
        self.add_to_graph(&Addition::Kind(kind), place, wire);
    }

    fn add_to_graph(&mut self, addition: &Addition, [x, y]: [f32; 2], wire: Option<Pin>) {
        let mut place = [x, y];
        if let Some(pin) = &wire {
            // So that the end of the wire is about where it was let go.
            if pin.is_output {
                place[1] -= HEAD + 5.0 + ROW / 2.0;
            } else {
                place[0] -= WIDTH;
                place[1] -= HEAD / 2.0;
            }
        }
        self.edit_nodes(Edit::Add {
            kind: addition.kind(),
            place: place.map(snapped),
            settings: addition.settings(),
            wire,
        });
        self.materials.searches[0].clear();
    }

    /// Adds a node from the palette in a free place that is seen.
    pub fn add_node_somewhere(&mut self, kind: Kind) {
        if let Some(place) = self.free_place_for(kind) {
            self.add_node(kind, place, None);
        }
    }

    /// The same for a function.
    pub fn add_function_somewhere(&mut self, id: u32) {
        if let Some(place) = self.free_place_for(Kind::MaterialFunction) {
            let addition = Addition::Function(id, String::new(), String::new());
            self.add_to_graph(&addition, place, None);
        }
    }

    /// A place in the middle of what is seen where a new node covers no other.
    pub fn free_place_for(&self, kind: Kind) -> Option<[f32; 2]> {
        let (material, graph) = self.shown_graph()?;
        let rect = self.graph_rect;
        let around = bounds(graph, &[]);
        let below = [around.left(), around.bottom() + 16.0];
        let Some(view) = self.materials.views.get(&material).copied() else {
            return Some(below);
        };
        let sample = Node::new(0, kind, [0.0; 2]);
        let size = size_of(&sample);
        let seen = Rect::from_min_max(
            view.to_graph(rect, rect.min + Vec2::splat(12.0)),
            view.to_graph(rect, rect.max - Vec2::splat(12.0)),
        );
        let others: Vec<_> = graph
            .nodes
            .iter()
            .map(|n| rect_of(n).expand2(vec2(28.0, 12.0)))
            .collect();
        // Rather on the left, where nodes come before what they lead to.
        let aim = seen.center() - vec2(seen.width() * 0.2, 0.0);
        let mut best: Option<(f32, Pos2)> = None;
        let steps = |from: f32, to: f32| {
            let count = ((to - from) / 16.0).max(0.0) as usize;
            (0..=count).map(move |step| from + step as f32 * 16.0)
        };
        for y in steps(seen.top(), seen.bottom() - size.y) {
            for x in steps(seen.left(), seen.right() - size.x) {
                let place = Rect::from_min_size(pos2(x, y), size);
                let away = (place.center() - aim) * vec2(1.0, 1.4);
                let away = away.length();
                if best.is_none_or(|(least, _)| away < least)
                    && !others.iter().any(|other| other.intersects(place))
                {
                    best = Some((away, pos2(x, y)));
                }
            }
        }
        Some(best.map_or(below, |(_, place)| place.into()))
    }

    /// Puts a comment around the selected nodes. Returns false if there are none.
    pub fn comment_nodes(&mut self) -> bool {
        let Some((_, graph)) = self.shown_graph() else {
            return false;
        };
        let nodes = self.materials.nodes.iter();
        let nodes = nodes.filter(|id| graph.node(**id).is_some_and(|n| n.kind != Kind::Comment));
        let nodes: Vec<_> = nodes.copied().collect();
        if nodes.is_empty() {
            return false;
        }
        let around = bounds(graph, &nodes);
        let place = [snapped(around.left() - 16.0), snapped(around.top() - 40.0)];
        let size = [around.right() + 16.0, around.bottom() + 16.0];
        let size = [0, 1].map(|axis| Value::Number(snapped(size[axis] - place[axis])));
        let [width, height] = size;
        self.edit_nodes(Edit::Add {
            kind: Kind::Comment,
            place,
            settings: vec![("width".into(), width), ("height".into(), height)],
            wire: None,
        });
        true
    }

    /// The selected nodes without the main one, which always stays.
    fn chosen_part(&self) -> Option<Graph> {
        let (_, graph) = self.shown_graph()?;
        let main = graph.main().id;
        let nodes = self.materials.nodes.iter().copied();
        let nodes: Vec<_> = nodes.filter(|id| *id != main).collect();
        (!nodes.is_empty()).then(|| graph.part(&nodes))
    }

    /// Returns what goes to the clipboard.
    pub fn copy_nodes(&mut self) -> Option<String> {
        let part = self.chosen_part()?;
        let text = part.to_text();
        let count = part.nodes.len();
        let nodes = if count == 1 { "node" } else { "nodes" };
        self.materials.say(format!("{count} {nodes} copied"), false);
        self.materials.copied = Some(part);
        Some(text)
    }

    pub fn paste_nodes(&mut self, part: &Graph, at: Option<[f32; 2]>) {
        let nodes: Vec<_> = part.nodes.iter().map(|node| node.id).collect();
        let main = part.nodes.iter().find(|node| node.kind == Kind::Material);
        let main = main.map(|node| node.id);
        let nodes: Vec<_> = nodes.into_iter().filter(|id| Some(*id) != main).collect();
        let around = bounds(part, &nodes);
        let view = (self.materials.shown).and_then(|id| self.materials.views.get(&id));
        let middle = view.map(|view| view.to_graph(self.graph_rect, self.graph_rect.center()));
        let at = at.map(Pos2::from).or(middle).unwrap_or(Pos2::ZERO);
        let moved = at - around.min;
        let moved = [snapped(moved.x), snapped(moved.y)];
        self.edit_nodes(Edit::Paste(part.clone(), moved));
    }

    pub fn select_all_nodes(&mut self) {
        let nodes = self.shown_graph().map(|(_, graph)| graph.nodes.iter());
        let nodes = nodes.into_iter().flatten().map(|node| node.id).collect();
        self.materials.nodes = nodes;
    }

    pub fn duplicate_nodes(&mut self) {
        if let Some(part) = self.chosen_part() {
            self.edit_nodes(Edit::Paste(part, [32.0; 2]));
        }
    }

    pub fn remove_nodes(&mut self) {
        let nodes = self.materials.nodes.clone();
        if !nodes.is_empty() {
            self.edit_nodes(Edit::Remove(nodes));
        }
    }

    pub fn graph_zoom(&self) -> f32 {
        let view = (self.materials.shown).and_then(|id| self.materials.views.get(&id));
        view.map_or(1.0, |view| view.zoom)
    }

    /// The keys that work while the nodes are seen. Returns false for those that do what they
    /// always do.
    pub fn graph_shortcut(&mut self, event: &Event) -> bool {
        match event {
            Event::Copy => {
                self.commands.push(Command::CopyNodes);
            }
            Event::Cut => {
                self.commands.push(Command::CopyNodes);
                self.commands.push(Command::Delete);
            }
            Event::Paste(text) => match Graph::from_text(text) {
                Some(part) => self.paste_nodes(&part, self.materials.pointer),
                None => self
                    .materials
                    .say("There are no nodes in the clipboard.", false),
            },
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => {
                let control = modifiers.command || modifiers.ctrl;
                if let Some(arrange) = Arrange::of_key(*key, *modifiers)
                    && self.materials.nodes.len() > 1
                {
                    self.arrange_nodes(arrange);
                    return true;
                }
                match key {
                    Key::Escape => {
                        if !self.cancel_graph() {
                            self.materials.nodes.clear();
                        }
                    }
                    Key::A if control => {
                        self.select_all_nodes();
                    }
                    Key::Enter if modifiers.is_none() => {
                        self.commands.extend(
                            self.materials
                                .shown
                                .map(|id| Command::Material(Act::Apply(id))),
                        );
                    }
                    Key::C if modifiers.is_none() => {
                        if !self.comment_nodes()
                            && let Some(place) = self.materials.pointer
                        {
                            self.add_node(Kind::Comment, place, None);
                        }
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    /// Puts the selected nodes in line.
    pub fn arrange_nodes(&mut self, arrange: Arrange) {
        let Some((_, graph)) = self.shown_graph() else {
            return;
        };
        let places = arrange.places(graph, &self.materials.nodes);
        if !places.is_empty() {
            self.edit_nodes(Edit::Place(places));
        }
    }

    fn paint_graph(&mut self, ui: &Ui, rect: Rect, graph: &Graph, view: View) {
        let painter = &ui.painter_at(rect);
        paint_grid(painter, rect, view);
        let checked = graph.check();
        let compiled = graph.compile(None);
        let wrong: HashSet<u32> = (compiled.problems.iter().chain(&checked.problems))
            .filter(|problem| problem.is_error)
            .map(|problem| problem.node)
            .collect();
        let point = |place: Pos2| view.to_window(rect, place);
        for node in graph.nodes.iter().filter(|node| node.kind == Kind::Comment) {
            let selected = self.materials.nodes.contains(&node.id);
            paint_comment(painter, node, rect, view, selected);
        }
        let hovered = ui.input(|input| input.pointer.hover_pos());
        let hovered = hovered.filter(|at| rect.contains(*at) && self.materials.held.is_none());
        let hovered = hovered.map(|at| target(graph, view.to_graph(rect, at), view.zoom));
        let lifted = match &self.materials.held {
            Some(Held::Wire { lifted, .. }) => lifted.clone(),
            _ => None,
        };
        let related = (self.materials.only_related && !self.materials.nodes.is_empty())
            .then(|| related(graph, &self.materials.nodes));
        for wire in &graph.wires {
            let pin = Pin::input(wire.to, &wire.input);
            let is_related = related
                .as_ref()
                .is_none_or(|known| known.contains(&wire.from) && known.contains(&wire.to));
            if lifted.as_ref() == Some(&pin) {
                continue;
            }
            let Some(line) = wire_line(graph, wire) else {
                continue;
            };
            let lit = matches!(&hovered, Some(Target::Wire(other)) if *other == pin);
            let color = width_color(checked.width(wire.from, &wire.output));
            let color = if lit { BRIGHT } else { color };
            let color = if is_related {
                color
            } else {
                color.gamma_multiply(0.12)
            };
            let line = line.into_iter().map(point).collect();
            paint_wire(painter, line, 2.5 * view.zoom.max(0.6), color);
        }
        let wanted = self.materials.searches[0].trim().to_lowercase();
        let related = related.as_ref();
        let mut notes = Vec::new();
        for node in graph.nodes.iter().filter(|node| node.kind != Kind::Comment) {
            let picture = match node.kind {
                kind if kind.has_image() => {
                    self.picture_of(ui.ctx(), node.get("image").number() as u32)
                }
                _ => None,
            };
            let found = wanted.is_empty()
                || node.title().to_lowercase().contains(&wanted)
                || is_found(node.kind, &wanted);
            let look = NodeLook {
                graph,
                checked: &checked,
                view,
                rect,
                picture,
                selected: self.materials.nodes.contains(&node.id),
                previewed: self.materials.previewed == Some(node.id),
                wrong: wrong.contains(&node.id),
                unfit: match &self.materials.held {
                    Some(Held::Wire { unfit, .. }) => Some(unfit),
                    _ => None,
                },
            };
            let mut painter = painter.clone();
            if !found {
                painter.multiply_opacity(0.25);
            }
            if related.is_some_and(|known| !known.contains(&node.id)) {
                painter.multiply_opacity(0.15);
            }
            look.paint(&painter, node);
            if !node.note.is_empty() {
                notes.push((painter, node));
            }
        }
        // Over all nodes, or one above could hide them.
        for (painter, node) in notes {
            paint_note(&painter, node, view, rect);
        }
        self.paint_held(ui, painter, rect, graph, &checked, view);
        match &hovered {
            Some(Target::Pin(pin)) => self.explain_pin(ui, graph, &checked, pin),
            Some(Target::Value(id, setting)) if self.is_in_graph() => {
                let is_part = field_setting(setting).1.is_some();
                let value = graph.node(*id).map(|node| node.get(setting));
                ui.ctx().set_cursor_icon(match value {
                    _ if is_part => egui::CursorIcon::ResizeHorizontal,
                    Some(Value::Number(_)) => egui::CursorIcon::ResizeHorizontal,
                    _ => egui::CursorIcon::PointingHand,
                });
            }
            _ => {}
        }
    }

    fn paint_held(
        &self,
        ui: &Ui,
        painter: &Painter,
        rect: Rect,
        graph: &Graph,
        checked: &Checked,
        view: View,
    ) {
        let menu = self.materials.menu.as_ref();
        let waiting = menu.and_then(|menu| match &menu.kind {
            MenuKind::Add { from, .. } => Some((from.as_ref()?, menu.place)),
            _ => None,
        });
        let pointer = ui.input(|input| input.pointer.latest_pos());
        let (from, end) = match &self.materials.held {
            Some(Held::Box { start, .. }) => {
                let Some(pointer) = pointer else { return };
                let start = view.to_window(rect, (*start).into());
                let area = Rect::from_two_pos(start, pointer);
                painter.rect(
                    area,
                    0.0,
                    FOCUS.gamma_multiply(0.12),
                    Stroke::new(1.0, FOCUS),
                    StrokeKind::Inside,
                );
                return;
            }
            Some(Held::Wire { from, .. }) => match pointer {
                Some(pointer) => (from, pointer),
                None => return,
            },
            _ => match waiting {
                Some(waiting) => waiting,
                None => return,
            },
        };
        let start = graph.node(from.node).and_then(|node| place_of(node, from));
        let Some(start) = start.map(|place| view.to_window(rect, place)) else {
            return;
        };
        let mut end = end;
        let mut hint = None;
        if waiting.is_none() {
            let near = near_pin(graph, view.to_graph(rect, end), view.zoom);
            if let Some(pin) = near.filter(|pin| pin != from)
                && let Some(node) = graph.node(pin.node)
                && let Some(place) = place_of(node, &pin)
            {
                end = view.to_window(rect, place);
                let mut trial = graph.clone();
                hint = Some(match trial.join(from, &pin) {
                    Ok(()) => (format!("Connect to {}", node.title()), false),
                    Err(why) => (why, true),
                });
            }
        }
        let line = match from.is_output {
            true => curve(start, end),
            false => curve(end, start),
        };
        let color = match from.is_output {
            true => width_color(checked.width(from.node, &from.id)),
            false => WIDTHS[0],
        };
        paint_wire(painter, line, 2.5 * view.zoom.max(0.6), color);
        if let Some((text, is_wrong)) = hint {
            let color = if is_wrong { HALT } else { BRIGHT };
            let galley = painter.layout(text, font(13.0), color, 300.0);
            let size = galley.size() + vec2(16.0, 8.0);
            let place = end + vec2(16.0, 18.0);
            let place = place.min(rect.max - size - Vec2::splat(4.0));
            let place = place.max(rect.min + Vec2::splat(4.0));
            let area = Rect::from_min_size(place, size);
            painter.rect(area, 4.0, MENU, Stroke::new(1.0, EDGE), StrokeKind::Inside);
            painter.galley(place + vec2(8.0, 4.0), galley, color);
        }
    }

    /// Says what a pin gives or takes.
    fn explain_pin(&self, ui: &Ui, graph: &Graph, checked: &Checked, pin: &Pin) {
        const VALUES: [&str; 4] = ["one value", "two values", "three values", "four values"];
        let Some(node) = graph.node(pin.node) else {
            return;
        };
        let values = |width: u8| VALUES[usize::from(width.clamp(1, 4)) - 1];
        let text = if pin.is_output {
            let mut outputs = node.outputs();
            let name = outputs.find(|(output, _)| output.id == pin.id);
            let name = name.map_or("", |(_, name)| name);
            let name = if name.is_empty() { "Result" } else { name };
            format!("{name}: {}", values(checked.width(node.id, &pin.id)))
        } else {
            let mut inputs = node.inputs();
            let Some((input, name)) = inputs.find(|(input, _)| input.id == pin.id) else {
                return;
            };
            let idle = (node.kind == Kind::Material).then(|| graph.why_idle(&pin.id));
            if let Some(when) = idle.flatten() {
                format!("{name}: only counts if {when}")
            } else {
                match node.takes(input) {
                    Some(width) => format!("{name}: {}", values(width)),
                    None => name.into(),
                }
            }
        };
        let id = Id::unique("pin hint");
        egui::Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            id,
            egui::PopupAnchor::Pointer,
        )
        .gap(12.0)
        .show(|ui| {
            // On the first frame it would be as narrow as possible.
            ui.set_max_width(280.0);
            ui.add(egui::Label::new(text).extend())
        });
    }

    fn add_menu(&self, graph: &Graph, at: Pos2, from: Option<Pin>) -> MenuKind {
        let kinds = KINDS.iter().map(|info| info.kind);
        let kinds = kinds.filter(|kind| *kind != Kind::Material);
        let functions = self
            .document
            .functions_for(self.materials.shown.unwrap_or(0));
        let functions = functions.into_iter().map(|(id, name)| {
            let material = self.document.material(id);
            let about = material.and_then(|known| known.draft());
            let about = about.map_or(String::new(), |graph| graph.about.clone());
            Addition::Function(id, name.into(), about)
        });
        let named = graph.nodes.iter();
        let named = named.filter(|node| node.kind == Kind::NamedReroute);
        let named = named.map(|node| Addition::Named(node.title()));
        let fits = |addition: &Addition| {
            let Some(pin) = &from else { return true };
            let mut trial = graph.clone();
            let Ok(node) = trial.add(addition.kind(), [0.0; 2]) else {
                return false;
            };
            for (id, value) in addition.settings() {
                if trial.set(node, &id, value).is_err() {
                    return false;
                }
            }
            if matches!(addition, Addition::Function(..)) {
                self.document.link(&mut trial);
            }
            trial.fitting(pin, node).is_some()
        };
        let known = kinds.map(Addition::Kind).chain(functions).chain(named);
        MenuKind::Add {
            at: at.into(),
            known: known.filter(fits).collect(),
            from,
        }
    }

    fn graph_menu(&mut self, ui: &Ui, graph: &Graph) {
        let Some(mut menu) = self.materials.menu.take() else {
            return;
        };
        let area = Area::new(Id::unique("graph menu"))
            .kind(egui::UiKind::Menu)
            .order(Order::Foreground)
            .fixed_pos(menu.place)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                let frame = match menu.kind {
                    MenuKind::Number(..) | MenuKind::Name(..) => Frame::NONE,
                    _ => Frame::menu(ui.style()),
                };
                frame
                    .show(ui, |ui| self.menu_content(ui, graph, &mut menu))
                    .inner
            });
        let outside = ui.input(|input| {
            input.key_pressed(Key::Escape)
                || input.pointer.any_pressed()
                    && !(input.pointer.interact_pos())
                        .is_some_and(|at| area.response.rect.contains(at))
        });
        let done = area.inner || area.response.should_close() || outside && !menu.is_new;
        menu.is_new = false;
        let gives_up = ui.input(|input| input.key_pressed(Key::Escape));
        if done
            && !gives_up
            && let MenuKind::Number(id, setting, _) = menu.kind
        {
            self.take_number(graph, id, setting, &menu.search);
        }
        if done
            && !gives_up
            && let MenuKind::Name(id, _) = menu.kind
            && graph
                .node(id)
                .is_some_and(|node| node.title() != menu.search.trim())
        {
            self.edit_nodes(Edit::Rename(id, menu.search.clone()));
        }
        // A click with the other button may have opened the next one already.
        if !done && self.materials.menu.is_none() {
            self.materials.menu = Some(menu);
        }
    }

    /// Returns true once something was chosen.
    fn menu_content(&mut self, ui: &mut Ui, graph: &Graph, menu: &mut Menu) -> bool {
        let command = |key: &str| format!("{COMMAND}{key}");
        ui.spacing_mut().item_spacing.y = 0.0;
        let (at, from, known) = match &menu.kind {
            MenuKind::Add { at, from, known } => (*at, from.clone(), known),
            MenuKind::Number(_, _, size) | MenuKind::Name(_, size) => {
                let is_name = matches!(menu.kind, MenuKind::Name(..));
                let align = match is_name {
                    true => Align2::LEFT_CENTER,
                    false => Align2::RIGHT_CENTER,
                };
                let field = TextEdit::singleline(&mut menu.search)
                    .margin(egui::Margin::symmetric(5, 0))
                    .font(if is_name { bold(14.0) } else { font(13.0) })
                    .text_color(BRIGHT)
                    .align(align);
                let field = ui.add_sized(*size, field);
                if menu.is_new {
                    let end = egui::text::CCursor::new(menu.search.chars().count());
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field.id)
                        .unwrap_or_default();
                    state.cursor.set_char_range(Some(all));
                    state.store(ui.ctx(), field.id);
                    field.request_focus();
                }
                return field.lost_focus();
            }
            MenuKind::Color(id, setting, known) => {
                let (id, setting, mut color) = (*id, *setting, *known);
                ui.spacing_mut().slider_width = 200.0;
                let alpha = egui::color_picker::Alpha::Opaque;
                let before = color.to_rgb();
                egui::color_picker::color_picker_hsva_2d(ui, &mut color, alpha);
                ui.add_space(6.0);
                let mut parts = color.to_rgb();
                if color_parts(ui, &mut parts) {
                    color = Hsva::from_rgb(parts);
                }
                menu.kind = MenuKind::Color(id, setting, color);
                // Only showing a color already rounds it a little, which must not count as a change.
                let shown = color.to_rgb();
                let mut both = shown.iter().zip(before);
                if both.any(|(shown, before)| (shown - before).abs() > 1e-4 * before.abs().max(1.0))
                {
                    self.edit_nodes(Edit::Set(id, setting.into(), Value::Color(shown)));
                }
                return !ui.ctx().text_edit_focused()
                    && ui.input(|input| input.key_pressed(Key::Enter));
            }
            MenuKind::Pin(pin) => {
                let any = graph.wires.iter().any(|wire| pin.has(wire));
                if menu_item(ui, "Break All Links", "Alt click", false, any) {
                    self.edit_nodes(Edit::Disconnect(pin.clone()));
                }
                return false;
            }
            MenuKind::Wire(pin) => {
                if menu_item(ui, "Break Link", "Alt click", false, true) {
                    self.edit_nodes(Edit::Disconnect(pin.clone()));
                }
                return false;
            }
            MenuKind::Node(id) => {
                let Some(node) = graph.node(*id) else {
                    return true;
                };
                let any = self.chosen_part().is_some();
                if !node.kind.info().outputs.is_empty() {
                    let on = self.materials.previewed == Some(*id);
                    let name = match on {
                        true => "Stop Previewing Node",
                        false => "Start Previewing Node",
                    };
                    if menu_item(ui, name, "", false, true) {
                        self.materials.previewed = (!on).then_some(*id);
                    }
                    menu_line(ui);
                }
                if node.kind != Kind::Material {
                    if menu_item(ui, "Rename", "F2", false, true) {
                        self.materials.nodes = vec![*id];
                        self.materials.rename = true;
                    }
                    menu_line(ui);
                }
                if node.kind.as_parameter().is_some() {
                    if menu_item(ui, "Convert to Parameter", "", false, true) {
                        self.edit_nodes(Edit::MakeParameter(*id));
                    }
                    menu_line(ui);
                }
                let id = *id;
                let function = node.get("function").number() as u32;
                if node.kind == Kind::MaterialFunction {
                    let any = node.call.is_some();
                    if menu_item(ui, "Edit Function", "", false, any) {
                        self.act(Act::Open(function));
                    }
                    if menu_item(ui, "Expand Function", "", false, any) {
                        self.edit_nodes(Edit::Expand(id));
                    }
                    menu_line(ui);
                }
                if node.kind == Kind::Reroute {
                    if menu_item(ui, "Convert to Named Reroute", "", false, true) {
                        self.edit_nodes(Edit::NameReroute(id));
                    }
                    menu_line(ui);
                }
                if node.kind == Kind::NamedReroute {
                    if menu_item(ui, "Use It Here", "", false, true) {
                        let [x, y] = node.place;
                        let addition = Addition::Named(node.title());
                        self.add_to_graph(&addition, [x + WIDTH + 64.0, y], None);
                    }
                    menu_line(ui);
                }
                if node.kind == Kind::NamedRerouteUsage {
                    let mut nodes = graph.nodes.iter();
                    let source = nodes
                        .find(|n| n.kind == Kind::NamedReroute && n.title() == node.title())
                        .map(|node| node.id);
                    if menu_item(ui, "Go to Named Reroute", "", false, source.is_some())
                        && let Some(source) = source
                    {
                        self.go_to_node(source);
                    }
                    menu_line(ui);
                }
                let several = self.materials.nodes.len() > 1;
                if several {
                    let mut chosen = None;
                    sub_menu(ui, "Align", |ui| {
                        for (arrange, name, _) in Arrange::ALL {
                            if menu_item(ui, name, &arrange.keys(), false, true) {
                                chosen = Some(arrange);
                            }
                        }
                    });
                    if let Some(arrange) = chosen {
                        self.arrange_nodes(arrange);
                        return true;
                    }
                }
                if menu_item(ui, "Collapse to Function", "", false, any)
                    && let Some(material) = self.materials.shown
                {
                    self.act(Act::Collapse(material, self.materials.nodes.clone()));
                }
                menu_line(ui);
                if menu_item(ui, "Cut", &command("X"), false, any) {
                    self.commands.push(Command::CopyNodes);
                    self.commands.push(Command::Delete);
                }
                if menu_item(ui, "Copy", &command("C"), false, any) {
                    self.commands.push(Command::CopyNodes);
                }
                if menu_item(ui, "Duplicate", &command("D"), false, any) {
                    self.commands.push(Command::Duplicate);
                }
                if menu_item(ui, "Delete", "Delete", false, any) {
                    self.commands.push(Command::Delete);
                }
                menu_line(ui);
                let nodes = self.materials.nodes.clone();
                let is_of = |id: &u32| nodes.contains(id);
                let mut wires = graph.wires.iter();
                let any = wires.any(|wire| is_of(&wire.from) || is_of(&wire.to));
                if menu_item(ui, "Break All Links", "", false, any) {
                    self.edit_nodes(Edit::DisconnectNodes(nodes));
                }
                if node.kind != Kind::Comment && menu_item(ui, "Put in a Comment", "C", false, true)
                {
                    self.comment_nodes();
                }
                return false;
            }
        };
        ui.set_width(230.0);
        let field = TextEdit::singleline(&mut menu.search)
            .hint_text(match from {
                Some(_) => "Search nodes that fit",
                None => "Search nodes",
            })
            .desired_width(230.0);
        let field = ui.add(field);
        if menu.is_new {
            field.request_focus();
        }
        if field.changed() {
            menu.line = 0;
        }
        ui.add_space(4.0);
        let found = GROUPS.iter().flat_map(|group| {
            let known = known.iter();
            known.filter(move |addition| addition.kind().info().group == *group)
        });
        let found = found.filter(|addition| addition.is_found(&menu.search));
        let found: Vec<Addition> = found.cloned().collect();
        ui.input(|input| {
            if input.key_pressed(Key::ArrowDown) && menu.line + 1 < found.len() {
                menu.line += 1;
            }
            if input.key_pressed(Key::ArrowUp) {
                menu.line = menu.line.saturating_sub(1);
            }
        });
        let mut chosen = None;
        if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
            chosen = found.get(menu.line).cloned();
        }
        if found.is_empty() {
            ui.label(soft("No node has that name."));
        }
        ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
            let mut group = "";
            for (line, addition) in found.iter().enumerate() {
                let info = addition.kind().info();
                if info.group != group {
                    group = info.group;
                    ui.add_space(3.0);
                    ui.label(soft(group).size(SMALL));
                }
                let marked = line == menu.line && !menu.search.trim().is_empty();
                let row = addition_row(ui, addition.kind(), addition.name(), marked);
                if marked && field.has_focus() {
                    row.scroll_to_me(None);
                }
                if row.on_hover_text(addition.about()).clicked() {
                    chosen = Some(addition.clone());
                }
            }
        });
        if from.is_none()
            && let Some(part) = self.materials.copied.clone()
        {
            menu_line(ui);
            if menu_item(ui, "Paste", &command("V"), false, true) {
                self.paste_nodes(&part, Some(at));
            }
        }
        if let Some(addition) = &chosen {
            self.add_to_graph(addition, at, from);
        }
        chosen.is_some()
    }
}

impl View {
    pub fn to_window(self, rect: Rect, place: Pos2) -> Pos2 {
        rect.min + self.offset + place.to_vec2() * self.zoom
    }

    pub fn to_graph(self, rect: Rect, point: Pos2) -> Pos2 {
        ((point - rect.min - self.offset) / self.zoom).to_pos2()
    }
}

impl Menu {
    fn new(place: Pos2, kind: MenuKind) -> Self {
        Self {
            place,
            kind,
            search: String::new(),
            line: 0,
            is_new: true,
        }
    }
}

/// A kind of node in a list, with the color of its group and its key.
pub fn kind_row(ui: &mut Ui, kind: Kind, marked: bool) -> egui::Response {
    addition_row(ui, kind, kind.info().name, marked)
}

/// The same with another name, for a function.
pub fn addition_row(ui: &mut Ui, kind: Kind, name: &str, marked: bool) -> egui::Response {
    let row = Row {
        // Room for the color.
        icon: Some(icons::EMPTY),
        text: name,
        right: &key_of(kind),
        selected: marked,
        dim: false,
        indent: 0.0,
    };
    let response = row.show(ui, 22.0, 10.0);
    let dot = Rect::from_center_size(
        response.rect.left_center() + vec2(18.0, 0.0),
        Vec2::splat(8.0),
    );
    let color = group_color(kind.info().group);
    ui.painter().rect_filled(dot, 2.0, color);
    response
}

/// The background, with small crosses to see how far it moved.
pub fn paint_grid(painter: &Painter, rect: Rect, view: View) {
    painter.rect_filled(rect, 0.0, Color32::from_rgb(27, 29, 31));
    let origin = rect.min + view.offset;
    let mut step = 128.0 * view.zoom;
    while step < 60.0 {
        step *= 2.0;
    }
    let line = Stroke::new(1.0, Color32::from_rgb(61, 64, 68));
    let first = |start: f32, origin: f32| start + (origin - start).rem_euclid(step);
    let mut y = first(rect.top(), origin.y);
    while y < rect.bottom() {
        let mut x = first(rect.left(), origin.x);
        while x < rect.right() {
            let at = pos2(x.round() + 0.5, y.round() + 0.5);
            painter.hline(at.x - 3.0..=at.x + 3.0, at.y, line);
            painter.vline(at.x, at.y - 3.0..=at.y + 3.0, line);
            x += step;
        }
        y += step;
    }
}

/// A wire with a dark edge, so that wires that cross stay apart.
pub fn paint_wire(painter: &Painter, line: Vec<Pos2>, width: f32, color: Color32) {
    let edge = Stroke::new(width + 2.4, NODE_EDGE);
    painter.add(egui::Shape::line(line.clone(), edge));
    painter.add(egui::Shape::line(line, Stroke::new(width, color)));
}

/// Letters in steps, or every zoom would need new ones.
pub fn letters(size: f32, zoom: f32) -> f32 {
    ((size * zoom * 2.0).round() / 2.0).max(1.0)
}

fn paint_comment(painter: &Painter, node: &Node, rect: Rect, view: View, selected: bool) {
    let own = rect_of(node);
    let area = Rect::from_min_max(view.to_window(rect, own.min), view.to_window(rect, own.max));
    let tint = (node.get("tint").number().max(0.0) as usize).min(TINTS.len() - 1);
    let color = TINTS[tint];
    painter.rect_filled(area, 4.0, color.gamma_multiply(0.22));
    let head = area.with_max_y(area.top() + 24.0 * view.zoom);
    let top = CornerRadius {
        nw: 4,
        ne: 4,
        sw: 0,
        se: 0,
    };
    painter.rect_filled(head, top, color);
    let edge = if selected {
        Stroke::new(2.0, FOCUS)
    } else {
        Stroke::new(1.0, color)
    };
    painter.rect_stroke(area, 4.0, edge, StrokeKind::Inside);
    let corner = area.max - Vec2::splat(4.0);
    let side = 9.0 * view.zoom;
    let line = Stroke::new(2.0, color.gamma_multiply(1.4));
    painter.line_segment([corner, corner - vec2(side, 0.0)], line);
    painter.line_segment([corner, corner - vec2(0.0, side)], line);
    painter.with_clip_rect(head.intersect(rect)).text(
        head.left_center() + vec2(9.0 * view.zoom, 0.0),
        Align2::LEFT_CENTER,
        node.title(),
        bold(letters(13.0, view.zoom)),
        BRIGHT,
    );
}

/// What a person wrote about the node, above it.
fn paint_note(painter: &Painter, node: &Node, view: View, rect: Rect) {
    let zoom = view.zoom;
    let own = rect_of(node);
    let [least, most] = [own.min, own.max].map(|at| view.to_window(rect, at));
    let area = Rect::from_min_max(least, most);
    if !area.expand(240.0).intersects(rect) {
        return;
    }
    let room = area.width() - 16.0 * zoom;
    let text = painter.layout(node.note.clone(), font(letters(12.0, zoom)), TEXT, room);
    let size = text.size() + vec2(16.0, 8.0) * zoom;
    let place = area.left_top() - vec2(0.0, size.y + 6.0 * zoom);
    let bubble = Rect::from_min_size(place, size);
    painter.rect(
        bubble,
        4.0 * zoom,
        MENU,
        Stroke::new(1.0, EDGE),
        StrokeKind::Inside,
    );
    painter.galley(place + vec2(8.0, 4.0) * zoom, text, TEXT);
}

/// What decides how a node looks.
struct NodeLook<'a> {
    graph: &'a Graph,
    checked: &'a Checked,
    view: View,
    rect: Rect,
    picture: Option<egui::TextureId>,
    selected: bool,
    previewed: bool,
    wrong: bool,
    /// The pins that don't fit the wire that is held.
    unfit: Option<&'a HashSet<Pin>>,
}

impl NodeLook<'_> {
    fn paint(&self, painter: &Painter, node: &Node) {
        let (view, zoom) = (self.view, self.view.zoom);
        let own = rect_of(node);
        let at = |x: f32, y: f32| view.to_window(self.rect, own.min + vec2(x, y));
        let area = Rect::from_min_max(at(0.0, 0.0), at(own.width(), own.height()));
        if !area.expand(12.0).intersects(self.rect) {
            return;
        }
        let info = node.kind.info();
        if node.kind == Kind::Reroute {
            self.paint_reroute(painter, node, area);
            return;
        }
        // A little rounder than elsewhere, at any size.
        let round = (8.0 * zoom).round().clamp(2.0, 16.0) as u8;
        let shadow = area.translate(vec2(0.0, 3.0 * zoom)).expand(1.0);
        painter.rect_filled(shadow, round, Color32::from_black_alpha(110));
        painter.rect_filled(area, round, NODE);
        let head = Rect::from_min_max(area.min, at(width_of(node.kind), HEAD));
        let top = CornerRadius {
            nw: round,
            ne: round,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(head, top, group_color(info.group));
        let title = head.with_max_x(head.right() - 12.0 * zoom);
        painter
            .with_clip_rect(title.intersect(painter.clip_rect()))
            .text(
                at(14.0, HEAD / 2.0),
                Align2::LEFT_CENTER,
                node.title(),
                bold(letters(14.0, zoom)),
                BRIGHT,
            );
        let edge = match () {
            () if self.selected => Stroke::new(2.0, FOCUS),
            () if self.wrong => Stroke::new(2.0, HALT),
            () if self.previewed => Stroke::new(2.0, WARNING),
            () => Stroke::new(1.0, NODE_EDGE),
        };
        painter.rect_stroke(area, round, edge, StrokeKind::Outside);
        for (part, y) in rows_of(node).0 {
            match part {
                Part::Picture => {
                    let top = y - PICTURE_ROW / 2.0 + 3.0;
                    let place =
                        Rect::from_min_max(at(12.0, top), at(12.0 + PICTURE.x, top + PICTURE.y));
                    self.paint_picture(painter, place);
                }
                Part::Setting(setting) => {
                    let name = if setting.id == "size" {
                        "Size"
                    } else {
                        setting.name
                    };
                    let letters = font(letters(13.0, zoom));
                    painter.text(at(16.0, y), Align2::LEFT_CENTER, name, letters, TEXT);
                }
                Part::Shade(part) => {
                    let letters = font(letters(13.0, zoom));
                    let name = PARTS[part].1;
                    painter.text(at(16.0, y), Align2::LEFT_CENTER, name, letters, SOFT);
                }
                Part::Input(_) | Part::Output(_) | Part::Channels => {}
            }
        }
        for (id, field) in fields_of(self.graph, node) {
            let field = Rect::from_min_max(
                view.to_window(self.rect, field.min),
                view.to_window(self.rect, field.max),
            );
            self.paint_field(painter, node, id, field);
        }
        for pin in pins_of(node) {
            self.paint_pin(painter, node, &pin);
        }
    }

    /// Only a dot on its wire, with its name above it if it has one.
    fn paint_reroute(&self, painter: &Painter, node: &Node, area: Rect) {
        let zoom = self.view.zoom;
        let color = width_color(self.checked.width(node.id, "out"));
        let edge = match () {
            () if self.selected => Stroke::new(2.0, FOCUS),
            () if self.wrong => Stroke::new(2.0, HALT),
            () if self.previewed => Stroke::new(2.0, WARNING),
            () => Stroke::new(1.0, NODE_EDGE),
        };
        let middle = [area.left_center(), area.right_center()];
        painter.line_segment(middle, Stroke::new(2.5 * zoom.max(0.6), color));
        for pin in pins_of(node) {
            self.paint_pin(painter, node, &pin);
        }
        painter.circle(area.center(), 7.0 * zoom, NODE, edge);
        painter.circle_filled(area.center(), 3.5 * zoom, color);
        if !node.label.is_empty() {
            painter.text(
                area.center_top() - vec2(0.0, 5.0 * zoom),
                Align2::CENTER_BOTTOM,
                &node.label,
                font(letters(13.0, zoom)),
                TEXT,
            );
        }
    }

    fn paint_picture(&self, painter: &Painter, area: Rect) {
        painter.rect_filled(area, 2.0, FIELD);
        if let Some(picture) = self.picture {
            // The middle of it, because it is wider than high.
            let cut = (1.0 - PICTURE.y / PICTURE.x) / 2.0;
            let part = Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut));
            painter.image(picture, area, part, Color32::WHITE);
        } else {
            let square = Rect::from_center_size(area.center(), Vec2::splat(20.0 * self.view.zoom));
            icons::IMAGE.paint(painter, square, DIM);
        }
    }

    /// A value that can be changed in the node.
    fn paint_field(&self, painter: &Painter, node: &Node, id: &'static str, field: Rect) {
        let zoom = self.view.zoom;
        let round = 4.0 * zoom;
        let letters = font(letters(13.0, zoom));
        let faint = self.is_idle(node, id);
        let part = field_setting(id).1;
        let value = match part {
            Some(_) => Value::Number(number_in(node, id)),
            None => node.get(id),
        };
        match value {
            Value::Color(color) => {
                paint_color(painter, field, color);
                if faint {
                    painter.rect_filled(field, 4.0 * zoom, NODE.gamma_multiply(0.75));
                }
            }
            Value::Flag(on) if node.kind == Kind::ComponentMask => {
                painter.rect_filled(field, round, if on { ACCENT } else { FIELD });
                let color = if on { BRIGHT } else { SOFT };
                let name = id.to_uppercase();
                painter.text(field.center(), Align2::CENTER_CENTER, name, letters, color);
            }
            Value::Flag(on) => {
                let side = 16.0 * zoom;
                let place = field.right_center() - vec2(side / 2.0, 0.0);
                let square = Rect::from_center_size(place, Vec2::splat(side));
                painter.rect_filled(square, 3.0 * zoom, if on { ACCENT } else { FIELD });
                if on {
                    icons::TICK.paint(painter, square.shrink(2.0 * zoom), BRIGHT);
                }
            }
            Value::Number(number) => {
                painter.rect_filled(field, round, FIELD);
                if let Some([least, most]) = limits_of(node, id) {
                    let part = (number - least) / (most - least);
                    let filled = field.with_max_x(field.left() + field.width() * part);
                    if filled.width() >= 1.0 {
                        let color = if faint { HOVER } else { BAR_HELD };
                        painter.rect_filled(filled, round.min(filled.width() / 2.0), color);
                    }
                }
                let color = if faint { DIM } else { TEXT };
                let text = short_number(number.into());
                let place = field.right_center() - vec2(7.0 * zoom, 0.0);
                painter
                    .with_clip_rect(field.intersect(painter.clip_rect()))
                    .text(place, Align2::RIGHT_CENTER, text, letters, color);
            }
            Value::Text(_) => {}
        }
    }

    /// Whether an input changes nothing, because of how the material is set.
    fn is_idle(&self, node: &Node, id: &str) -> bool {
        node.kind == Kind::Material && self.graph.why_idle(id).is_some()
    }

    fn paint_pin(&self, painter: &Painter, node: &Node, pin: &Pin) {
        let Some(place) = place_of(node, pin) else {
            return;
        };
        let zoom = self.view.zoom;
        let place = self.view.to_window(self.rect, place);
        let mut wires = self.graph.wires.iter();
        let wire = wires.find(|wire| pin.has(wire));
        let (name, width) = if pin.is_output {
            // The heading says what the first one is.
            let mut outputs = node.outputs();
            let index = outputs.position(|(output, _)| output.id == pin.id);
            let name = index.filter(|index| *index > 0);
            let name = name.and_then(|index| node.outputs().nth(index));
            let name = name.map_or("", |(_, name)| name);
            (name, self.checked.width(node.id, &pin.id))
        } else {
            let mut inputs = node.inputs();
            let found = inputs.find(|(input, _)| input.id == pin.id);
            let (input, name) = found.expect("pins come from the node");
            let width = match wire {
                Some(wire) => self.checked.width(wire.from, &wire.output),
                None => node.takes(input).unwrap_or(1),
            };
            (name, width)
        };
        let color = width_color(width);
        let is_unfit = self.unfit.is_some_and(|unfit| unfit.contains(pin));
        let faint = |color: Color32| match is_unfit {
            true => color.gamma_multiply(0.25),
            false => color,
        };
        let hole = Color32::from_rgb(27, 29, 31);
        let radius = 5.0 * zoom;
        painter.circle_filled(place, radius + 2.4 * zoom, NODE_EDGE);
        let fill = if wire.is_some() { faint(color) } else { hole };
        let stroke = Stroke::new(2.2 * zoom.max(0.7), faint(color));
        painter.circle(place, radius, fill, stroke);
        let letters = font(letters(13.0, zoom));
        let text = match self.is_idle(node, &pin.id) {
            true => DIM.gamma_multiply(0.7),
            false if pin.is_output => SOFT,
            false => TEXT,
        };
        let gap = vec2(16.0 * zoom, 0.0);
        let (place, align) = match pin.is_output {
            true => (place - gap, Align2::RIGHT_CENTER),
            false => (place + gap, Align2::LEFT_CENTER),
        };
        painter.text(place, align, name, letters, faint(text));
    }
}

/// A bar for each part of a color. Returns true if one was changed.
pub fn color_parts(ui: &mut Ui, color: &mut [f32; 3]) -> bool {
    let before = *color;
    for ((_, name), part) in PARTS.iter().zip(color.iter_mut()) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(16.0, 22.0), Sense::hover());
            let place = rect.left_center();
            (ui.painter()).text(place, Align2::LEFT_CENTER, *name, font(13.0), SOFT);
            // Light can be brighter than white.
            let most = part.max(1.0);
            value_bar(ui, part, 0.0..=most, false, "", None);
        });
        ui.add_space(3.0);
    }
    *color != before
}

/// A field in a linear color.
pub fn paint_color(painter: &Painter, rect: Rect, [r, g, b]: [f32; 3]) {
    let color: Color32 = egui::Rgba::from_rgb(r, g, b).into();
    painter.rect(rect, 2.0, color, Stroke::new(1.0, GAP), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(editor: &mut Editor, context: &egui::Context, events: Vec<Event>) {
        let size = vec2(1440.0, 860.0);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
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

    /// Drags from one point of the graph by some points of the window, and checks that nothing is
    /// drawn again but the nodes.
    fn drag(editor: &mut Editor, context: &egui::Context, from: Pos2, moved: Vec2) {
        let id = editor.materials.shown.expect("it is open");
        let start = editor.materials.views[&id].to_window(editor.graph_rect, from);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let press = vec![Event::PointerMoved(start), button(start, true)];
        draw(editor, context, press);
        for step in 1..=10 {
            let at = start + moved * step as f32 / 10.0;
            draw(editor, context, vec![Event::PointerMoved(at)]);
            assert!(editor.take_changed_scene().is_none(), "the scene is new");
            assert!(editor.take_previews().draws_nothing_new());
        }
        draw(editor, context, vec![button(start + moved, false)]);
        draw(editor, context, Vec::new());
    }

    #[test]
    fn a_comment_takes_along_what_is_mostly_in_it() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Material(Act::New(Vec::new())));
        let id = editor.document.materials[0].id;
        editor.run_now(Command::Material(Act::Open(id)));
        for (kind, place) in [
            (Kind::Comment, [-400.0, 0.0]),
            (Kind::TextureSample, [-380.0, 32.0]),
        ] {
            let (settings, wire) = (Vec::new(), None);
            let edit = Edit::Add {
                kind,
                place,
                settings,
                wire,
            };
            editor.run_now(Command::Material(Act::Edit(id, edit)));
        }
        let find = |editor: &Editor, kind: Kind| {
            let (_, graph) = editor.shown_graph().expect("it is open");
            let mut nodes = graph.nodes.iter();
            nodes.find(|node| node.kind == kind).unwrap().clone()
        };
        let comment = find(&editor, Kind::Comment).id;
        // The texture sticks out a little at the bottom.
        for (setting, value) in [("width", 240.0), ("height", 160.0)] {
            let edit = Edit::Set(comment, setting.into(), Value::Number(value));
            editor.run_now(Command::Material(Act::Edit(id, edit)));
        }
        editor.materials.rename = false;
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        editor.materials.nodes.clear();
        editor.take_changed_scene();
        editor.take_previews();
        let zoom = editor.materials.views[&id].zoom;
        let corner = rect_of(&find(&editor, Kind::Comment)).max - Vec2::splat(4.0);
        drag(&mut editor, &context, corner, vec2(32.0, 0.0) * zoom);
        assert_eq!(size_of(&find(&editor, Kind::Comment)), vec2(272.0, 160.0));

        let title = pos2(-300.0, 10.0);
        drag(&mut editor, &context, title, vec2(-32.0, 16.0) * zoom);
        assert_eq!(find(&editor, Kind::Comment).place, [-432.0, 16.0]);
        assert_eq!(find(&editor, Kind::TextureSample).place, [-412.0, 48.0]);
    }

    #[test]
    fn a_dragged_node_stays_at_the_mouse_and_draws_nothing_else() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Material(Act::New(Vec::new())));
        let id = editor.document.materials[0].id;
        editor.run_now(Command::Material(Act::Open(id)));
        let place = [-240.0, 0.0];
        editor.run_now(Command::Material(Act::Edit(
            id,
            Edit::Add {
                kind: Kind::Power,
                place,
                settings: Vec::new(),
                wire: None,
            },
        )));
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        editor.take_changed_scene();
        editor.take_previews();

        let node = |editor: &Editor| {
            let (_, graph) = editor.shown_graph().expect("it is open");
            let mut nodes = graph.nodes.iter();
            nodes.find(|node| node.kind == Kind::Power).unwrap().clone()
        };
        let view = editor.materials.views[&id];
        let head = rect_of(&node(&editor)).center_top() + vec2(0.0, 10.0);
        let start = view.to_window(editor.graph_rect, head);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let press = vec![Event::PointerMoved(start), button(start, true)];
        draw(&mut editor, &context, press);
        let mut end = start;
        for step in 1..=30 {
            end = start + vec2(1.7, 0.9) * step as f32;
            draw(&mut editor, &context, vec![Event::PointerMoved(end)]);
            // Before that, it could still be a click.
            if step > 5 {
                let moved = (end - start) / view.zoom;
                let is = Pos2::from(node(&editor).place);
                let wanted = Pos2::from(place) + moved;
                assert!(is.distance(wanted) < 0.01, "{is} instead of {wanted}");
            }
            assert!(editor.take_changed_scene().is_none(), "the scene is new");
            assert!(
                editor.take_previews().draws_nothing_new(),
                "a preview is new"
            );
        }
        draw(&mut editor, &context, vec![button(end, false)]);
        draw(&mut editor, &context, Vec::new());
        assert_eq!(node(&editor).place, [-184.0, 32.0], "it lands on the grid");
        editor.run_now(Command::Undo);
        assert_eq!(node(&editor).place, place);
    }

    #[test]
    fn older_graphs_get_room_for_the_values() {
        let mut graph = Graph::default();
        for (column, x) in [-240.0, -480.0].into_iter().enumerate() {
            for row in 0..8 {
                let kinds = [
                    Kind::Noise,
                    Kind::TextureSample,
                    Kind::Multiply,
                    Kind::Panner,
                ];
                let place = [x, row as f32 * 128.0];
                graph.add(kinds[(row + column) % 4], place).unwrap();
            }
        }
        let comment = graph.add(Kind::Comment, [-490.0, -30.0]).unwrap();
        for (id, size) in [("width", 180.0), ("height", 300.0)] {
            graph.set(comment, id, Value::Number(size)).unwrap();
        }
        let around = |graph: &Graph| rect_of(graph.node(comment).unwrap());
        let held = |graph: &Graph| {
            let nodes = graph.nodes.iter().filter(|node| node.kind != Kind::Comment);
            let inside = nodes.filter(|node| around(graph).contains(node.place.into()));
            inside.map(|node| node.id).collect::<Vec<_>>()
        };
        let before = held(&graph);
        graph.roomy = false;
        graph.repair().unwrap();
        let rects = graph.nodes.iter().filter(|node| node.kind != Kind::Comment);
        let rects: Vec<_> = rects.map(rect_of).collect();
        for (index, rect) in rects.iter().enumerate() {
            for other in &rects[index + 1..] {
                assert!(!rect.intersects(*other), "{rect} covers {other}");
            }
        }
        assert_eq!(before.len(), 3);
        for id in before {
            assert!(around(&graph).contains_rect(rect_of(graph.node(id).unwrap())));
        }
        // Nothing covers anything any more, so nothing moves.
        let known = graph.clone();
        uncover(&mut graph);
        assert_eq!(graph, known);
        let add = |graph: &mut Graph, kind, y| graph.add(kind, [-900.0, y]).unwrap();
        let color = add(&mut graph, Kind::VectorParameter, 0.0);
        let below = add(&mut graph, Kind::Noise, 60.0);
        uncover(&mut graph);
        let [color, below] = [color, below].map(|id| rect_of(graph.node(id).unwrap()));
        assert!(!color.intersects(below));
        // Also very far away.
        let mut far = Graph::default();
        for _ in 0..3 {
            far.add(Kind::Add, [f32::MAX, f32::MAX]).unwrap();
        }
        let mut covered = far.clone();
        uncover(&mut covered);
        let ends: Vec<_> = covered.nodes[1..].iter().map(rect_of).collect();
        assert!(ends[0].bottom() < ends[1].top() && ends[1].bottom() < ends[2].top());
        far.roomy = false;
        far.repair().unwrap();
        // It happens only once.
        let known = graph.clone();
        graph.repair().unwrap();
        assert_eq!(graph, known);
    }

    #[test]
    fn values_change_right_in_the_node() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Material(Act::New(Vec::new())));
        let id = editor.document.materials[0].id;
        editor.run_now(Command::Material(Act::Open(id)));
        let context = egui::Context::default();
        apply_style(&context);
        for _ in 0..3 {
            draw(&mut editor, &context, Vec::new());
        }
        let value = |editor: &Editor, id: &str| {
            let (_, graph) = editor.shown_graph().expect("it is open");
            graph.main().get(id)
        };
        let field = |editor: &Editor, wanted: &str| {
            let (_, graph) = editor.shown_graph().expect("it is open");
            let fields = fields_of(graph, graph.main());
            let (_, field) = fields.into_iter().find(|(id, _)| *id == wanted).unwrap();
            editor.materials.views[&id].to_window(editor.graph_rect, field.center())
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let press = |pos| vec![Event::PointerMoved(pos), button(pos, true)];

        // Dragged to the right.
        let start = field(&editor, "roughness");
        draw(&mut editor, &context, press(start));
        for step in 1..=10 {
            let at = start + vec2(4.0, 0.0) * step as f32;
            draw(&mut editor, &context, vec![Event::PointerMoved(at)]);
        }
        let end = start + vec2(40.0, 0.0);
        draw(&mut editor, &context, vec![button(end, false)]);
        assert_eq!(value(&editor, "roughness"), Value::Number(1.0));
        editor.run_now(Command::Undo);
        assert_eq!(value(&editor, "roughness"), Value::Number(0.5));

        // Clicked and typed.
        let at = field(&editor, "metallic");
        draw(&mut editor, &context, press(at));
        draw(&mut editor, &context, vec![button(at, false)]);
        draw(&mut editor, &context, Vec::new());
        draw(&mut editor, &context, vec![Event::Text("0,25".into())]);
        let enter = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        draw(&mut editor, &context, vec![enter]);
        draw(&mut editor, &context, Vec::new());
        assert_eq!(value(&editor, "metallic"), Value::Number(0.25));
        assert!(editor.materials.menu.is_none());

        // Only looking at a color doesn't change it.
        let (_, before) = editor.shown_graph().unwrap();
        let before = before.clone();
        let at = field(&editor, "base_color");
        draw(&mut editor, &context, press(at));
        draw(&mut editor, &context, vec![button(at, false)]);
        for _ in 0..5 {
            draw(&mut editor, &context, Vec::new());
        }
        assert!(editor.materials.menu.is_some());
        assert_eq!(*editor.shown_graph().unwrap().1, before);
    }

    #[test]
    fn a_dragged_number_does_not_jump() {
        let mut node = Node {
            id: 1,
            kind: Kind::ScalarParameter,
            ..Graph::default().nodes.remove(0)
        };
        node.settings = [("value", 2.0), ("least", 0.0), ("most", 1.0)]
            .map(|(id, value)| (id.into(), Value::Number(value)))
            .into();
        let mut dragged = Dragged::new(&node, "value");
        let mut last = 2.0;
        for step in 0..400 {
            let value = dragged.moved(-1.0, step % 40 > 20);
            assert!((last - value).abs() < 0.02, "{last} to {value}");
            node.settings.insert("value".into(), Value::Number(value));
            last = value;
        }
        assert!(last < 1.0);
        node.settings.insert("value".into(), Value::Number(0.5));
        assert_eq!(Dragged::new(&node, "value").moved(500.0, false), 1.0);
    }
}
