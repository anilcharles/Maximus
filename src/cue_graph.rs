//! The nodes of a Sound Cue or a synth and the wires between them, drawn and used like those of a material.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use egui::{
    Align2, Area, Color32, CornerRadius, Event, Frame, Id, Key, MouseWheelUnit, Order, Painter,
    PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, vec2,
};

use crate::{
    cues::{Cue, CueKind, CueNode, MOST_INPUTS, Number, OUTPUT, Takes, VALUE},
    document::Document,
    editor::{Command, Editor},
    editor_ui::COMMAND,
    graph_ui::{NODE, NODE_EDGE, View, curve, distance, letters, paint_grid, paint_wire},
    material_editor::Asset,
    sound_ui::{length_text, paint_wave},
    sounds::SoundAsset,
    synth::{self, SynthKind},
    widgets::*,
};

pub const STEP: f32 = 8.0;
const WIDTH: f32 = 160.0;
const HEAD: f32 = 24.0;
const ROW: f32 = 20.0;
const WAVE_ROW: f32 = 44.0;
const FIELD_SIZE: Vec2 = vec2(64.0, 16.0);
/// How wide each of the two numbers of a range is.
const RANGE: f32 = 42.0;
/// What is heard while it plays.
pub const LIT: Color32 = Color32::from_rgb(143, 208, 240);
const WIRE: Color32 = Color32::from_rgb(205, 207, 210);
const COMMENT: Color32 = Color32::from_rgb(92, 82, 44);
/// The pins of parameters.
pub const WORD: Color32 = Color32::from_rgb(169, 196, 138);

/// Where a wire ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pin {
    Output(u32),
    Input(u32, usize),
    By(u32),
}

/// A value that can be changed in a node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    /// The number of an input.
    Input(usize),
    /// One of `CueKind::numbers`.
    Number(usize),
    NoRepeat,
    /// The word of a parameter.
    Choice,
    /// One of `SynthKind::choices`.
    Chosen,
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
    },
    Value {
        node: u32,
        field: Field,
        before: f32,
        /// Where it is between its limits, before it is rounded.
        place: f32,
        from: f32,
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

#[derive(Clone)]
enum MenuKind {
    /// The list of nodes to add there. With a wire, only those that fit.
    Add([f32; 2], Option<Pin>),
    Pin(Pin),
    Node(u32),
    /// A field in a node to type a number, with its size.
    Number(u32, Field, Vec2),
    Choices(u32),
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

enum Row {
    By,
    Input(usize),
    /// Two numbers, of this input and the next.
    Range(usize),
    /// What a wave looks like.
    Shape,
    /// One of `SynthKind::choices`.
    Chosen,
    Number(usize),
    NoRepeat,
    Choice,
    /// The name of an attenuation.
    Uses,
    Wave,
    Length,
}

/// The rows of a node with their middles, and how high it is.
fn rows_of(node: &CueNode) -> (Vec<(Row, f32)>, f32) {
    let mut rows = Vec::new();
    let mut y = HEAD + 5.0;
    let mut add = |row, height: f32| {
        rows.push((row, y + height / 2.0));
        y += height;
    };
    if node.kind.has_by() {
        add(Row::By, ROW);
    }
    if let Some(kind) = node.kind.synth() {
        match kind {
            SynthKind::Wave { .. } | SynthKind::Noise => add(Row::Shape, WAVE_ROW),
            SynthKind::Sound { .. } => add(Row::Wave, WAVE_ROW),
            _ => {}
        }
        if kind.choices().is_some() {
            add(Row::Chosen, ROW);
        }
    }
    let is_range = node.kind.synth() == Some(&SynthKind::MapRange);
    for input in 0..node.inputs.len() {
        match input {
            1 | 3 if is_range => add(Row::Range(input), ROW),
            2 | 4 if is_range => {}
            _ => add(Row::Input(input), ROW),
        }
    }
    for number in 0..node.kind.numbers().len() {
        add(Row::Number(number), ROW);
    }
    match &node.kind {
        CueKind::Random { .. } => add(Row::NoRepeat, ROW),
        CueKind::Sound { .. } => {
            add(Row::Wave, WAVE_ROW);
            add(Row::Length, ROW);
        }
        CueKind::Attenuation { .. } => add(Row::Uses, ROW),
        CueKind::Parameter { choices, .. } if !choices.is_empty() => add(Row::Choice, ROW),
        _ => {}
    }
    (rows, y + 5.0)
}

fn size_of(node: &CueNode) -> Vec2 {
    match node.kind {
        CueKind::Comment { size } => size.into(),
        _ => vec2(WIDTH, rows_of(node).1),
    }
}

pub fn rect_of(node: &CueNode) -> Rect {
    Rect::from_min_size(node.at.into(), size_of(node))
}

pub fn bounds_of<'a>(nodes: impl Iterator<Item = &'a CueNode>) -> Rect {
    let around = nodes.map(rect_of).reduce(Rect::union);
    around.unwrap_or(Rect::ZERO)
}

/// A place for a new node in what is seen, where it covers no other.
pub fn free_place(cue: &Cue, kind: &CueKind, view: Option<View>, room: Rect) -> [f32; 2] {
    let size = size_of(&CueNode::new(0, kind.clone(), [0.0; 2]));
    let middle = match view {
        Some(view) => view.to_graph(room, room.center()),
        None => bounds_of(cue.nodes.iter()).center(),
    };
    let start = middle - size / 2.0;
    let others = cue.nodes.iter();
    let others = others.filter(|node| !matches!(node.kind, CueKind::Comment { .. }));
    let others: Vec<_> = others.map(|node| rect_of(node).expand(STEP)).collect();
    let steps = (0..400).map(|step| {
        // Around in a growing spiral.
        let (turn, far) = (step as f32 * 2.4, (step as f32).sqrt() * 32.0);
        start + Vec2::angled(turn) * far
    });
    let is_free = |place: &Pos2| {
        let own = Rect::from_min_size(*place, size);
        !others.iter().any(|other| other.intersects(own))
    };
    let mut steps = steps;
    steps.find(is_free).unwrap_or(start).into()
}

/// Puts the nodes in columns, each to the left of those that it gives something to.
pub fn arrange(cue: &mut Cue) {
    let all: Vec<_> = wires(cue).map(|(from, to)| (from, to.node())).collect();
    let mut columns: HashMap<u32, usize> = HashMap::new();
    // No way is longer than there are nodes.
    for _ in 0..cue.nodes.len() {
        let mut has_changed = false;
        for (from, to) in &all {
            let least = columns.get(to).copied().unwrap_or(0) + 1;
            let column = columns.entry(*from).or_insert(0);
            if *column < least {
                (*column, has_changed) = (least, true);
            }
        }
        if !has_changed {
            break;
        }
    }
    let last = columns.values().copied().max().unwrap_or(0);
    let mut ends = vec![0.0; last + 1];
    for node in &mut cue.nodes {
        let column = columns.get(&node.id).copied().unwrap_or(0);
        node.at = [(last - column) as f32 * (WIDTH + 56.0), ends[column]];
        ends[column] += ((size_of(node).y + 24.0) / STEP).ceil() * STEP;
    }
}

pub fn group_color(group: &str) -> Color32 {
    let [r, g, b] = match group {
        "Sounds" | "Sources" => [42, 107, 101],
        "Choice" => [93, 76, 139],
        "Timing" | "Shape" => [128, 96, 47],
        "Change" => [72, 76, 83],
        "Place" => [138, 75, 60],
        "Parameters" => [77, 115, 62],
        _ => [50, 103, 168],
    };
    Color32::from_rgb(r, g, b)
}

fn place_of(node: &CueNode, pin: Pin) -> Option<Pos2> {
    let corner = Pos2::from(node.at);
    let y = match pin {
        Pin::Output(_) => {
            let has = node.kind.is_heard() || matches!(node.kind, CueKind::Parameter { .. });
            return has.then(|| corner + vec2(WIDTH, HEAD / 2.0));
        }
        Pin::Input(_, input) => (rows_of(node).0.into_iter())
            .find(|(row, _)| matches!(row, Row::Input(known) if *known == input))?,
        Pin::By(_) => (rows_of(node).0.into_iter()).find(|(row, _)| matches!(row, Row::By))?,
    };
    Some(corner + vec2(0.0, y.1))
}

impl Pin {
    fn node(self) -> u32 {
        match self {
            Self::Output(id) | Self::Input(id, _) | Self::By(id) => id,
        }
    }
}

fn pins_of(node: &CueNode) -> Vec<Pin> {
    let has_pin = |input: &usize| {
        let line = node.kind.line(*input);
        line.is_none_or(|line| line.takes != synth::Takes::Fixed)
    };
    let inputs = (0..node.inputs.len()).filter(has_pin);
    let inputs = inputs.map(|input| Pin::Input(node.id, input));
    let others = [Pin::By(node.id), Pin::Output(node.id)];
    let others = others.into_iter();
    inputs
        .chain(others.filter(|pin| place_of(node, *pin).is_some()))
        .collect()
}

/// The node that a wire to this pin comes from.
fn source(cue: &Cue, pin: Pin) -> Option<u32> {
    match pin {
        Pin::Input(id, input) => cue.node(id)?.inputs.get(input)?.from,
        Pin::By(id) => cue.node(id)?.by,
        Pin::Output(_) => None,
    }
}

fn has_wire(cue: &Cue, pin: Pin) -> bool {
    match pin {
        Pin::Output(id) => cue.nodes.iter().any(|node| {
            node.by == Some(id) || node.inputs.iter().any(|input| input.from == Some(id))
        }),
        pin => source(cue, pin).is_some(),
    }
}

/// All ends of wires, each with the node that the wire comes from.
fn wires(cue: &Cue) -> impl Iterator<Item = (u32, Pin)> + '_ {
    let pins = cue.nodes.iter().flat_map(pins_of);
    pins.filter_map(|pin| Some((source(cue, pin)?, pin)))
}

fn wire_line(cue: &Cue, from: u32, to: Pin) -> Option<Vec<Pos2>> {
    let start = place_of(cue.node(from)?, Pin::Output(from))?;
    Some(curve(start, place_of(cue.node(to.node())?, to)?))
}

/// Connects two pins, whichever of them gives the sound.
fn join(cue: &mut Cue, a: Pin, b: Pin) -> Result<(), String> {
    match (a, b) {
        (Pin::Output(from), Pin::Input(to, input)) | (Pin::Input(to, input), Pin::Output(from)) => {
            cue.connect(to, input, Some(from))
        }
        (Pin::Output(from), Pin::By(to)) | (Pin::By(to), Pin::Output(from)) => {
            cue.connect_by(to, Some(from))
        }
        _ => Err("A wire goes from the right side of a node to the left side of another.".into()),
    }
}

