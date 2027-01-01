//! Puts nodes of a material in line, and finds those that belong together.

use std::collections::HashSet;

use egui::{Key, Modifiers, Rect};

use crate::{
    editor_ui::{ALT, SHIFT},
    graph_canvas::STEP,
    graph_ui::{place_of, rect_of},
    material_graph::{Graph, Kind, Pin},
};

/// How the selected nodes are put in line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    Across,
    Down,
    Straight,
}

impl Arrange {
    /// With the names and the keys that menus show.
    pub const ALL: [(Self, &'static str, &'static str); 9] = [
        (Self::Left, "Align Left", "A"),
        (Self::Center, "Align Center", "S"),
        (Self::Right, "Align Right", "D"),
        (Self::Top, "Align Top", "W"),
        (Self::Middle, "Align Middle", "W"),
        (Self::Bottom, "Align Bottom", "S"),
        (Self::Across, "Distribute Horizontally", ""),
        (Self::Down, "Distribute Vertically", ""),
        (Self::Straight, "Straighten Connections", "Q"),
    ];

    /// The keys as they are written on this computer.
    pub fn keys(self) -> String {
        let (.., key) = Self::ALL
            .into_iter()
            .find(|(known, ..)| *known == self)
            .expect("all of them are there");
        match self {
            Self::Center | Self::Middle => format!("{SHIFT}{}{key}", ALT),
            Self::Across | Self::Down | Self::Straight => key.into(),
            _ => format!("{SHIFT}{key}"),
        }
    }

    /// The same keys as in Unreal.
    pub fn of_key(key: Key, modifiers: Modifiers) -> Option<Self> {
        if modifiers.command || modifiers.ctrl {
            return None;
        }
        Some(match (key, modifiers.shift, modifiers.alt) {
            (Key::A, true, false) => Self::Left,
            (Key::D, true, false) => Self::Right,
            (Key::W, true, false) => Self::Top,
            (Key::S, true, false) => Self::Bottom,
            (Key::W, true, true) => Self::Middle,
            (Key::S, true, true) => Self::Center,
            (Key::Q, false, false) => Self::Straight,
            _ => return None,
        })
    }

    /// Where the nodes go. Those that are there already are left out.
    pub fn places(self, graph: &Graph, nodes: &[u32]) -> Vec<(u32, [f32; 2])> {
        let nodes = graph.nodes.iter().filter(|node| nodes.contains(&node.id));
        let mut rects: Vec<(u32, Rect)> = nodes.map(|node| (node.id, rect_of(node))).collect();
        if rects.len() < 2 {
            return Vec::new();
        }
        let before = rects.clone();
        let around = rects.iter().map(|(_, rect)| *rect);
        let around = around.reduce(Rect::union).unwrap_or(Rect::ZERO);
        match self {
            Self::Across | Self::Down => {
                let axis = usize::from(self == Self::Down);
                rects.sort_by(|(_, a), (_, b)| a.min[axis].total_cmp(&b.min[axis]));
                let full: f32 = rects.iter().map(|(_, rect)| rect.size()[axis]).sum();
                let gap = (around.size()[axis] - full) / (rects.len() - 1) as f32;
                // Nodes that cover each other come apart.
                let gap = gap.max(STEP * 2.0);
                let mut next = around.min[axis];
                for (_, rect) in &mut rects {
                    let size = rect.size();
                    rect.min[axis] = next;
                    rect.max = rect.min + size;
                    next += size[axis] + gap;
                }
            }
            Self::Straight => straighten(graph, &mut rects),
            _ => {
                for (_, rect) in &mut rects {
                    let size = rect.size();
                    let mut corner = rect.min;
                    match self {
                        Self::Left => corner.x = around.left(),
                        Self::Center => corner.x = around.center().x - size.x / 2.0,
                        Self::Right => corner.x = around.right() - size.x,
                        Self::Top => corner.y = around.top(),
                        Self::Middle => corner.y = around.center().y - size.y / 2.0,
                        _ => corner.y = around.bottom() - size.y,
                    }
                    *rect = Rect::from_min_size(corner, size);
                }
            }
        }
        let moved = rects.into_iter().filter(|known| !before.contains(known));
        moved.map(|(id, rect)| (id, rect.min.into())).collect()
    }
}