fn disconnect(cue: &mut Cue, pin: Pin) {
    match pin {
        Pin::Output(id) => {
            for node in &mut cue.nodes {
                node.by = node.by.filter(|from| *from != id);
                for input in &mut node.inputs {
                    input.from = input.from.filter(|from| *from != id);
                }
            }
        }
        Pin::Input(id, input) => drop(cue.connect(id, input, None)),
        Pin::By(id) => drop(cue.connect_by(id, None)),
    }
}

/// The values in a node, and where they are.
fn fields_of(node: &CueNode) -> Vec<(Field, Rect)> {
    let has_values = node.kind.input_value().is_some();
    let has_number = |input: usize| {
        let line = node.kind.line(input);
        let is_number = line
            .is_some_and(|line| matches!(line.takes, synth::Takes::Number | synth::Takes::Fixed));
        is_number && node.inputs[input].from.is_none()
    };
    let corner = Pos2::from(node.at);
    let rows = rows_of(node).0;
    let ranges = rows.iter().filter_map(|(row, y)| match row {
        Row::Range(input) => Some((*input, *y)),
        _ => None,
    });
    let ranges: Vec<_> = ranges
        .flat_map(|(input, y)| {
            [(input, 1.5 * RANGE + 14.0), (input + 1, 0.5 * RANGE)].map(|(input, left)| {
                let middle = corner + vec2(WIDTH - 10.0 - left, y);
                let size = vec2(RANGE, FIELD_SIZE.y);
                (Field::Input(input), Rect::from_center_size(middle, size))
            })
        })
        .collect();
    let fields = rows.into_iter().filter_map(|(row, y)| {
        let field = match row {
            Row::Input(input) if has_values || has_number(input) => Field::Input(input),
            Row::Chosen => Field::Chosen,
            Row::Number(number) => Field::Number(number),
            Row::NoRepeat => Field::NoRepeat,
            Row::Choice => Field::Choice,
            _ => return None,
        };
        let middle = vec2(WIDTH - 10.0 - FIELD_SIZE.x / 2.0, y);
        Some((field, Rect::from_center_size(corner + middle, FIELD_SIZE)))
    });
    fields.chain(ranges).collect()
}

/// A number of a node with its limits and its bar. Nothing for what is no number.
pub struct FieldFacts {
    pub value: f32,
    pub scale: Scale,
    /// Without one, it can be any number.
    pub has_bar: bool,
    pub around: [&'static str; 2],
}

impl FieldFacts {
    fn of(value: f32, [low, high]: [f32; 2], fine: bool, around: [&'static str; 2]) -> Self {
        Self {
            value,
            scale: Scale {
                limits: low..=high,
                room: if fine { Room::Fine } else { Room::Even },
            },
            has_bar: [low, high] != VALUE,
            around,
        }
    }

    pub fn words(&self, value: f32) -> String {
        let [before, after] = self.around;
        format!("{before}{}{after}", short_number(value.into()))
    }
}

pub fn facts_of(node: &CueNode, field: Field) -> Option<FieldFacts> {
    match field {
        Field::Input(input) if node.kind.line(input).is_some() => {
            let line = node.kind.line(input)?;
            let value = node.inputs.get(input)?.value;
            let around = ["", line.unit];
            Some(FieldFacts::of(value, line.limits, line.fine, around))
        }
        Field::Input(input) => {
            let (name, limits) = node.kind.input_value()?;
            let value = node.inputs.get(input)?.value;
            let unit = if name == "At" && node.by.is_none() {
                " m"
            } else {
                ""
            };
            Some(FieldFacts::of(value, limits, name == "Volume", ["", unit]))
        }
        Field::Number(place) => {
            let Number {
                limits,
                fine,
                around,
                ..
            } = *node.kind.numbers().get(place)?;
            let value = node.kind.number(place);
            let own = match &node.kind {
                CueKind::Parameter { limits, .. } => *limits,
                _ => None,
            };
            let limits = own.unwrap_or(limits);
            Some(FieldFacts::of(value, limits, fine, around))
        }
        Field::NoRepeat | Field::Choice | Field::Chosen => None,
    }
}

pub fn set_field(cue: &mut Cue, id: u32, field: Field, value: f32) {
    let Some(node) = cue.node_mut(id) else { return };
    match field {
        Field::Input(input) => {
            let line = node.kind.line(input).map(|line| line.limits);
            let limits = line.or(node.kind.input_value().map(|(_, limits)| limits));
            if let Some(([low, high], input)) = limits.zip(node.inputs.get_mut(input)) {
                input.value = value.clamp(low, high);
            }
        }
        Field::Number(place) => {
            let value = match &node.kind {
                CueKind::Parameter {
                    limits: Some([low, high]),
                    ..
                } => value.clamp(*low, high.max(*low)),
                _ => value,
            };
            node.kind.set_number(place, value);
        }
        Field::Chosen => {
            if let CueKind::Synth(kind) = &mut node.kind {
                kind.choose(value as usize);
            }
        }
        Field::NoRepeat => {
            if let CueKind::Random { no_repeat } = &mut node.kind {
                *no_repeat = value > 0.5;
            }
        }
        Field::Choice => {
            if let CueKind::Parameter { value: known, .. } = &mut node.kind {
                *known = value;
            }
        }
    }
}

enum Target {
    Pin(Pin),
    Field(u32, Field),
    Node(u32),
    /// The corner of a comment, which changes its size.
    Corner(u32),
    Wire(Pin),
    Nothing,
}

fn target(cue: &Cue, point: Pos2, zoom: f32) -> Target {
    // The last ones are in front.
    for node in cue.nodes.iter().rev() {
        for pin in pins_of(node) {
            let away = place_of(node, pin).map_or(Vec2::INFINITY, |place| point - place);
            if away.x.abs() < 10.0 && away.y.abs() < ROW / 2.0 {
                return Target::Pin(pin);
            }
        }
    }
    let is_comment = |node: &&CueNode| matches!(node.kind, CueKind::Comment { .. });
    let mut others = cue.nodes.iter().rev().filter(|node| !is_comment(node));
    if let Some(node) = others.find(|node| rect_of(node).contains(point)) {
        let mut fields = fields_of(node).into_iter();
        return match fields.find(|(_, rect)| rect.contains(point)) {
            Some((field, _)) => Target::Field(node.id, field),
            None => Target::Node(node.id),
        };
    }
    let wire = wires(cue).find(|(from, to)| {
        wire_line(cue, *from, *to).is_some_and(|line| distance(point, &line) * zoom < 6.0)
    });
    if let Some((_, pin)) = wire {
        return Target::Wire(pin);
    }
    for node in cue.nodes.iter().rev().filter(is_comment) {
        let rect = rect_of(node);
        if Rect::from_min_size(rect.max - Vec2::splat(16.0), Vec2::splat(18.0)).contains(point) {
            return Target::Corner(node.id);
        }
        if rect.with_max_y(rect.top() + HEAD).contains(point) {
            return Target::Node(node.id);
        }
    }
    Target::Nothing
}

/// The pin that a wire would go to here: one that is close, or a free one of the node there.
fn landing(cue: &Cue, from: Pin, point: Pos2, zoom: f32) -> Option<Pin> {
    let pins = cue.nodes.iter().flat_map(|node| {
        let pins = pins_of(node).into_iter();
        pins.filter_map(move |pin| Some((place_of(node, pin)?.distance(point), pin)))
    });
    let near = pins.filter(|(_, pin)| *pin != from && pin.node() != from.node());
    let near = near.min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, pin)) = near.filter(|(away, _)| away * zoom < 20.0) {
        return Some(pin);
    }
    let Target::Node(id) = target(cue, point, zoom) else {
        return None;
    };
    let node = cue.node(id).filter(|_| id != from.node())?;
    match from {
        Pin::Output(given) if !cue.is_synth() && !cue.node(given)?.kind.is_heard() => {
            node.kind.has_by().then_some(Pin::By(id))
        }
        // One more than it has, if all are taken.
        Pin::Output(given) => match cue.best_input(given, id) {
            Some(free) => Some(Pin::Input(id, free)),
            None => (node.kind.takes() == Takes::Many && node.inputs.len() < MOST_INPUTS)
                .then_some(Pin::Input(id, node.inputs.len())),
        },
        _ => place_of(node, Pin::Output(id)).map(|_| Pin::Output(id)),
    }
}

/// Connects a wire where it was let go, which can be an input that isn't there yet.
fn land(cue: &mut Cue, from: Pin, to: Pin) -> Result<(), String> {
    if let Pin::Input(id, input) = to
        && cue.node(id).is_some_and(|node| node.inputs.len() == input)
    {
        cue.free_input(id);
    }
    join(cue, from, to)
}

/// What an addition can be connected to.
fn fits(kind: &CueKind, from: Option<Pin>, cue: &Cue) -> bool {
    let is_parameter = matches!(kind, CueKind::Parameter { .. });
    match from {
        None => true,
        // Only numbers start something.
        Some(Pin::Input(id, input)) if cue.is_synth() => {
            let line = cue.node(id).and_then(|node| node.kind.line(input));
            let starts = line.is_some_and(|line| line.takes == synth::Takes::Start);
            let group = kind.facts().group;
            is_parameter || group == "Shape" || kind.is_heard() && !starts
        }
        Some(Pin::Output(_)) if cue.is_synth() => kind.takes() != Takes::Nothing,
        Some(Pin::By(_)) => is_parameter,
        Some(Pin::Input(..)) => kind.is_heard(),
        Some(Pin::Output(id)) => match cue.node(id).is_some_and(|node| node.kind.is_heard()) {
            true => kind.takes() != Takes::Nothing,
            false => kind.has_by(),
        },
    }
}

pub fn is_found(kind: &CueKind, wanted: &str) -> bool {
    let facts = kind.facts();
    let text = format!("{} {} {}", facts.name, facts.group, facts.about).to_lowercase();
    text.contains(&wanted.trim().to_lowercase())
}

/// The nodes that give something to these, or get something from them, also through others.
fn related(cue: &Cue, nodes: &[u32]) -> HashSet<u32> {
    let all: Vec<_> = wires(cue).map(|(from, to)| (from, to.node())).collect();
    let follow = |is_back: bool| {
        let mut known: HashSet<u32> = nodes.iter().copied().collect();
        let mut open = nodes.to_vec();
        while let Some(id) = open.pop() {
            for &(from, to) in &all {
                let (from, to) = if is_back { (to, from) } else { (from, to) };
                if from == id && known.insert(to) {
                    open.push(to);
                }
            }
        }
        known
    };
    follow(true).union(&follow(false)).copied().collect()
}

/// A kind of node in a list, with the color of its group.
pub fn kind_row(ui: &mut Ui, kind: &CueKind, name: &str, marked: bool) -> egui::Response {
    let row = crate::widgets::Row {
        // Room for the color.
        icon: Some(crate::icons::EMPTY),
        text: name,
        right: "",
        selected: marked,
        dim: false,
        indent: 0.0,
    };
    let response = row.show(ui, 22.0, 10.0);
    let middle = response.rect.left_center() + vec2(18.0, 0.0);
    let dot = Rect::from_center_size(middle, Vec2::splat(8.0));
    let color = group_color(kind.facts().group);
    ui.painter().rect_filled(dot, 2.0, color);
    response
}

impl Editor {
    /// The nodes, in all the room that is left.
    pub fn cue_area(&mut self, ui: &mut Ui) {
        let Some((id, cue)) = self.shown_cue() else {
            return;
        };
        let cue = cue.clone();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        self.graph_rect = rect;
        // The first time, everything is in it.
        if !self.cues.views.contains_key(&id) {
            self.show_cue_nodes(&[], 0.6);
        }
        self.move_cue(ui, &response, id);
        let view = self.cues.views[&id];
        if self.can_edit() {
            self.use_cue_mouse(ui, &response, &cue, view);
        }
        self.cues.pointer = (response.hover_pos()).map(|at| view.to_graph(rect, at).into());
        // As it is now, or what is dragged would stay behind the mouse.
        let cue = self.shown_cue().map_or(cue, |(_, cue)| cue.clone());
        self.paint_cue(ui, rect, &cue, view);
        let is_dragged = response.dnd_hover_payload::<CueKind>().is_some()
            || (response.dnd_hover_payload::<Asset>())
                .is_some_and(|asset| matches!(*asset, Asset::Sound(_) | Asset::Attenuation(_)));
        if is_dragged && self.can_edit() {
            let stroke = Stroke::new(2.0, FOCUS);
            (ui.painter()).rect_stroke(rect, 0.0, stroke, StrokeKind::Inside);
        }
        self.cue_menu(ui, &cue);
    }

    fn show_cue_nodes(&mut self, nodes: &[u32], least: f32) {
        let Some((id, cue)) = self.shown_cue() else {
            return;
        };
        let rect = self.graph_rect;
        let chosen = cue.nodes.iter().filter(|node| nodes.contains(&node.id));
        let around = match nodes.is_empty() {
            true => bounds_of(cue.nodes.iter()),
            false => bounds_of(chosen),
        };
        let room = rect.shrink(24.0).size().max(Vec2::splat(1.0));
        let zoom = (room / around.size().max(Vec2::splat(1.0))).min_elem();
        let zoom = zoom.clamp(least, 1.0);
        let mut offset = rect.size() / 2.0 - around.center().to_vec2() * zoom;
        // The Output is on the right, and matters most if not all of it fits.
        if around.width() * zoom > room.x {
            offset.x = rect.width() - 24.0 - around.right() * zoom;
        }
        self.cues.views.insert(id, View { offset, zoom });
    }

    /// Shows the selected nodes, or all.
    pub fn fit_cue(&mut self) {
        let nodes = self.cues.nodes.clone();
        self.show_cue_nodes(&nodes, 0.25);
    }

    pub fn cue_zoom(&self) -> f32 {
        let view = self.cues.shown.and_then(|id| self.cues.views.get(&id));
        view.map_or(1.0, |view| view.zoom)
    }

    pub fn zoom_cue(&mut self, zoom: f32, around: Option<Pos2>) {
        let rect = self.graph_rect;
        let around = around.unwrap_or(rect.center()) - rect.min;
        let shown = self.cues.shown;
        if let Some(view) = shown.and_then(|id| self.cues.views.get_mut(&id)) {
            let zoom = zoom.clamp(0.25, 2.0);
            view.offset = around - (around - view.offset) * zoom / view.zoom;
            view.zoom = zoom;
        }
    }