/// Moves nodes up or down until the wires between them are level, starting from the right.
fn straighten(graph: &Graph, rects: &mut [(u32, Rect)]) {
    rects.sort_by(|(_, a), (_, b)| b.left().total_cmp(&a.left()));
    for index in 1..rects.len() {
        let (right, rest) = rects.split_at_mut(index);
        let (id, rect) = &mut rest[0];
        let level = graph.wires.iter().find_map(|wire| {
            let (_, end) = right.iter().find(|(known, _)| *known == wire.to)?;
            if wire.from != *id {
                return None;
            }
            // How far down the pins are in their nodes.
            let pin = |node: u32, pin: Pin| {
                let node = graph.node(node)?;
                Some(place_of(node, &pin)?.y - node.place[1])
            };
            let from = pin(wire.from, Pin::output(wire.from, &wire.output))?;
            let to = pin(wire.to, Pin::input(wire.to, &wire.input))?;
            Some(end.top() + to - from)
        });
        if let Some(top) = level {
            *rect = Rect::from_min_size(egui::pos2(rect.left(), top), rect.size());
        }
    }
}

/// The nodes that lead to some nodes, and those that they lead to.
pub fn related(graph: &Graph, nodes: &[u32]) -> HashSet<u32> {
    let named = |id: u32, from: Kind, to: Kind| {
        let name = graph.node(id).filter(|node| node.kind == from);
        let name = name.map(|node| node.title());
        let others = graph.nodes.iter().filter(move |node| node.kind == to);
        others
            .filter(move |node| name.as_ref() == Some(&node.title()))
            .map(|node| node.id)
    };
    let mut all: HashSet<u32> = nodes.iter().copied().collect();
    for forward in [false, true] {
        let mut waiting = nodes.to_vec();
        let mut seen: HashSet<u32> = waiting.iter().copied().collect();
        while let Some(id) = waiting.pop() {
            let wires = graph.wires.iter().filter_map(|wire| match forward {
                true => (wire.from == id).then_some(wire.to),
                false => (wire.to == id).then_some(wire.from),
            });
            let (from, to) = match forward {
                true => (Kind::NamedReroute, Kind::NamedRerouteUsage),
                false => (Kind::NamedRerouteUsage, Kind::NamedReroute),
            };
            for next in wires.chain(named(id, from, to)) {
                if seen.insert(next) {
                    waiting.push(next);
                }
            }
        }
        all.extend(seen);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_get_in_line() {
        let mut graph = Graph::default();
        let a = graph.add(Kind::Constant, [-500.0, 40.0]).unwrap();
        let b = graph.add(Kind::OneMinus, [-250.0, 90.0]).unwrap();
        let c = graph.add(Kind::Constant, [-480.0, 400.0]).unwrap();
        graph.connect(a, "out", b, "input").unwrap();
        graph.connect(b, "out", 1, "roughness").unwrap();
        let left = Arrange::Left.places(&graph, &[a, b, c]);
        assert_eq!(left, [(b, [-500.0, 90.0]), (c, [-500.0, 400.0])]);
        assert!(Arrange::Left.places(&graph, &[a]).is_empty());
        let level = Arrange::Straight.places(&graph, &[a, b, 1]);
        graph.place(&level);
        let pin = |node: u32, pin: Pin| place_of(graph.node(node).unwrap(), &pin).unwrap().y;
        let ends = [
            pin(a, Pin::output(a, "out")) - pin(b, Pin::input(b, "input")),
            pin(b, Pin::output(b, "out")) - pin(1, Pin::input(1, "roughness")),
        ];
        assert!(ends.iter().all(|apart| apart.abs() < 1e-3), "{ends:?}");
        assert_eq!(related(&graph, &[b]), HashSet::from([a, b, 1]));
        assert_eq!(related(&graph, &[c]), HashSet::from([c]));
    }
}