    fn move_cue(&mut self, ui: &Ui, response: &egui::Response, id: u32) {
        let (moved, space) = ui.input(|input| (input.pointer.delta(), input.key_down(Key::Space)));
        let is_moving = response.dragged_by(PointerButton::Secondary)
            || response.dragged_by(PointerButton::Middle)
            || response.dragged_by(PointerButton::Primary) && space && self.cues.held.is_none();
        if is_moving {
            if let Some(view) = self.cues.views.get_mut(&id) {
                view.offset += moved;
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !response.contains_pointer() {
            return;
        }
        let pointer = response.hover_pos();
        for event in ui.input(|input| input.events.clone()) {
            let factor = match event {
                Event::Zoom(factor) => factor,
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.ctrl => {
                    // Two fingers on a trackpad. Only a mouse wheel moves in whole lines.
                    if let Some(view) = self.cues.views.get_mut(&id) {
                        view.offset += delta;
                    }
                    continue;
                }
                Event::MouseWheel { unit, delta, .. } => match unit {
                    MouseWheelUnit::Point => (delta.y * 0.01).exp(),
                    _ => (delta.y * 0.12).exp(),
                },
                _ => continue,
            };
            self.zoom_cue(self.cue_zoom() * factor, pointer);
        }
    }

    fn use_cue_mouse(&mut self, ui: &Ui, response: &egui::Response, cue: &Cue, view: View) {
        let rect = response.rect;
        let (pointer, modifiers, space) = ui.input(|input| {
            let space = input.key_down(Key::Space);
            (input.pointer.clone(), input.modifiers, space)
        });
        let control = modifiers.command || modifiers.ctrl;
        let adds = modifiers.shift || control;
        let at_point = |point: Pos2| (point, view.to_graph(rect, point));
        if response.clicked()
            && let Some((_, at)) = pointer.interact_pos().map(at_point)
        {
            match target(cue, at, view.zoom) {
                Target::Pin(pin) | Target::Wire(pin) if modifiers.alt => {
                    self.edit_cue(|cue| {
                        disconnect(cue, pin);
                        Ok(())
                    });
                }
                Target::Field(id, field) if !adds => {
                    self.cues.nodes = vec![id];
                    self.click_field(cue, id, field, view);
                }
                Target::Node(id) if response.double_clicked() => {
                    self.cues.nodes = vec![id];
                    self.open_node(cue, id);
                }
                Target::Pin(pin) => self.select_cue_node(pin.node(), adds),
                Target::Node(id) | Target::Field(id, _) | Target::Corner(id) => {
                    self.select_cue_node(id, adds);
                }
                Target::Wire(_) | Target::Nothing if !adds => self.cues.nodes.clear(),
                _ => {}
            }
        }
        if response.secondary_clicked()
            && let Some((point, at)) = pointer.interact_pos().map(at_point)
        {
            let kind = match target(cue, at, view.zoom) {
                Target::Pin(pin) | Target::Wire(pin) => MenuKind::Pin(pin),
                Target::Node(id) | Target::Field(id, _) | Target::Corner(id) => {
                    if !self.cues.nodes.contains(&id) {
                        self.cues.nodes = vec![id];
                    }
                    MenuKind::Node(id)
                }
                Target::Nothing => MenuKind::Add(at.into(), None),
            };
            self.cues.menu = Some(Menu::new(point, kind));
        }
        if response.drag_started_by(PointerButton::Primary)
            && !space
            && let Some((point, at)) = pointer.press_origin().map(at_point)
        {
            self.cues.held = self.hold_cue(cue, [at, point], view.zoom, control, adds);
        }
        if self.cues.held.is_some() {
            let (point, at) = at_point(pointer.latest_pos().unwrap_or(rect.center()));
            let lands = !pointer.primary_down();
            self.move_cue_held(cue, view, [point, at], lands, modifiers.shift);
            if lands && let Some(Held::Wire { from, lifted }) = self.cues.held.take() {
                self.let_go_of_wire(cue, from, lifted, point, at);
            }
        }
        self.take_dropped_in_cue(ui, response, view);
    }

    fn select_cue_node(&mut self, id: u32, adds: bool) {
        let nodes = &mut self.cues.nodes;
        if !adds {
            *nodes = vec![id];
        } else if let Some(known) = nodes.iter().position(|known| *known == id) {
            nodes.remove(known);
        } else {
            nodes.push(id);
        }
    }

    /// A double click: a cue opens in its own tab, and others get a name.
    fn open_node(&mut self, cue: &Cue, id: u32) {
        let sound = cue.node(id).and_then(|node| match node.kind {
            CueKind::Sound { sound } => self.document.sound(sound?),
            _ => None,
        });
        match sound {
            Some(sound) if !sound.has_file() => {
                let open = crate::sound_editor::SoundAct::OpenCue(sound.id);
                self.sound_act(open);
            }
            _ => self.cues.rename = true,
        }
    }

    fn click_field(&mut self, cue: &Cue, id: u32, field: Field, view: View) {
        let Some(node) = cue.node(id) else { return };
        let fields = fields_of(node);
        let Some((_, area)) = fields.into_iter().find(|(known, _)| *known == field) else {
            return;
        };
        let place = view.to_window(self.graph_rect, area.min);
        match (field, &node.kind) {
            (Field::NoRepeat, CueKind::Random { no_repeat }) => {
                let new = f32::from(u8::from(!no_repeat));
                self.edit_cue(|cue| {
                    set_field(cue, id, field, new);
                    Ok(())
                });
            }
            (Field::Choice | Field::Chosen, _) => {
                let below = place + vec2(0.0, (area.height() + 4.0) * view.zoom);
                self.cues.menu = Some(Menu::new(below, MenuKind::Choices(id)));
            }
            _ => {
                let Some(facts) = facts_of(node, field) else {
                    return;
                };
                // Small nodes still get a field that can be read.
                let size = area.size() * view.zoom.max(1.0);
                let mut menu = Menu::new(place, MenuKind::Number(id, field, size));
                menu.search = short_number(facts.value.into());
                self.cues.menu = Some(menu);
            }
        }
    }

    fn hold_cue(
        &mut self,
        cue: &Cue,
        [at, start]: [Pos2; 2],
        zoom: f32,
        control: bool,
        adds: bool,
    ) -> Option<Held> {
        let found = target(cue, at, zoom);
        if let Target::Field(id, field) = found
            && let Some(facts) = facts_of(cue.node(id)?, field)
        {
            self.cues.nodes = vec![id];
            return Some(Held::Value {
                node: id,
                field,
                before: facts.value,
                place: facts.scale.place(facts.value),
                from: start.x,
            });
        }
        Some(match found {
            Target::Pin(pin) => match source(cue, pin).filter(|_| control) {
                Some(from) => Held::Wire {
                    from: Pin::Output(from),
                    lifted: Some(pin),
                },
                None => Held::Wire {
                    from: pin,
                    lifted: None,
                },
            },
            Target::Corner(id) => {
                self.cues.nodes = vec![id];
                Held::Corner {
                    node: id,
                    start,
                    size: size_of(cue.node(id)?).into(),
                }
            }
            Target::Node(id) | Target::Field(id, _) => {
                if !self.cues.nodes.contains(&id) {
                    self.select_cue_node(id, adds);
                }
                let mut moving: HashSet<u32> = self.cues.nodes.iter().copied().collect();
                // A comment takes along what is in it.
                for id in &self.cues.nodes {
                    let Some(node) = cue.node(*id) else { continue };
                    if !matches!(node.kind, CueKind::Comment { .. }) {
                        continue;
                    }
                    let around = rect_of(node);
                    let inside = cue.nodes.iter().filter(|node| match node.kind {
                        CueKind::Comment { .. } => around.contains_rect(rect_of(node)),
                        _ => around.contains(rect_of(node).center()),
                    });
                    moving.extend(inside.map(|node| node.id));
                }
                let nodes = cue.nodes.iter().filter(|node| moving.contains(&node.id));
                Held::Nodes {
                    start,
                    places: nodes.map(|node| (node.id, node.at)).collect(),
                }
            }
            _ => Held::Box {
                start: at.into(),
                before: if adds {
                    self.cues.nodes.clone()
                } else {
                    Vec::new()
                },
            },
        })
    }

    fn move_cue_held(
        &mut self,
        cue: &Cue,
        view: View,
        [point, at]: [Pos2; 2],
        lands: bool,
        small: bool,
    ) {
        let snapped = |value: f32| match lands {
            true => (value / STEP).round() * STEP,
            false => value,
        };
        match &mut self.cues.held {
            Some(Held::Nodes { start, places }) => {
                let moved = (point - *start) / view.zoom;
                let places: Vec<_> = (places.iter())
                    .map(|(id, [x, y])| (*id, [snapped(x + moved.x), snapped(y + moved.y)]))
                    .collect();
                self.place_cue_nodes(&places);
            }
            Some(Held::Corner { node, start, size }) => {
                let moved = (point - *start) / view.zoom;
                let size = [
                    snapped((size[0] + moved.x).max(120.0)),
                    snapped((size[1] + moved.y).max(64.0)),
                ];
                let id = *node;
                self.size_comment(id, size);
            }
            Some(Held::Value {
                node,
                field,
                place,
                from,
                ..
            }) => {
                let (id, field) = (*node, *field);
                let Some(facts) = cue.node(id).and_then(|node| facts_of(node, field)) else {
                    return;
                };
                let moved = (point.x - std::mem::replace(from, point.x)) / view.zoom;
                if moved == 0.0 {
                    return;
                }
                let moved = moved * if small { 0.1 } else { 1.0 };
                let value = if facts.has_bar {
                    *place = (*place + moved / FIELD_SIZE.x).clamp(0.0, 1.0);
                    facts.scale.value(*place, if small { 4 } else { 3 })
                } else {
                    ((facts.value + moved * 0.5) * 100.0).round() / 100.0
                };
                self.edit_cue(|cue| {
                    set_field(cue, id, field, value);
                    Ok(())
                });
            }
            Some(Held::Box { start, before }) => {
                let around = Rect::from_two_pos((*start).into(), at);
                let inside = cue.nodes.iter().filter(|node| match node.kind {
                    CueKind::Comment { .. } => around.contains_rect(rect_of(node)),
                    _ => around.intersects(rect_of(node)),
                });
                let mut nodes = before.clone();
                nodes.extend(inside.map(|node| node.id));
                nodes.sort_unstable();
                nodes.dedup();
                self.cues.nodes = nodes;
            }
            Some(Held::Wire { .. }) | None => {}
        }
        if lands && !matches!(self.cues.held, Some(Held::Wire { .. })) {
            self.cues.held = None;
        }
    }

    fn place_cue_nodes(&mut self, places: &[(u32, [f32; 2])]) {
        self.edit_cue(|cue| {
            for (id, at) in places {
                if let Some(node) = cue.node_mut(*id) {
                    node.at = *at;
                }
            }
            Ok(())
        });
    }

    fn size_comment(&mut self, id: u32, new: [f32; 2]) {
        self.edit_cue(|cue| {
            if let Some(CueKind::Comment { size }) = cue.node_mut(id).map(|node| &mut node.kind) {
                *size = new;
            }
            Ok(())
        });
    }

    fn let_go_of_wire(&mut self, cue: &Cue, from: Pin, lifted: Option<Pin>, point: Pos2, at: Pos2) {
        let zoom = self.cue_zoom();
        let to = landing(cue, from, at, zoom);
        if to.is_some() && to == lifted {
            return;
        }
        if to.is_some() || lifted.is_some() {
            self.edit_cue(|cue| {
                if let Some(lifted) = lifted {
                    disconnect(cue, lifted);
                }
                to.map_or(Ok(()), |to| land(cue, from, to))
            });
            return;
        }
        let is_free = matches!(target(cue, at, zoom), Target::Nothing | Target::Wire(_));
        if is_free && self.graph_rect.contains(point) {
            self.cues.menu = Some(Menu::new(point, MenuKind::Add(at.into(), Some(from))));
        }
    }

    /// Puts back what the mouse holds. Returns false if there is nothing.
    pub fn cancel_cue(&mut self) -> bool {
        if self.cues.menu.take().is_some() {
            return true;
        }
        match self.cues.held.take() {
            Some(Held::Nodes { places, .. }) => self.place_cue_nodes(&places),
            Some(Held::Corner { node, size, .. }) => self.size_comment(node, size),
            Some(Held::Value {
                node,
                field,
                before,
                ..
            }) => self.edit_cue(|cue| {
                set_field(cue, node, field, before);
                Ok(())
            }),
            Some(Held::Box { before, .. }) => self.cues.nodes = before,
            Some(Held::Wire { .. }) => {}
            None => return false,
        }
        true
    }

    /// Something from the palette or the assets.
    fn take_dropped_in_cue(&mut self, ui: &Ui, response: &egui::Response, view: View) {
        let Some(point) = ui.input(|input| input.pointer.latest_pos()) else {
            return;
        };
        let kind = if let Some(kind) = response.dnd_release_payload::<CueKind>() {
            (*kind).clone()
        } else {
            let hovered = response.dnd_hover_payload::<Asset>();
            let is_synth = self.shown_cue().is_some_and(|(_, cue)| cue.is_synth());
            let kind = match hovered.as_deref() {
                Some(Asset::Sound(id)) if is_synth => CueKind::Synth(SynthKind::Sound {
                    sound: Some(*id),
                    repeats: false,
                }),
                Some(Asset::Sound(id)) => CueKind::Sound { sound: Some(*id) },
                Some(Asset::Attenuation(id)) if !is_synth => CueKind::Attenuation {
                    attenuation: Some(*id),
                },
                _ => return,
            };
            if response.dnd_release_payload::<Asset>().is_none() {
                return;
            }
            kind
        };
        let at = view.to_graph(response.rect, point) - vec2(WIDTH / 2.0, HEAD / 2.0);
        self.add_cue_node(kind, at.into());
    }

    /// Adds a node where the menu was opened, with the wire that was held.
    fn add_from_menu(&mut self, kind: CueKind, at: [f32; 2], from: Option<Pin>) {
        let back = match from {
            Some(Pin::Input(..) | Pin::By(_)) => WIDTH,
            _ => 0.0,
        };
        let down = if from.is_some() { HEAD / 2.0 } else { 0.0 };
        let new = self.add_cue_node(kind, [at[0] - back, at[1] - down]);
        let Some((new, from)) = new.zip(from) else {
            return;
        };
        self.edit_cue(|cue| match from {
            Pin::Output(id) if cue.is_synth() => {
                let input = cue.best_input(id, new).unwrap_or(0);
                join(cue, from, Pin::Input(new, input))
            }
            Pin::Output(id) if cue.node(id).is_some_and(|node| node.kind.is_heard()) => {
                join(cue, from, Pin::Input(new, 0))
            }
            Pin::Output(_) => join(cue, from, Pin::By(new)),
            _ => join(cue, from, Pin::Output(new)),
        });
    }

    fn cue_menu(&mut self, ui: &Ui, cue: &Cue) {
        let Some(mut menu) = self.cues.menu.take() else {
            return;
        };
        let area = Area::new(Id::unique("cue menu"))
            .kind(egui::UiKind::Menu)
            .order(Order::Foreground)
            .fixed_pos(menu.place)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                let frame = match menu.kind {
                    MenuKind::Number(..) => Frame::NONE,
                    _ => Frame::menu(ui.style()),
                };
                frame
                    .show(ui, |ui| self.cue_menu_content(ui, cue, &mut menu))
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
            && let MenuKind::Number(id, field, _) = menu.kind
        {
            self.take_cue_number(cue, id, field, &menu.search);
        }
        // A click with the other button may have opened the next one already.
        if !done && self.cues.menu.is_none() {
            self.cues.menu = Some(menu);
        }
    }

    fn take_cue_number(&mut self, cue: &Cue, id: u32, field: Field, text: &str) {
        let Some(facts) = cue.node(id).and_then(|node| facts_of(node, field)) else {
            return;
        };
        let text = text.trim().trim_start_matches('±');
        // Germans type a comma.
        let text = text.trim_end_matches(facts.around[1].trim()).trim();
        let text = text.replace(',', ".").replace('\u{2212}', "-");
        if text == short_number(facts.value.into()) {
            return;
        }
        if let Some(number) = text.parse::<f32>().ok().filter(|number| number.is_finite()) {
            self.edit_cue(|cue| {
                set_field(cue, id, field, number);
                Ok(())
            });
        }
    }

    /// Returns true once something was chosen.
    fn cue_menu_content(&mut self, ui: &mut Ui, cue: &Cue, menu: &mut Menu) -> bool {
        ui.spacing_mut().item_spacing.y = 0.0;
        match menu.kind.clone() {
            MenuKind::Add(at, from) => self.add_node_menu(ui, cue, menu, at, from),
            MenuKind::Number(_, _, size) => {
                let field = TextEdit::singleline(&mut menu.search)
                    .margin(egui::Margin::symmetric(5, 0))
                    .font(font(NORMAL))
                    .text_color(BRIGHT)
                    .align(Align2::RIGHT_CENTER);
                let field = ui.add_sized(size, field);
                if menu.is_new {
                    let end = egui::text::CCursor::new(menu.search.chars().count());
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
                    let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field.id)
                        .unwrap_or_default();
                    state.cursor.set_char_range(Some(all));
                    state.store(ui.ctx(), field.id);
                    field.request_focus();
                }
                field.lost_focus()
            }
            MenuKind::Choices(id) => {
                let kind = cue.node(id).map(|node| &node.kind);
                let own = kind.and_then(CueKind::synth).and_then(SynthKind::choices);
                if let Some((_, names, chosen)) = own {
                    for (place, name) in names.iter().enumerate() {
                        if menu_item(ui, name, "", chosen == place, true) {
                            self.edit_cue(|cue| {
                                set_field(cue, id, Field::Chosen, place as f32);
                                Ok(())
                            });
                            return true;
                        }
                    }
                    return false;
                }
                let Some(CueKind::Parameter { choices, value, .. }) = kind else {
                    return true;
                };
                for (place, name) in choices.iter().enumerate() {
                    if menu_item(ui, name, "", *value as usize == place, true) {
                        self.edit_cue(|cue| {
                            set_field(cue, id, Field::Choice, place as f32);
                            Ok(())
                        });
                        return true;
                    }
                }
                false
            }
            MenuKind::Pin(pin) => {
                let any = has_wire(cue, pin);
                if menu_item(ui, "Break All Links", "Alt click", false, any) {
                    self.edit_cue(|cue| {
                        disconnect(cue, pin);
                        Ok(())
                    });
                }
                if let Pin::Input(id, input) = pin
                    && let Some(node) = cue.node(id)
                    && node.kind.takes() == Takes::Many
                {
                    let can = node.inputs.len() > 1;
                    if menu_item(ui, "Remove Input", "", false, can) {
                        self.edit_cue(|cue| {
                            cue.remove_input(id, input);
                            Ok(())
                        });
                    }
                }
                false
            }
            MenuKind::Node(id) => {
                let Some(node) = cue.node(id) else {
                    return true;
                };
                let key = |key: &str| format!("{COMMAND}{key}");
                if node.kind.takes() == Takes::Many {
                    let can = node.inputs.len() < MOST_INPUTS;
                    if menu_item(ui, "Add Input", "", false, can) {
                        self.edit_cue(|cue| add_input(cue, id));
                    }
                    menu_line(ui);
                }
                let any = self.cues.nodes.iter().any(|id| *id != OUTPUT);
                self.item(ui, "Rename", "F2", any, Command::Rename);
                self.item(ui, "Duplicate", &key("D"), any, Command::Duplicate);
                self.item(ui, "Copy", &key("C"), any, Command::CopyNodes);
                if menu_item(ui, "Put in a Comment", "C", false, true) {
                    self.comment_cue_nodes();
                }
                menu_line(ui);
                self.item(ui, "Delete", "Delete", any, Command::Delete);
                false
            }
        }
    }

    fn add_node_menu(
        &mut self,
        ui: &mut Ui,
        cue: &Cue,
        menu: &mut Menu,
        at: [f32; 2],
        from: Option<Pin>,
    ) -> bool {
        ui.set_width(220.0);
        let before = menu.search.clone();
        let field = search_for(ui, &mut menu.search, 220.0, "Search");
        if menu.is_new {
            field.request_focus();
        }
        if before != menu.search {
            menu.line = 0;
        }
        ui.add_space(4.0);
        let palette = self.cue_palette();
        let kinds = palette.into_iter();
        let kinds: Vec<_> = kinds
            .filter(|(name, kind)| {
                fits(kind, from, cue)
                    && (is_found(kind, &menu.search)
                        || name
                            .to_lowercase()
                            .contains(&menu.search.trim().to_lowercase()))
            })
            .collect();
        if kinds.is_empty() {
            ui.label(soft("No node has that name."));
            return false;
        }
        let presses = |key| ui.input(|input| input.num_presses(key));
        let (up, down) = (presses(Key::ArrowUp), presses(Key::ArrowDown));
        let count = kinds.len();
        menu.line = (menu.line.min(count - 1) + down + up * (count - 1)) % count;
        let enter = ui.input(|input| input.key_pressed(Key::Enter));
        let mut chosen = enter.then_some(menu.line);
        ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
            let mut group = "";
            for (place, (name, kind)) in kinds.iter().enumerate() {
                let facts = kind.facts();
                if group != facts.group {
                    group = facts.group;
                    menu_title(ui, group);
                }
                let row = kind_row(ui, kind, name, place == menu.line);
                if place == menu.line && up + down > 0 {
                    row.scroll_to_me(None);
                }
                if row.on_hover_text(facts.about).clicked() {
                    chosen = Some(place);
                }
            }
        });
        let Some(place) = chosen else { return false };
        self.add_from_menu(kinds[place].1.clone(), at, from);
        true
    }

    fn paint_cue(&mut self, ui: &Ui, rect: Rect, cue: &Cue, view: View) {
        let painter = &ui.painter_at(rect);
        paint_grid(painter, rect, view);
        let hovered = ui.input(|input| input.pointer.hover_pos());
        let hovered = hovered.filter(|at| rect.contains(*at) && self.cues.held.is_none());
        let hovered = hovered.map(|at| target(cue, view.to_graph(rect, at), view.zoom));
        let lit = self.lit_nodes();
        let synth = self.hearing.seen_synth();
        let synth = synth.filter(|_| self.cues.shown.is_some_and(|id| self.hearing.previews(id)));
        let gives = |id: u32| {
            let now = synth.and_then(|synth| synth.gives(id));
            now.or_else(|| cue.still(id, &self.hearing.try_values))
        };
        let shown = (self.cues.only_related && !self.cues.nodes.is_empty())
            .then(|| related(cue, &self.cues.nodes));
        let is_shown = |id: &u32| shown.as_ref().is_none_or(|known| known.contains(id));
        let wanted = self.cues.searches[0].trim().to_lowercase();
        for node in &cue.nodes {
            if matches!(node.kind, CueKind::Comment { .. }) {
                let chosen = self.cues.nodes.contains(&node.id);
                paint_comment(
                    painter,
                    node,
                    &self.document.cue_title(node),
                    rect,
                    view,
                    chosen,
                );
            }
        }
        let lifted = match &self.cues.held {
            Some(Held::Wire { lifted, .. }) => *lifted,
            _ => None,
        };
        let is_lit = |id: &u32| lit.as_ref().is_some_and(|lit| lit.contains(id));
        let mut all: Vec<_> = wires(cue).collect();
        // Those that are heard lie above the others.
        all.sort_by_key(|(from, to)| is_lit(from) && is_lit(&to.node()));
        for (from, to) in all {
            if lifted == Some(to) {
                continue;
            }
            let Some(line) = wire_line(cue, from, to) else {
                continue;
            };
            let line = line
                .into_iter()
                .map(|at| view.to_window(rect, at))
                .collect();
            let is_heard = is_lit(&from) && is_lit(&to.node());
            let is_sound = cue.is_sound(from);
            let color = match &hovered {
                Some(Target::Wire(pin)) if *pin == to => BRIGHT,
                _ if cue.is_synth() => wire_color(cue, from),
                _ if is_heard => LIT,
                _ if lit.is_some() => WIRE.gamma_multiply(0.45),
                _ if matches!(to, Pin::By(_)) => WORD,
                _ => WIRE,
            };
            let faint = !(is_shown(&from) && is_shown(&to.node()));
            let color = color.gamma_multiply(if faint { 0.12 } else { 1.0 });
            let width = match (is_heard, cue.is_synth(), is_sound) {
                (true, ..) => 2.8,
                (_, true, true) => 3.2,
                (_, true, false) => 1.5,
                _ => 2.0,
            };
            paint_wire(painter, line, width * view.zoom.max(0.6), color);
        }
        for node in &cue.nodes {
            if matches!(node.kind, CueKind::Comment { .. }) {
                continue;
            }
            let title = self.document.cue_title(node);
            let sound = match node.kind {
                _ if node.kind.sound().is_some() => {
                    let sound = node.kind.sound().flatten();
                    sound.and_then(|id| self.document.sound(id)).cloned()
                }
                _ => None,
            };
            let facts = sound.as_ref().filter(|sound| sound.has_file());
            let facts = facts.and_then(|sound| self.sound_facts.get(&sound.file).cloned());
            let mut painter = painter.clone();
            let is_found = wanted.is_empty()
                || title.to_lowercase().contains(&wanted)
                || is_found(&node.kind, &wanted);
            let faint = if !is_shown(&node.id) {
                0.15
            } else if !is_found {
                0.25
            } else if lit.is_some() && !is_lit(&node.id) {
                0.45
            } else {
                1.0
            };
            painter.multiply_opacity(faint);
            let look = NodeLook {
                document: &self.document,
                cue,
                view,
                rect,
                title: &title,
                facts: facts.as_ref().and_then(|facts| facts.as_deref().ok()),
                other: sound.filter(|sound| !sound.has_file()),
                gives: &gives,
                is_wrong: matches!(facts, Some(Err(_))),
                selected: self.cues.nodes.contains(&node.id),
                lit: is_lit(&node.id),
            };
            look.paint(&painter, node);
        }
        self.paint_cue_held(ui, painter, rect, cue, view);
        match hovered {
            Some(Target::Field(id, field)) if self.can_edit() => {
                let is_number = cue
                    .node(id)
                    .is_some_and(|node| facts_of(node, field).is_some());
                ui.ctx().set_cursor_icon(match is_number {
                    true => egui::CursorIcon::ResizeHorizontal,
                    false => egui::CursorIcon::PointingHand,
                });
            }
            Some(Target::Corner(_)) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
            }
            _ => {}
        }
    }

    /// The box around nodes, or the wire that is held.
    fn paint_cue_held(&self, ui: &Ui, painter: &Painter, rect: Rect, cue: &Cue, view: View) {
        let pointer = ui.input(|input| input.pointer.latest_pos());
        let waiting = self.cues.menu.as_ref().and_then(|menu| match menu.kind {
            MenuKind::Add(_, from) => Some((from?, menu.place)),
            _ => None,
        });
        let (from, mut end, is_held) = match (&self.cues.held, pointer, waiting) {
            (Some(Held::Box { start, .. }), Some(pointer), _) => {
                let start = view.to_window(rect, (*start).into());
                let fill = FOCUS.gamma_multiply(0.12);
                let line = Stroke::new(1.0, FOCUS);
                let area = Rect::from_two_pos(start, pointer);
                painter.rect(area, 0.0, fill, line, StrokeKind::Inside);
                return;
            }
            (Some(Held::Wire { from, .. }), Some(pointer), _) => (*from, pointer, true),
            (None, _, Some((from, place))) => (from, place, false),
            _ => return,
        };
        let start = cue.node(from.node()).and_then(|node| place_of(node, from));
        let Some(start) = start.map(|place| view.to_window(rect, place)) else {
            return;
        };
        let to = landing(cue, from, view.to_graph(rect, end), view.zoom).filter(|_| is_held);
        let mut hint = None;
        if let Some(to) = to
            && let Some(node) = cue.node(to.node())
        {
            if let Some(place) = place_of(node, to) {
                end = view.to_window(rect, place);
            }
            hint = Some(match land(&mut cue.clone(), from, to) {
                Ok(()) => (
                    format!("Connect to {}", self.document.cue_title(node)),
                    BRIGHT,
                ),
                Err(why) => (why, HALT),
            });
        }
        let line = match from {
            Pin::Output(_) => curve(start, end),
            _ => curve(end, start),
        };
        paint_wire(painter, line, 2.0 * view.zoom.max(0.6), WIRE);
        if let Some((text, color)) = hint {
            let galley = painter.layout(text, font(NORMAL), color, 300.0);
            let size = galley.size() + vec2(16.0, 8.0);
            let place = end + vec2(16.0, 18.0);
            let place = place.min(rect.max - size - Vec2::splat(4.0));
            let place = place.max(rect.min + Vec2::splat(4.0));
            let area = Rect::from_min_size(place, size);
            painter.rect(area, 4.0, MENU, Stroke::new(1.0, EDGE), StrokeKind::Inside);
            painter.galley(place + vec2(8.0, 4.0), galley, color);
        }
    }
}

pub fn add_input(cue: &mut Cue, id: u32) -> Result<(), String> {
    let node = cue.node_mut(id).ok_or("There is no such node.")?;
    if node.inputs.len() >= MOST_INPUTS {
        return Err(format!("A node takes {MOST_INPUTS} sounds at most."));
    }
    let free: Vec<_> = node.inputs.iter().map(|input| input.from).collect();
    // `free_input` only adds one when all have a wire.
    for input in &mut node.inputs {
        input.from = Some(id);
    }
    cue.free_input(id);
    let node = cue.node_mut(id).ok_or("There is no such node.")?;
    for (input, from) in node.inputs.iter_mut().zip(free) {
        input.from = from;
    }
    Ok(())
}

fn paint_comment(
    painter: &Painter,
    node: &CueNode,
    title: &str,
    rect: Rect,
    view: View,
    selected: bool,
) {
    let own = rect_of(node);
    let area = Rect::from_min_max(view.to_window(rect, own.min), view.to_window(rect, own.max));
    let color = COMMENT;
    painter.rect_filled(area, 4.0, color.gamma_multiply(0.22));
    let head = area.with_max_y(area.top() + HEAD * view.zoom);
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
        title,
        bold(letters(12.5, view.zoom)),
        BRIGHT,
    );
}

/// What decides how a node looks.
struct NodeLook<'a> {
    document: &'a Document,
    cue: &'a Cue,
    view: View,
    rect: Rect,
    title: &'a str,
    /// Of the file of a sound, once it was read.
    facts: Option<&'a crate::speakers::Facts>,
    /// The cue, the synth or the music that it plays.
    other: Option<Arc<SoundAsset>>,
    /// What a node of a synth gives now.
    gives: &'a dyn Fn(u32) -> Option<f32>,
    is_wrong: bool,
    selected: bool,
    lit: bool,
}

impl NodeLook<'_> {
    fn paint(&self, painter: &Painter, node: &CueNode) {
        let zoom = self.view.zoom;
        let own = rect_of(node);
        let at = |x: f32, y: f32| self.view.to_window(self.rect, own.min + vec2(x, y));
        let area = Rect::from_min_max(at(0.0, 0.0), at(own.width(), own.height()));
        if !area.expand(12.0).intersects(self.rect) {
            return;
        }
        let round = (5.0 * zoom).round().clamp(2.0, 10.0) as u8;
        let shadow = area.translate(vec2(0.0, 3.0 * zoom)).expand(1.0);
        painter.rect_filled(shadow, round, Color32::from_black_alpha(110));
        painter.rect_filled(area, round, NODE);
        let head = Rect::from_min_max(area.min, at(WIDTH, HEAD));
        let top = CornerRadius {
            nw: round,
            ne: round,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(head, top, group_color(node.kind.facts().group));
        let room = head.with_max_x(head.right() - 12.0 * zoom);
        let inside = painter.with_clip_rect(room.intersect(painter.clip_rect()));
        let name = bold(letters(12.5, zoom));
        let middle = at(10.0, HEAD / 2.0);
        inside.text(middle, Align2::LEFT_CENTER, self.title, name, BRIGHT);
        let edge = match () {
            () if self.selected => Stroke::new(2.0, FOCUS),
            () if self.is_wrong => Stroke::new(2.0, HALT),
            () if self.lit => Stroke::new(1.5, LIT),
            () => Stroke::new(1.0, NODE_EDGE),
        };
        painter.rect_stroke(area, round, edge, StrokeKind::Outside);
        let small = font(letters(12.0, zoom));
        let numbers = node.kind.numbers();
        for (row, y) in rows_of(node).0 {
            let left = at(13.0, y);
            let text = |text: &str, color| {
                let room = area.with_max_x(at(WIDTH - 8.0, 0.0).x);
                let painter = painter.with_clip_rect(room.intersect(painter.clip_rect()));
                painter.text(left, Align2::LEFT_CENTER, text, small.clone(), color);
            };
            match row {
                Row::By => match (&node.kind, node.by) {
                    (CueKind::Blend, None) => text("Distance", SOFT),
                    _ => text("On", TEXT),
                },
                Row::Input(input) => {
                    text(&self.cue.input_name(node, input), TEXT);
                    let line = node.kind.line(input);
                    let line = line.filter(|line| line.takes == synth::Takes::Number);
                    let from = node.inputs[input].from;
                    if let Some((line, now)) = line.zip(from.and_then(self.gives)) {
                        let now = format!("{}{}", rough(now), line.unit);
                        let place = at(WIDTH - 16.0, y);
                        let end = Align2::RIGHT_CENTER;
                        painter.text(place, end, now, small.clone(), WORD);
                    }
                }
                Row::Range(input) => {
                    text(&self.cue.input_name(node, input), TEXT);
                    let place = at(WIDTH - 10.0 - RANGE - 7.0, y);
                    let middle = Align2::CENTER_CENTER;
                    painter.text(place, middle, "to", small.clone(), SOFT);
                }
                Row::Chosen => {
                    let choices = node.kind.synth().and_then(SynthKind::choices);
                    text(choices.map_or("", |(name, ..)| name), TEXT);
                }
                Row::Shape => {
                    let half = (WAVE_ROW - 8.0) / 2.0;
                    let field = Rect::from_min_max(at(10.0, y - half), at(WIDTH - 10.0, y + half));
                    painter.rect_filled(field, 2.0, FIELD);
                    let line = Stroke::new(1.4 * zoom.max(0.6), LIT);
                    let points = shape_line(&node.kind, field.shrink2(vec2(0.0, 5.0 * zoom)));
                    painter.add(egui::Shape::line(points, line));
                }
                Row::Number(number) => text(numbers[number].name, TEXT),
                Row::NoRepeat => text("No Repeat", TEXT),
                Row::Choice => text("Value", TEXT),
                Row::Uses => {
                    let CueKind::Attenuation { attenuation } = node.kind else {
                        continue;
                    };
                    let known = attenuation.and_then(|id| self.document.attenuation(id));
                    match known {
                        Some(known) => text(&known.name, TEXT),
                        None => text("None chosen", DIM),
                    }
                }
                Row::Wave => {
                    let half = (WAVE_ROW - 8.0) / 2.0;
                    let field = Rect::from_min_max(at(10.0, y - half), at(WIDTH - 10.0, y + half));
                    painter.rect_filled(field, 2.0, FIELD);
                    if let Some(facts) = self.facts {
                        // Brighter while it is heard.
                        let played = self.lit.then_some(facts.length * 0.9999);
                        paint_wave(painter, field.shrink(3.0 * zoom), facts, played);
                    } else {
                        let square = Vec2::splat(20.0 * zoom);
                        let square = Rect::from_center_size(field.center(), square);
                        let icon = match (&self.other, self.is_wrong) {
                            (Some(other), _) => other.icon(),
                            (_, true) => crate::icons::WARN,
                            _ => crate::icons::SOUND,
                        };
                        icon.paint(painter, square, DIM);
                    }
                }
                Row::Length => match (self.facts, &self.other, self.is_wrong) {
                    (Some(facts), ..) => text(&length_text(facts.length), SOFT),
                    (_, Some(other), _) => text(other.kind(), SOFT),
                    (_, _, true) => text("Could not be read", HALT),
                    _ => text("No sound yet", DIM),
                },
            }
        }
        for (field, place) in fields_of(node) {
            let [least, most] = [place.min, place.max].map(|at| self.view.to_window(self.rect, at));
            self.paint_field(painter, node, field, Rect::from_min_max(least, most));
        }
        for pin in pins_of(node) {
            let Some(place) = place_of(node, pin) else {
                continue;
            };
            let place = self.view.to_window(self.rect, place);
            if self.cue.is_synth() {
                self.paint_synth_pin(painter, node, pin, place);
                continue;
            }
            let is_word = match pin {
                Pin::By(_) => true,
                Pin::Output(_) => matches!(node.kind, CueKind::Parameter { .. }),
                Pin::Input(..) => false,
            };
            let color = if is_word { WORD } else { WIRE };
            let radius = 4.2 * zoom;
            painter.circle_filled(place, radius + 2.0 * zoom, NODE_EDGE);
            let hole = Color32::from_rgb(27, 29, 31);
            let fill = if has_wire(self.cue, pin) { color } else { hole };
            let line = Stroke::new(1.8 * zoom.max(0.7), color);
            painter.circle(place, radius, fill, line);
        }
    }

    /// Round for a sound, and square for a number.
    fn paint_synth_pin(&self, painter: &Painter, node: &CueNode, pin: Pin, place: Pos2) {
        let zoom = self.view.zoom;
        let is_sound = match pin {
            Pin::Input(_, input) => match source(self.cue, pin) {
                Some(from) => self.cue.is_sound(from),
                None => {
                    let line = node.kind.line(input);
                    line.is_none_or(|line| line.takes == synth::Takes::Sound)
                }
            },
            pin => self.cue.is_sound(pin.node()),
        };
        let color = if is_sound { LIT } else { WORD };
        let hole = Color32::from_rgb(27, 29, 31);
        let fill = if has_wire(self.cue, pin) { color } else { hole };
        let line = Stroke::new(1.8 * zoom.max(0.7), color);
        let radius = 4.2 * zoom;
        if is_sound {
            painter.circle_filled(place, radius + 2.0 * zoom, NODE_EDGE);
            painter.circle(place, radius, fill, line);
        } else {
            let square = Rect::from_center_size(place, Vec2::splat(radius * 1.9));
            painter.rect_filled(square.expand(2.0 * zoom), 1.0, NODE_EDGE);
            painter.rect(square, 1.0, fill, line, StrokeKind::Middle);
        }
    }

    fn paint_field(&self, painter: &Painter, node: &CueNode, field: Field, area: Rect) {
        let zoom = self.view.zoom;
        let round = 3.0 * zoom;
        let small = font(letters(12.0, zoom));
        let written = |text: String| {
            let place = area.right_center() - vec2(6.0 * zoom, 0.0);
            let painter = painter.with_clip_rect(area.intersect(painter.clip_rect()));
            painter.text(place, Align2::RIGHT_CENTER, text, small, TEXT);
        };
        match (field, &node.kind) {
            (Field::NoRepeat, CueKind::Random { no_repeat }) => {
                let side = 14.0 * zoom;
                let place = area.right_center() - vec2(side / 2.0, 0.0);
                let square = Rect::from_center_size(place, Vec2::splat(side));
                let fill = if *no_repeat { ACCENT } else { FIELD };
                painter.rect_filled(square, round, fill);
                if *no_repeat {
                    crate::icons::TICK.paint(painter, square.shrink(2.0 * zoom), BRIGHT);
                }
            }
            (Field::Chosen, CueKind::Synth(kind)) => {
                painter.rect_filled(area, round, FIELD);
                let chosen = kind.choices().map(|(_, names, chosen)| names[chosen]);
                written(chosen.unwrap_or_default().into());
            }
            (Field::Choice, CueKind::Parameter { choices, value, .. }) => {
                painter.rect_filled(area, round, FIELD);
                let chosen = choices.get(*value as usize);
                written(chosen.cloned().unwrap_or_default());
            }
            _ => {
                let Some(facts) = facts_of(node, field) else {
                    return;
                };
                painter.rect_filled(area, round, FIELD);
                let part = facts.scale.place(facts.value);
                let filled = area.with_max_x(area.left() + area.width() * part);
                if facts.has_bar && filled.width() >= 1.0 {
                    let round = round.min(filled.width() / 2.0);
                    painter.rect_filled(filled, round, BAR_HELD);
                }
                written(facts.words(facts.value));
            }
        }
    }
}

/// A wire of a synth shows if it carries a sound or a number.
fn wire_color(cue: &Cue, from: u32) -> Color32 {
    if cue.is_sound(from) { LIT } else { WORD }
}

/// A number that changes all the time, with few digits.
pub fn rough(value: f32) -> String {
    let digits = match value.abs() {
        ..10.0 => 2,
        ..100.0 => 1,
        _ => 0,
    };
    format!("{value:.digits$}")
}

/// What a wave or a noise looks like.
fn shape_line(kind: &CueKind, area: Rect) -> Vec<Pos2> {
    const TURNS: f32 = 2.75;
    const STEPS: u32 = 132;
    let to = |way: f32, level: f32| {
        let x = area.left() + area.width() * way;
        Pos2::new(x, area.center().y - level * area.height() / 2.0)
    };
    match kind.synth() {
        Some(SynthKind::Wave { shape }) => (0..=STEPS)
            .map(|step| {
                let way = step as f32 / STEPS as f32;
                to(way, shape.at((way * TURNS).fract()))
            })
            .collect(),
        _ => (0..=STEPS / 2)
            .map(|step| {
                // Always the same, or it would move whenever the editor is drawn.
                let level = ((step * step * 37 + step * 101) % 97) as f32 / 48.0 - 1.0;
                to(step as f32 / (STEPS / 2) as f32, level * 0.9)
            })
            .collect(),
    }
}

#[cfg(test)]
pub mod tests {
    use egui::Modifiers;

    use super::*;
    use crate::{cues::CueInput, sound_editor::SoundAct};

    pub struct Test {
        pub editor: Editor,
        context: egui::Context,
        modifiers: Modifiers,
        /// What is written in the window, and where.
        texts: Vec<(String, Rect)>,
    }

    impl Test {
        /// A cue with two sounds and a parameter that isn't connected, open in its tab.
        pub fn new() -> Self {
            let mut editor = Editor::new(None, None);
            for (id, name) in [(1, "One"), (2, "Two")] {
                let mut sound = SoundAsset::of_cue(name.into(), Cue::default(), None);
                (sound.id, sound.cue, sound.file) = (id, None, "nowhere.ogg".into());
                editor.document.sounds.push(Arc::new(sound));
            }
            let mut cue = Cue::of_sounds(&[1, 2]);
            let ground = CueKind::Parameter {
                name: "Ground".into(),
                choices: vec!["Stone".into(), "Grass".into()],
                value: 0.0,
                limits: None,
            };
            cue.add(ground, [0.0, 240.0]);
            cue.add(CueKind::Switch, [240.0, 240.0]);
            let mut sound = SoundAsset::of_cue("Steps".into(), cue, None);
            sound.id = 3;
            editor.document.sounds.push(Arc::new(sound));
            editor.run_now(Command::Sound(SoundAct::OpenCue(3)));
            editor.keep_step();
            let context = egui::Context::default();
            apply_style(&context);
            let mut test = Self {
                editor,
                context,
                modifiers: Modifiers::NONE,
                texts: Vec::new(),
            };
            for _ in 0..3 {
                test.draw(Vec::new());
            }
            assert!(test.editor.cues.shown == Some(3) && test.editor.is_tab_open());
            test
        }

        pub fn draw(&mut self, mut events: Vec<Event>) {
            events.insert(0, Event::ModifiersChanged(self.modifiers));
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 860.0))),
                events,
                ..Default::default()
            };
            let mut output = self.context.run_ui(input, |ui| {
                self.editor.show(ui);
            });
            output.textures_delta.clear();
            self.texts.clear();
            for shape in &output.shapes {
                find_texts(&shape.shape, &mut self.texts);
            }
            self.editor.run_commands();
            let is_down = self.context.input(|input| input.pointer.any_down());
            self.editor.finish_frame(is_down);
        }

        /// Shows another sound of the assets, which has nodes or is music.
        pub fn open(&mut self, id: u32) {
            (self.editor).run_now(Command::Sound(SoundAct::OpenCue(id)));
            for _ in 0..3 {
                self.draw(Vec::new());
            }
            assert_eq!(self.editor.cues.shown, Some(id));
        }

        pub fn click(&mut self, at: Pos2) {
            self.draw(vec![Event::PointerMoved(at)]);
            self.draw(vec![self.button(at, true)]);
            self.draw(vec![self.button(at, false)]);
            self.draw(Vec::new());
        }

        /// Where a text is seen between the panels at the sides.
        pub fn place_of_text(&self, text: &str) -> Pos2 {
            let all = self.texts.iter().filter(|(known, _)| known == text);
            let mut all = all.map(|(_, rect)| rect.center());
            let found = all.find(|at| (300.0..1440.0).contains(&at.x) && at.y > 90.0);
            found.unwrap_or_else(|| panic!("no {text} in {:?}", self.texts))
        }

        fn cue(&self) -> &Cue {
            self.editor.shown_cue().expect("it is open").1
        }

        fn node(&self, id: u32) -> &CueNode {
            self.cue().node(id).expect("it is there")
        }

        fn button(&self, pos: Pos2, pressed: bool) -> Event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: self.modifiers,
            }
        }

        fn in_window(&self, place: Pos2) -> Pos2 {
            self.editor.cues.views[&self.editor.cues.shown.unwrap()]
                .to_window(self.editor.graph_rect, place)
        }

        /// Between two places of the graph.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            let [from, to] = [from, to].map(|place| self.in_window(place));
            self.draw(vec![Event::PointerMoved(from), self.button(from, true)]);
            for step in 1..=8 {
                let at = from + (to - from) * step as f32 / 8.0;
                self.draw(vec![Event::PointerMoved(at)]);
            }
            self.draw(vec![self.button(to, false)]);
            self.draw(Vec::new());
        }

        fn pin(&self, pin: Pin) -> Pos2 {
            place_of(self.node(pin.node()), pin).expect("it is there")
        }

        fn field(&self, id: u32, field: Field) -> Rect {
            let fields = fields_of(self.node(id));
            let mut fields = fields.into_iter();
            fields.find(|(known, _)| *known == field).unwrap().1
        }
    }

    fn find_texts(shape: &egui::Shape, texts: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                texts.push((text.galley.text().into(), text.visual_bounding_rect()))
            }
            egui::Shape::Vec(all) => all.iter().for_each(|shape| find_texts(shape, texts)),
            _ => {}
        }
    }

    // The ids that `Test::new` gives.
    const ONE: u32 = 2;
    const RANDOM: u32 = 4;
    const GROUND: u32 = 5;
    const SWITCH: u32 = 6;

    #[test]
    fn nodes_and_wires_are_dragged() {
        let mut test = Test::new();
        let before = test.cue().clone();
        // A node lands on the grid, and one step of undo takes it back.
        let title = Pos2::from(test.node(ONE).at) + vec2(60.0, 10.0);
        test.drag(title, title + vec2(-50.0, 30.0));
        assert_eq!(test.node(ONE).at, [-48.0, 32.0]);
        test.editor.run_now(Command::Undo);
        assert!(*test.cue() == before);

        let pins = [Pin::Output(GROUND), Pin::By(SWITCH)].map(|pin| test.pin(pin));
        test.drag(pins[0], pins[1]);
        assert_eq!(test.node(SWITCH).by, Some(GROUND));
        // From an input to the sound that it should get.
        let pins = [Pin::Input(SWITCH, 1), Pin::Output(ONE)].map(|pin| test.pin(pin));
        test.drag(pins[0], pins[1]);
        assert_eq!(test.node(SWITCH).inputs[1].from, Some(ONE));
        // On the node itself, it goes to a free input, or to a new one.
        let middle = rect_of(test.node(RANDOM)).center_top() + vec2(0.0, 10.0);
        let from = test.pin(Pin::Output(SWITCH));
        test.drag(from, middle);
        assert_eq!(test.node(RANDOM).inputs.len(), 3);
        assert_eq!(test.node(RANDOM).inputs[2].from, Some(SWITCH));
        // That would be a circle.
        let middle = rect_of(test.node(SWITCH)).center_top() + vec2(0.0, 10.0);
        let from = test.pin(Pin::Output(RANDOM));
        test.drag(from, middle);
        assert!(test.editor.cues.note.as_ref().unwrap().is_error);
        assert_eq!(test.node(SWITCH).inputs[0].from, None);
        // With Ctrl, a wire comes off its input.
        test.modifiers = Modifiers::CTRL | Modifiers::COMMAND;
        let from = test.pin(Pin::Input(RANDOM, 2));
        test.drag(from, from + vec2(-30.0, 90.0));
        assert_eq!(test.node(RANDOM).inputs[2].from, None);
    }

    #[test]
    fn values_are_dragged_in_the_node() {
        let mut test = Test::new();
        let bar = test.field(OUTPUT, Field::Number(0));
        test.drag(bar.center(), bar.center() - vec2(200.0, 0.0));
        assert_eq!(test.node(OUTPUT).kind.number(0), 0.0);
        let bar = test.field(RANDOM, Field::Input(1));
        let zoomless = bar.center() - vec2(FIELD_SIZE.x / 2.0, 0.0);
        test.drag(bar.center(), zoomless);
        let weight = test.node(RANDOM).inputs[1].value;
        assert!((weight - 0.5).abs() < 0.02, "{weight}");
        let check = test.field(RANDOM, Field::NoRepeat).right_center() - vec2(6.0, 0.0);
        test.drag(check, check);
        assert_eq!(test.node(RANDOM).kind, CueKind::Random { no_repeat: false });
    }

    #[test]
    fn nodes_are_copied_deleted_and_commented() {
        let mut test = Test::new();
        let count = test.cue().nodes.len();
        test.editor.cues.nodes = vec![ONE, RANDOM, OUTPUT];
        let text = test.editor.copy_cue_nodes().unwrap();
        assert!(test.editor.cue_shortcut(&Event::Paste(text)));
        assert_eq!(test.cue().nodes.len(), count + 2);
        let new = test.editor.cues.nodes.clone();
        assert_eq!(test.node(new[1]).inputs[0].from, Some(new[0]));
        test.editor.run_now(Command::Delete);
        assert_eq!(test.cue().nodes.len(), count);
        // The output stays.
        test.editor.cues.nodes = vec![OUTPUT];
        test.editor.run_now(Command::Delete);
        assert_eq!(test.cue().nodes.len(), count);
        // A comment takes along what is in it.
        test.editor.cues.nodes = vec![ONE, 3];
        test.editor.comment_cue_nodes();
        test.editor.cues.rename = false;
        let comment = rect_of(test.cue().nodes.last().unwrap());
        let title = comment.min + vec2(20.0, 10.0);
        let before = test.node(3).at;
        test.drag(title, title + vec2(-16.0, 0.0));
        assert_eq!(test.node(3).at, [before[0] - 16.0, before[1]]);
        test.editor.run_now(Command::Sound(SoundAct::CloseCue(3)));
        assert!(!test.editor.is_tab_open());
    }

    #[test]
    fn a_cue_and_its_sounds_are_not_deleted_while_used() {
        let mut test = Test::new();
        let delete = |id| Command::Sound(SoundAct::Delete(id));
        test.editor.run_now(delete(1));
        assert!(test.editor.alert.take().unwrap().contains("Steps plays it"));
        // A cue can't be in itself, also through another.
        let made = test.editor.sound_act_now(SoundAct::NewCue(vec![3]));
        let outer = made.unwrap().unwrap();
        assert!(!test.editor.can_be_in(outer, 3) && test.editor.can_be_in(3, outer));
        test.editor.edit_cue(|cue| {
            cue.add(CueKind::Sound { sound: Some(outer) }, [0.0; 2]);
            Ok(())
        });
        assert!(test.editor.cues.note.take().unwrap().is_error);
        test.editor.run_now(delete(outer));
        test.editor.run_now(delete(3));
        assert!(test.editor.document.sounds.len() == 2 && !test.editor.is_tab_open());
    }

    #[test]
    fn a_new_input_is_added_beside_free_ones() {
        let mut cue = Cue::default();
        let blend = cue.add(CueKind::Blend, [0.0; 2]).unwrap();
        add_input(&mut cue, blend).unwrap();
        let inputs = &cue.node(blend).unwrap().inputs;
        let new = CueInput {
            from: None,
            value: 40.0,
        };
        assert_eq!(
            inputs.as_slice()[1..],
            [CueInput { value: 20.0, ..new }, new]
        );
    }

    #[test]
    fn tabs_belong_to_their_scene() {
        use crate::scene_tabs::SceneAct;
        let mut test = Test::new();
        test.editor.cues.again = true;
        test.editor.run_now(Command::Scene(SceneAct::Add));
        assert!(!test.editor.is_tab_open() && test.editor.cues.open.is_empty());
        test.editor.run_now(Command::Scene(SceneAct::Open(0)));
        assert!(!test.editor.is_tab_open() && test.editor.cues.open == [3]);
    }

    #[test]
    fn stop_also_stops_what_plays_again_and_again() {
        let mut test = Test::new();
        test.editor.cues.again = true;
        test.editor.listen_to_cue();
        test.editor.run_commands();
        test.editor.follow_cue_preview();
        assert!(test.editor.hearing.is_previewing());
        test.editor.listen_to_cue();
        test.editor.run_commands();
        test.editor.follow_cue_preview();
        assert!(!test.editor.hearing.is_previewing());
    }

    #[test]
    fn cues_are_not_too_deep_in_each_other() {
        let mut test = Test::new();
        for inside in 3..10 {
            let made = test.editor.sound_act_now(SoundAct::NewCue(vec![inside]));
            assert_eq!(made, Ok(Some(inside + 1)));
        }
        let before = test.editor.document.clone();
        (test.editor.sound_act_now(SoundAct::NewCue(vec![10]))).unwrap_err();
        assert!(test.editor.document == before);
        let made = test.editor.sound_act_now(SoundAct::NewCue(vec![1]));
        let more = made.unwrap();
        // The innermost one would make the outermost too deep.
        test.editor.run_now(Command::Sound(SoundAct::OpenCue(3)));
        test.editor.edit_cue(|cue| {
            cue.add(CueKind::Sound { sound: more }, [0.0; 2]);
            Ok(())
        });
        assert!(test.editor.cues.note.take().unwrap().is_error);
        test.editor.document.check_sounds().unwrap();
    }

    #[test]
    fn names_differ_in_more_than_large_letters() {
        let mut test = Test::new();
        let ground = test.node(GROUND).kind.clone();
        test.editor.edit_cue(|cue| {
            let CueKind::Parameter { choices, value, .. } = ground else {
                unreachable!()
            };
            let name = "GROUND".into();
            cue.add(
                CueKind::Parameter {
                    name,
                    choices,
                    value,
                    limits: None,
                },
                [0.0; 2],
            );
            cue.add_choice(GROUND, "grass");
            Ok(())
        });
        let CueKind::Parameter { name, .. } = &test.cue().nodes.last().unwrap().kind else {
            unreachable!()
        };
        assert_eq!(name, "GROUND 2");
        let CueKind::Parameter { choices, .. } = &test.node(GROUND).kind else {
            unreachable!()
        };
        assert_eq!(choices[2], "grass 2");
    }

    #[test]
    fn synths_are_built_from_sounds_and_numbers() {
        let mut test = Test::new();
        let made = test.editor.sound_act_now(SoundAct::NewSynth);
        // It opens with a double click.
        assert_eq!(test.editor.cues.shown, Some(3));
        test.open(made.unwrap().unwrap());
        assert!(test.cue().is_synth() && test.editor.cue_problems().is_empty());
        let wave = test.node(OUTPUT).inputs[0].from.unwrap();
        let mut add = |kind, at| test.editor.add_cue_node(kind, at).unwrap();
        let speed = add(
            CueKind::Parameter {
                name: "Speed".into(),
                choices: Vec::new(),
                value: 0.5,
                limits: None,
            },
            [-480.0, 0.0],
        );
        let range = add(CueKind::Synth(SynthKind::MapRange), [-240.0, 0.0]);
        let filter = add(
            CueKind::Synth(SynthKind::Filter {
                keeps: crate::synth::Keeps::Low,
            }),
            [0.0, 240.0],
        );
        test.editor.cues.views.clear();
        for _ in 0..3 {
            test.draw(Vec::new());
        }
        for (from, to) in [
            (speed, Pin::Input(range, 0)),
            (range, Pin::Input(wave, 0)),
            (wave, Pin::Input(filter, 0)),
            (filter, Pin::Input(OUTPUT, 0)),
        ] {
            let pins = [Pin::Output(from), to].map(|pin| test.pin(pin));
            test.drag(pins[0], pins[1]);
            let Pin::Input(node, input) = to else {
                unreachable!()
            };
            assert_eq!(test.node(node).inputs[input].from, Some(from));
        }
        assert!(test.cue().is_sound(filter) && !test.cue().is_sound(range));
        // On the node itself, a number goes to a number and not to the sound.
        let middle = rect_of(test.node(filter)).center_top() + vec2(0.0, 10.0);
        let from = test.pin(Pin::Output(range));
        test.drag(from, middle);
        let inputs: Vec<_> = (test.node(filter).inputs.iter())
            .map(|input| input.from)
            .collect();
        assert_eq!(inputs, [Some(wave), Some(range), None]);

        let bar = test.field(wave, Field::Input(1));
        test.drag(bar.center(), bar.center() - vec2(200.0, 0.0));
        assert_eq!(test.node(wave).inputs[1].value, 0.0);
        test.editor.run_now(Command::Undo);
        assert_eq!(test.node(wave).inputs[1].value, 0.5);
        // A synth is no place for the nodes of a cue.
        let count = test.cue().nodes.len();
        test.editor.cues.nodes = vec![wave, filter];
        let text = test.editor.copy_cue_nodes().unwrap();
        test.editor.cue_shortcut(&Event::Paste(text.clone()));
        assert_eq!(test.cue().nodes.len(), count + 2);
        test.open(3);
        let count = test.cue().nodes.len();
        test.editor.cue_shortcut(&Event::Paste(text));
        assert_eq!(test.cue().nodes.len(), count);
        test.editor.document.check_sounds().unwrap();
    }
}
