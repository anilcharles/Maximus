//! Material functions, which are nodes that are made of nodes, and named reroutes, which lead a wire
//! on without a line. Both are replaced by plain nodes before shader code is made.
//!
//! A function is a material whose graph has Function Output nodes. `Graph::link` gives every graph
//! the functions that it uses, so that it can be understood without its document.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use crate::{
    document::Document,
    material_graph::{Graph, Kind, Linked, Node, Problem, Value, Wire},
    materials::{MaterialAsset, Source},
};

/// The pins of a Material Function node. The `Function Input` and `Function Output` nodes say with
/// their number which one they are for.
pub const INPUTS: [&str; 8] = ["in1", "in2", "in3", "in4", "in5", "in6", "in7", "in8"];
pub const OUTPUTS: [&str; 4] = ["out1", "out2", "out3", "out4"];
/// What a Function Input can take.
pub const TYPES: [&str; 4] = ["Scalar", "Vector2", "Vector3", "Vector4"];
/// More nodes than this are a mistake, such as functions that use each other many times.
pub const MOST_NODES: usize = 4000;
/// The ids of nodes that come from functions are higher than this.
const FIRST_INSIDE: u32 = 1_000_000;

/// What a node that uses a function shows of it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Signature {
    pub name: String,
    pub about: String,
    pub inputs: Vec<(&'static str, String, u8)>,
    pub outputs: Vec<(&'static str, String)>,
}

impl Signature {
    fn new(name: &str, graph: &Graph) -> Self {
        let pins = |kind: Kind| {
            let nodes = graph.nodes.iter().filter(move |node| node.kind == kind);
            let mut pins: Vec<_> = nodes.map(|node| (pin_number(node), node)).collect();
            pins.sort_by_key(|(number, node)| (*number, node.id));
            pins.dedup_by_key(|(number, _)| *number);
            pins
        };
        Self {
            name: name.into(),
            about: graph.about.clone(),
            inputs: pins(Kind::FunctionInput)
                .into_iter()
                .map(|(number, node)| (INPUTS[number], node.title(), node.choice("type") as u8 + 1))
                .collect(),
            outputs: pins(Kind::FunctionOutput)
                .into_iter()
                .map(|(number, node)| (OUTPUTS[number], node.title()))
                .collect(),
        }
    }
}

/// Which pin a Function Input or Output is for, from 0.
fn pin_number(node: &Node) -> usize {
    let number = (node.get("number").number().round() as usize).saturating_sub(1);
    number.min(most_pins(node.kind) - 1)
}

fn is_input(node: &Node) -> bool {
    node.kind == Kind::FunctionInput
}

/// How many Function Inputs or Outputs a function can have.
pub fn most_pins(kind: Kind) -> usize {
    match kind {
        Kind::FunctionInput => INPUTS.len(),
        _ => OUTPUTS.len(),
    }
}

/// Where a result of a node that is gone comes from: a node and its output.
type Results = HashMap<(u32, String), (u32, String)>;

/// A graph without functions and named reroutes.
pub struct Flat {
    pub graph: Graph,
    /// The node in the original graph that a node comes from, if that is another.
    pub owners: HashMap<u32, u32>,
    /// What gives the value of an output of a node that is gone.
    pub results: Results,
}

impl Flat {
    /// Puts problems where a person can see them.
    pub fn show(&self, problems: &mut Vec<Problem>, graph: &Graph) {
        for problem in problems.iter_mut() {
            if let Some(owner) = self.owners.get(&problem.node) {
                problem.node = *owner;
                if let Some(node) = graph.node(*owner) {
                    problem.text = format!("In {}: {}", node.title(), problem.text);
                }
            }
        }
        let mut known: Vec<Problem> = Vec::new();
        problems.retain(|problem| {
            let is_new = !known.contains(problem);
            known.push(problem.clone());
            is_new
        });
    }
}

/// Lets wires come from the named reroute itself instead of from where its name is used.
fn join_names(graph: &mut Graph, mut results: Option<&mut Results>) {
    let named = |kind: Kind| {
        let nodes = graph.nodes.iter().filter(move |node| node.kind == kind);
        nodes.map(|node| (node.id, node.title()))
    };
    let sources: HashMap<String, u32> = named(Kind::NamedReroute)
        .map(|(id, name)| (name, id))
        .collect();
    let uses: Vec<_> = named(Kind::NamedRerouteUsage).collect();
    for (id, name) in uses {
        let Some(source) = sources.get(&name) else {
            continue;
        };
        for wire in graph.wires.iter_mut().filter(|wire| wire.from == id) {
            wire.from = *source;
        }
        if let Some(results) = results.as_mut() {
            results.insert((id, "out".into()), (*source, "out".into()));
        }
        graph.nodes.retain(|node| node.id != id);
    }
}

impl Graph {
    /// Whether it has Function Outputs, so that other materials can use it as a node.
    pub fn is_function(&self) -> bool {
        self.nodes
            .iter()
            .any(|node| node.kind == Kind::FunctionOutput)
    }

    /// Makes a Reroute, or what is connected to it, known by a name.
    pub fn name_reroute(&mut self, id: u32) -> Result<(), String> {
        let node = self.nodes.iter_mut().find(|node| node.id == id);
        let node = node.ok_or("That node is gone.")?;
        if node.kind != Kind::Reroute {
            return Err("Only a Reroute can get a name to be used by.".into());
        }
        node.kind = Kind::NamedReroute;
        let label = std::mem::take(&mut node.label);
        let name = if label.is_empty() {
            "Named".into()
        } else {
            label
        };
        self.set(id, "name", Value::Text(name))
    }

    /// A new function that gives back what it gets.
    pub fn new_function() -> Self {
        let mut graph = Self::default();
        let input = graph.add(Kind::FunctionInput, [-560.0, 0.0]);
        let output = graph.add(Kind::FunctionOutput, [-240.0, 0.0]);
        if let (Ok(input), Ok(output)) = (input, output) {
            graph
                .connect(input, "out", output, "input")
                .expect("an output takes anything");
        }
        graph
    }

    /// The ids of the functions that it uses itself.
    pub fn called(&self) -> impl Iterator<Item = u32> {
        let nodes = self.nodes.iter();
        let nodes = nodes.filter(|node| node.kind == Kind::MaterialFunction);
        let ids = nodes.map(|node| node.get("function").number() as u32);
        ids.filter(|id| *id != 0)
    }

    /// Whether it has nodes that `flat` replaces.
    fn has_more(&self) -> bool {
        self.nodes.iter().any(|node| {
            matches!(
                node.kind,
                Kind::MaterialFunction | Kind::NamedReroute | Kind::NamedRerouteUsage
            )
        })
    }

    /// Whether `link` has something to do.
    fn needs_link(&self) -> bool {
        self.has_more() || *self.linked != Linked::default()
    }

    /// Takes over the functions that it uses, also those that they use. `find` gives the name and
    /// the graph for the id of a material.
    pub fn link<'a>(&mut self, find: &dyn Fn(u32) -> Option<(&'a str, &'a Graph)>) {
        if !self.has_more() {
            *self.linked = Linked::default();
            return;
        }
        let mut functions = BTreeMap::new();
        let mut names = HashMap::new();
        let mut waiting: Vec<u32> = self.called().collect();
        while let Some(id) = waiting.pop() {
            if functions.contains_key(&id) {
                continue;
            }
            if let Some((name, graph)) = find(id).filter(|(_, graph)| graph.is_function()) {
                waiting.extend(graph.called());
                names.insert(id, name);
                let mut bare = graph.clone();
                bare.linked = Box::default();
                for node in &mut bare.nodes {
                    node.call = None;
                    // Moving nodes of a function changes nothing for those that use it.
                    node.place = [0.0; 2];
                }
                functions.insert(id, Arc::new(bare));
            }
        }
        for node in &mut self.nodes {
            if node.kind == Kind::MaterialFunction {
                let id = node.get("function").number() as u32;
                let known = functions.get(&id).zip(names.get(&id));
                node.call = known.map(|(graph, name)| Arc::new(Signature::new(name, graph)));
            }
        }
        self.linked.functions = functions;
        self.linked.flat = None;
        self.linked.flat = Some(Arc::new(self.flat().graph));
    }

    /// What it really is, without functions, as of the last `link`.
    pub fn real(&self) -> &Self {
        self.linked.flat.as_deref().unwrap_or(self)
    }

    /// Replaces functions and named reroutes by the nodes that they stand for. Nodes that have no
    /// function, or one that uses itself, stay.
    pub fn flat(&self) -> Flat {
        let mut graph = self.clone();
        graph.linked = Box::default();
        let mut flat = Flat {
            graph,
            owners: HashMap::new(),
            results: HashMap::new(),
        };
        if !self.has_more() {
            return flat;
        }
        join_names(&mut flat.graph, Some(&mut flat.results));
        let calls = self.nodes.iter();
        let calls = calls.filter(|node| node.kind == Kind::MaterialFunction);
        let mut waiting: Vec<(u32, Vec<u32>)> = calls.map(|node| (node.id, Vec::new())).collect();
        while let Some((call, above)) = waiting.pop() {
            self.put_in(&mut flat, call, above, &mut waiting);
        }
        flat
    }

    /// Puts the nodes of a function in the place of a node that uses it.
    fn put_in(
        &self,
        flat: &mut Flat,
        call: u32,
        mut above: Vec<u32>,
        waiting: &mut Vec<(u32, Vec<u32>)>,
    ) {
        let graph = &mut flat.graph;
        let id = graph
            .node(call)
            .map_or(0, |node| node.get("function").number() as u32);
        let Some(function) = self.linked.functions.get(&id) else {
            return;
        };
        if above.contains(&id) || graph.nodes.len() + function.nodes.len() > MOST_NODES {
            if let Some(node) = graph.nodes.iter_mut().find(|node| node.id == call) {
                // One without a name is refused.
                node.call = Some(Arc::default());
            }
            return;
        }
        above.push(id);
        let owner = flat.owners.get(&call).copied().unwrap_or(call);
        let mut part = (**function).clone();
        join_names(&mut part, None);
        // Far from the nodes of the graph itself, so that one more there changes no names in the code.
        let mut next = graph.highest_id().max(FIRST_INSIDE);
        let mut ids = HashMap::new();
        for node in &part.nodes {
            if matches!(
                node.kind,
                Kind::Material | Kind::FunctionOutput | Kind::Comment
            ) {
                continue;
            }
            next += 1;
            ids.insert(node.id, next);
            flat.owners.insert(next, owner);
            if node.kind == Kind::MaterialFunction {
                waiting.push((next, above.clone()));
            }
            graph.nodes.push(Node {
                id: next,
                ..node.clone()
            });
        }
        let mut given = HashMap::new();
        for wire in &part.wires {
            let Some(&from) = ids.get(&wire.from) else {
                continue;
            };
            if let Some(&to) = ids.get(&wire.to) {
                graph.wires.push(Wire {
                    from,
                    to,
                    ..wire.clone()
                });
            } else if let Some(node) = part.node(wire.to)
                && node.kind == Kind::FunctionOutput
                && let Some(pin) = OUTPUTS.get(pin_number(node))
            {
                given.insert(*pin, (from, wire.output.clone()));
            }
        }
        for node in part
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::FunctionInput)
        {
            let to = ids[&node.id];
            let pin = INPUTS.get(pin_number(node)).copied().unwrap_or_default();
            if let Some(wire) = graph.wire_to(call, pin).cloned() {
                graph.disconnect(to, "preview");
                graph.wires.push(Wire {
                    to,
                    input: "preview".into(),
                    ..wire
                });
            }
        }
        for wire in graph.wires.iter_mut().filter(|wire| wire.from == call) {
            if let Some((from, output)) = given.get(wire.output.as_str()) {
                (wire.from, wire.output) = (*from, output.clone());
            }
        }
        for (from, output) in flat.results.values_mut() {
            if *from == call
                && let Some(found) = given.get(output.as_str())
            {
                (*from, *output) = found.clone();
            }
        }
        if owner == call {
            let given = given.into_iter();
            let given = given.map(|(pin, found)| ((call, pin.to_string()), found));
            flat.results.extend(given);
        }
        // An output that the function doesn't have is a problem of the node, so that stays then.
        if graph.wires.iter().all(|wire| wire.from != call) {
            graph.remove(&[call]);
        }
    }

    /// Makes a function of some nodes, and puts a node that uses it in their place. `name` is the id
    /// that the function is going to have.
    pub fn collapse(&mut self, nodes: &[u32], name: u32) -> Result<(Self, u32), String> {
        let chosen: HashSet<u32> = self
            .nodes
            .iter()
            .filter(|node| nodes.contains(&node.id) && node.kind != Kind::Material)
            .map(|node| node.id)
            .collect();
        let is_plain = |node: &&Node| chosen.contains(&node.id) && node.kind != Kind::Comment;
        if !self.nodes.iter().any(|node| is_plain(&node)) {
            return Err("Select the nodes that the function should have.".into());
        }
        let is_pin = |node: &Node| {
            chosen.contains(&node.id)
                && matches!(node.kind, Kind::FunctionInput | Kind::FunctionOutput)
        };
        if self.nodes.iter().any(is_pin) {
            return Err("The inputs and outputs of a function can't go into another.".into());
        }
        let checked = self.check();
        let mut whole = self.clone();
        // Names don't reach from a function into what uses it.
        let sources: HashMap<String, u32> = whole
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::NamedReroute)
            .map(|node| (node.title(), node.id))
            .collect();
        let uses = whole.nodes.iter();
        let uses = uses.filter(|node| node.kind == Kind::NamedRerouteUsage);
        let apart = uses.filter_map(|node| {
            let source = *sources.get(&node.title())?;
            (chosen.contains(&source) != chosen.contains(&node.id)).then_some((node.id, source))
        });
        let apart: Vec<(u32, u32)> = apart.collect();
        for (from, source) in &apart {
            for wire in whole.wires.iter_mut().filter(|wire| wire.from == *from) {
                wire.from = *source;
            }
        }
        whole.remove(&apart.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        let inside: Vec<u32> = whole
            .nodes
            .iter()
            .filter(|node| chosen.contains(&node.id))
            .map(|node| node.id)
            .collect();
        let (left, right, top) = whole.sides(&inside);
        let mut function = Self::default();
        let ids = function.paste_all(&whole.part(&inside), [0.0; 2]);
        let mut wires = Vec::new();
        let mut sources: Vec<(u32, String)> = Vec::new();
        let is_in = |id: u32| inside.contains(&id);
        for wire in &whole.wires {
            if is_in(wire.from) || !is_in(wire.to) {
                continue;
            }
            let source = (wire.from, wire.output.clone());
            let known = sources.iter().position(|known| *known == source);
            let index = match known {
                Some(index) => index,
                None if sources.len() == INPUTS.len() => {
                    return Err(format!(
                        "These nodes need more than {} values from outside.",
                        INPUTS.len()
                    ));
                }
                None => {
                    let y = top + 130.0 * sources.len() as f32;
                    let node = function.add(Kind::FunctionInput, [left - 260.0, y])?;
                    let to = whole.node(wire.to);
                    let mut pins = to.into_iter().flat_map(Node::inputs);
                    let name = pins.find(|(input, _)| input.id == wire.input);
                    let name = name.map_or("", |(_, name)| name);
                    if !name.is_empty() {
                        function.set(node, "name", Value::Text(name.into()))?;
                    }
                    let width = checked.width(wire.from, &wire.output).clamp(1, 4);
                    let kind = TYPES[usize::from(width) - 1];
                    function.set(node, "type", Value::Text(kind.into()))?;
                    sources.push(source);
                    wires.push((node, wire.clone()));
                    sources.len() - 1
                }
            };
            let from = wires[index].0;
            function.wires.push(Wire {
                from,
                output: "out".into(),
                to: ids[&wire.to],
                input: wire.input.clone(),
            });
        }
        let mut results: Vec<(u32, String)> = Vec::new();
        for wire in &whole.wires {
            let source = (wire.from, wire.output.clone());
            if is_in(wire.from) && !is_in(wire.to) && !results.contains(&source) {
                results.push(source);
            }
        }
        if results.is_empty() {
            // Nothing uses them yet. The last one gives the result then.
            let ends = whole.nodes.iter().filter(|node| {
                is_in(node.id) && whole.wires.iter().all(|wire| wire.from != node.id)
            });
            let ends = ends.filter_map(|node| {
                let output = node.outputs().next()?;
                Some((node.id, output.0.id.to_string()))
            });
            results.extend(ends.take(1));
        }
        if results.is_empty() || results.len() > OUTPUTS.len() {
            return Err(format!(
                "A function has one to {} results, but these nodes have {}.",
                OUTPUTS.len(),
                results.len()
            ));
        }
        for (index, (from, output)) in results.iter().enumerate() {
            let y = top + 80.0 * index as f32;
            let node = function.add(Kind::FunctionOutput, [right + 60.0, y])?;
            let mut pins = whole.node(*from).into_iter().flat_map(Node::outputs);
            let name = pins.find(|(pin, _)| pin.id == *output);
            let name = name.map_or("", |(_, name)| name);
            if results.len() > 1 && !name.is_empty() {
                function.set(node, "name", Value::Text(name.into()))?;
            }
            function.wires.push(Wire {
                from: ids[from],
                output: output.clone(),
                to: node,
                input: "input".into(),
            });
        }
        if let Some(node) = function.nodes.iter_mut().find(|n| n.kind == Kind::Material) {
            node.place = [right + 320.0, top];
        }
        let middle = [(left + right) / 2.0 - 80.0, top];
        let grid = middle.map(|x| (x / 8.0).round() * 8.0);
        let call = whole.add(Kind::MaterialFunction, grid)?;
        whole.set(call, "function", Value::Number(name as f32))?;
        for (index, (_, wire)) in wires.into_iter().enumerate() {
            whole.wires.push(Wire {
                to: call,
                input: INPUTS[index].into(),
                ..wire
            });
        }
        for wire in &mut whole.wires {
            let source = (wire.from, wire.output.clone());
            if !is_in(wire.to)
                && let Some(index) = results.iter().position(|known| *known == source)
            {
                (wire.from, wire.output) = (call, OUTPUTS[index].into());
            }
        }
        whole.remove(&inside);
        *self = whole;
        Ok((function, call))
    }

    /// The left and right ends of some nodes, and their top.
    fn sides(&self, nodes: &[u32]) -> (f32, f32, f32) {
        let around = crate::graph_ui::bounds(self, nodes);
        (around.left(), around.right(), around.top())
    }

    /// Puts the nodes of a function where a node uses it. Returns their ids.
    pub fn expand(&mut self, call: u32) -> Result<Vec<u32>, String> {
        let node = self.node(call).ok_or("That node is gone.")?.clone();
        let id = node.get("function").number() as u32;
        let function = self.linked.functions.get(&id).cloned();
        let function = function.ok_or("This node has no function.")?;
        let mut next = self.clone();
        let mut part = (*function).clone();
        let gone = part.nodes.iter();
        let gone = gone.filter(|node| node.kind == Kind::FunctionOutput);
        let gone: Vec<u32> = gone.map(|node| node.id).collect();
        let mut given = HashMap::new();
        for wire in &part.wires {
            if let Some(node) = part.node(wire.to)
                && node.kind == Kind::FunctionOutput
                && let Some(pin) = OUTPUTS.get(pin_number(node))
            {
                given.insert(*pin, (wire.from, wire.output.clone()));
            }
        }
        part.remove(&gone);
        // Their places are free again at the end, so they need none of their own.
        for node in &mut part.nodes {
            if node.kind == Kind::FunctionInput {
                *node = Node::new(node.id, Kind::Reroute, node.place);
            }
        }
        for wire in &mut part.wires {
            if wire.input == "preview" && function.node(wire.to).is_some_and(is_input) {
                wire.input = "input".into();
            }
        }
        // A parameter that is there already stays one, so that instances change both.
        let known: Vec<(u32, u32)> = part
            .nodes
            .iter()
            .filter_map(|node| {
                let is_free = |graph: &Self, id| graph.wires.iter().all(|wire| wire.to != id);
                let mut own = next.nodes.iter();
                let own = own.find(|own| {
                    node.kind.is_parameter()
                        && (own.kind, own.title(), &own.settings)
                            == (node.kind, node.title(), &node.settings)
                })?;
                (is_free(&part, node.id) && is_free(&next, own.id)).then_some((node.id, own.id))
            })
            .collect();
        let mut ids = next.paste_all(&part, [0.0; 2]);
        for (inside, own) in known {
            if let Some(copy) = ids.insert(inside, own) {
                for wire in next.wires.iter_mut().filter(|wire| wire.from == copy) {
                    wire.from = own;
                }
                next.remove(&[copy]);
            }
        }
        let mut added: Vec<u32> = ids.values().copied().collect();
        added.retain(|id| self.node(*id).is_none());
        for wire in next.wires.iter_mut().filter(|wire| wire.from == call) {
            if let Some((from, output)) = given.get(wire.output.as_str())
                && let Some(from) = ids.get(from)
            {
                (wire.from, wire.output) = (*from, output.clone());
            }
        }
        let mut inputs: Vec<&Node> = function.nodes.iter().filter(|n| is_input(n)).collect();
        // What an input is without a connection can come from another one, which has to be first.
        while !inputs.is_empty() {
            let is_first = |node: &&Node| {
                let before = next.before(ids[&node.id]);
                let mut others = inputs.iter().filter(|other| other.id != node.id);
                others.all(|other| !before.contains(&ids[&other.id]))
            };
            let first = inputs.iter().position(is_first).unwrap_or(0);
            let node = inputs.remove(first);
            let checked = next.check();
            let own = ids[&node.id];
            let pin = INPUTS.get(pin_number(node)).copied().unwrap_or_default();
            let wire = next.wire_to(call, pin).cloned();
            let wire = wire.or_else(|| next.wire_to(own, "input").cloned());
            let (from, output) = match wire {
                Some(wire) => {
                    let has = checked.width(wire.from, &wire.output);
                    let wanted = node.choice("type") as u8 + 1;
                    next.convert((wire.from, wire.output), has, wanted, &mut added)?
                }
                None => {
                    // What it is without a connection.
                    let values = ["x", "y", "z", "w"].map(|id| node.get(id));
                    let [x, y, z, _] = values.clone().map(|value| value.number());
                    let (kind, settings) = match node.choice("type") {
                        0 => (Kind::Constant, vec![("value", values[0].clone())]),
                        1 => (
                            Kind::Constant2Vector,
                            vec![("x", values[0].clone()), ("y", values[1].clone())],
                        ),
                        2 => (
                            Kind::Constant3Vector,
                            vec![("value", Value::Color([x, y, z]))],
                        ),
                        _ => (
                            Kind::Constant4Vector,
                            vec![
                                ("value", Value::Color([x, y, z])),
                                ("alpha", values[3].clone()),
                            ],
                        ),
                    };
                    let made = next.add(kind, [0.0; 2])?;
                    for (id, value) in settings {
                        next.set(made, id, value)?;
                    }
                    added.push(made);
                    (made, "out".into())
                }
            };
            for wire in next.wires.iter_mut().filter(|wire| wire.from == own) {
                (wire.from, wire.output) = (from, output.clone());
            }
            next.remove(&[own]);
            added.retain(|id| *id != own);
        }
        next.remove(&[call]);
        next.tidy(&added, node.place);
        *self = next;
        added.sort_unstable();
        Ok(added)
    }

    /// All nodes that lead to this one.
    fn before(&self, node: u32) -> HashSet<u32> {
        let mut found = HashSet::new();
        let mut waiting = vec![node];
        while let Some(node) = waiting.pop() {
            for wire in self.wires.iter().filter(|wire| wire.to == node) {
                if found.insert(wire.from) {
                    waiting.push(wire.from);
                }
            }
        }
        found
    }

    /// Adds the nodes that do what a Function Input does with a value of another length.
    fn convert(
        &mut self,
        source: (u32, String),
        has: u8,
        wanted: u8,
        added: &mut Vec<u32>,
    ) -> Result<(u32, String), String> {
        let mut made = |graph: &mut Self, kind| {
            let id = graph.add(kind, [0.0; 2])?;
            added.push(id);
            Ok::<_, String>(id)
        };
        match (has, wanted) {
            (1, 2..) => {
                let mut last = source.clone();
                for _ in 1..wanted {
                    let both = made(self, Kind::Append)?;
                    self.connect(last.0, &last.1, both, "a")?;
                    self.connect(source.0, &source.1, both, "b")?;
                    last = (both, "out".into());
                }
                Ok(last)
            }
            (4, 3) => {
                let mask = made(self, Kind::ComponentMask)?;
                for (part, is_on) in [("r", true), ("g", true), ("b", true), ("a", false)] {
                    self.set(mask, part, Value::Flag(is_on))?;
                }
                self.connect(source.0, &source.1, mask, "input")?;
                Ok((mask, "out".into()))
            }
            (3, 4) => {
                let one = made(self, Kind::Constant)?;
                self.set(one, "value", Value::Number(1.0))?;
                let both = made(self, Kind::Append)?;
                self.connect(source.0, &source.1, both, "a")?;
                self.connect(one, "out", both, "b")?;
                Ok((both, "out".into()))
            }
            _ => Ok(source),
        }
    }

    /// Lays out nodes from left to right, each before those that it leads to.
    fn tidy(&mut self, nodes: &[u32], [right, top]: [f32; 2]) {
        let mut steps: HashMap<u32, usize> = nodes.iter().map(|id| (*id, 0)).collect();
        // More rounds than nodes would only be needed in a loop.
        for _ in 0..nodes.len() {
            let mut changed = false;
            for wire in &self.wires {
                if let (Some(&from), Some(&to)) = (steps.get(&wire.from), steps.get(&wire.to))
                    && from < to + 1
                {
                    steps.insert(wire.from, to + 1);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut heights: HashMap<usize, f32> = HashMap::new();
        for id in nodes {
            let Some(node) = self.nodes.iter_mut().find(|node| node.id == *id) else {
                continue;
            };
            let y = heights.entry(steps[id]).or_insert(top);
            node.place = [right - 220.0 * steps[id] as f32, *y];
            *y += crate::graph_ui::size_of(node).y + 16.0;
        }
    }
}

impl Document {
    /// Gives a graph the functions of this document that it uses.
    pub fn link(&self, graph: &mut Graph) {
        graph.link(&|id| match self.material(id) {
            Some(material) => match &material.source {
                Source::Nodes { graph, .. } => Some((material.name.as_str(), graph)),
                Source::Instance { .. } => None,
            },
            None => None,
        });
    }

    /// The same for all materials, after something has changed.
    pub fn link_functions(&mut self) {
        let fresh = |graph: &Graph| {
            let mut next = graph.clone();
            self.link(&mut next);
            (next != *graph).then_some(next)
        };
        let mut changed = Vec::new();
        for (index, material) in self.materials.iter().enumerate() {
            let Source::Nodes { graph, draft } = &material.source else {
                continue;
            };
            let next = graph.needs_link().then(|| fresh(graph)).flatten();
            let waiting = draft.as_ref().filter(|draft| draft.needs_link());
            let waiting = waiting.and_then(fresh);
            if next.is_some() || waiting.is_some() {
                changed.push((index, next, waiting));
            }
        }
        for (index, next, waiting) in changed {
            let material = Arc::make_mut(&mut self.materials[index]);
            if let Source::Nodes { graph, draft } = &mut material.source {
                if let Some(next) = next {
                    *graph = next;
                }
                if waiting.is_some() {
                    *draft = waiting;
                }
            }
        }
    }

    /// The materials that use a function in their own nodes.
    pub fn callers(&self, function: u32) -> impl Iterator<Item = &Arc<MaterialAsset>> {
        self.materials.iter().filter(move |material| {
            let Source::Nodes { graph, draft } = &material.source else {
                return false;
            };
            let mut graphs = std::iter::once(graph).chain(draft);
            graphs.any(|graph| graph.called().any(|id| id == function))
        })
    }

    /// The functions that a material could use, by name. Those that use it themselves are left out.
    pub fn functions_for(&self, material: u32) -> Vec<(u32, &str)> {
        let functions = self.materials.iter().filter(|known| {
            let Source::Nodes { graph, .. } = &known.source else {
                return false;
            };
            let uses = graph.linked.functions.contains_key(&material);
            known.id != material && graph.is_function() && !uses
        });
        let mut found: Vec<_> = functions
            .map(|known| (known.id, known.name.as_str()))
            .collect();
        found.sort_by_key(|(_, name)| name.to_lowercase());
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material_graph::Pin;

    /// A function that doubles its input and adds 0.25, with a parameter for that.
    fn doubled() -> Graph {
        let mut graph = Graph::new_function();
        let find = |graph: &Graph, kind| graph.nodes.iter().find(|n| n.kind == kind).unwrap().id;
        let (input, output) = (
            find(&graph, Kind::FunctionInput),
            find(&graph, Kind::FunctionOutput),
        );
        let one = Value::Text("Scalar".into());
        graph.set(input, "type", one).unwrap();
        let add = graph.add(Kind::Add, [0.0; 2]).unwrap();
        let more = graph.add(Kind::ScalarParameter, [0.0; 2]).unwrap();
        graph.set(more, "name", Value::Text("More".into())).unwrap();
        graph.set(more, "value", Value::Number(0.25)).unwrap();
        let twice = graph.add(Kind::Add, [0.0; 2]).unwrap();
        for input_pin in ["a", "b"] {
            graph.connect(input, "out", twice, input_pin).unwrap();
        }
        graph.connect(twice, "out", add, "a").unwrap();
        graph.connect(more, "out", add, "b").unwrap();
        graph.connect(add, "out", output, "input").unwrap();
        graph
    }

    fn link(graph: &mut Graph, functions: &[(u32, Graph)]) {
        graph.link(&|id| {
            let (_, graph) = functions.iter().find(|(known, _)| *known == id)?;
            Some(("Doubled", graph))
        });
    }

    fn call(graph: &mut Graph, id: u32, functions: &[(u32, Graph)]) -> u32 {
        let node = graph.add(Kind::MaterialFunction, [0.0; 2]).unwrap();
        graph
            .set(node, "function", Value::Number(id as f32))
            .unwrap();
        link(graph, functions);
        node
    }

    /// The result of a graph for its roughness, as the processor works it out.
    fn roughness(graph: &Graph) -> f32 {
        let mut graph = graph.real().clone();
        let wire = graph.wire_to(1, "roughness").unwrap().clone();
        graph
            .connect(wire.from, &wire.output, 1, "displacement")
            .unwrap();
        crate::material_values::first_value(&graph)
    }

    #[test]
    fn a_function_works_like_its_nodes() {
        let functions = [(7, doubled())];
        let mut graph = Graph::default();
        let value = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        graph.set(value, "value", Value::Number(0.1)).unwrap();
        let first = call(&mut graph, 7, &functions);
        let second = call(&mut graph, 7, &functions);
        graph.connect(value, "out", first, "in1").unwrap();
        graph.connect(first, "out1", second, "in1").unwrap();
        graph.connect(second, "out1", 1, "roughness").unwrap();
        assert!(graph.connect(value, "out", first, "in2").is_err());
        assert!(graph.connect(first, "out2", 1, "metallic").is_err());
        link(&mut graph, &functions);
        let compiled = graph.compile(None);
        assert!(compiled.problems.is_empty(), "{:?}", compiled.problems);
        assert!((roughness(&graph) - 1.15).abs() < 1e-5);
        // Used twice, a parameter is still one.
        let names: Vec<_> = graph.parameters().iter().map(|node| node.title()).collect();
        assert_eq!(names, ["More"]);
        // Each of them, and the whole, can be seen on its own.
        assert!(!graph.compile(Some(first)).code.is_empty());
        assert_eq!(graph.check().width(first, "out1"), 1);
        assert!(graph.unused().is_empty());
        // Nodes that were moved in the function change nothing.
        let mut moved = doubled();
        moved.place(&[(2, [500.0, 5.0])]);
        let mut other = graph.clone();
        link(&mut other, &[(7, moved)]);
        assert!(graph.differs_only_in_layout(&other));
        let mut changed = doubled();
        let more = changed.parameters()[0].id;
        changed.set(more, "value", Value::Number(0.5)).unwrap();
        link(&mut other, &[(7, changed)]);
        assert!(!graph.differs_only_in_layout(&other) && !graph.looks_like(&other));
    }

    #[test]
    fn a_function_cannot_use_itself() {
        let mut function = doubled();
        let inner = function.add(Kind::MaterialFunction, [0.0; 2]).unwrap();
        function.set(inner, "function", Value::Number(7.0)).unwrap();
        let output = function.nodes.iter();
        let output = output.clone().find(|n| n.kind == Kind::FunctionOutput);
        let output = output.unwrap().id;
        function.disconnect(output, "input");
        function.wires.push(Wire {
            from: inner,
            output: "out1".into(),
            to: output,
            input: "input".into(),
        });
        let functions = [(7, function)];
        let mut graph = Graph::default();
        let node = call(&mut graph, 7, &functions);
        graph.connect(node, "out1", 1, "roughness").unwrap();
        let problems = graph.compile(None).problems;
        assert!(problems[0].text.contains("itself"), "{problems:?}");
        assert_eq!(problems[0].node, node);
        // Without a function, there is nothing to connect.
        let empty = call(&mut graph, 9, &functions);
        assert!(graph.connect(empty, "out1", 1, "roughness").is_err());
    }

    #[test]
    fn named_reroutes_lead_on() {
        let mut graph = Graph::default();
        let value = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        graph.set(value, "value", Value::Number(0.3)).unwrap();
        let named = graph.add(Kind::NamedReroute, [0.0; 2]).unwrap();
        graph.connect(value, "out", named, "input").unwrap();
        graph.set(named, "name", Value::Text("Wet".into())).unwrap();
        let used = graph.add(Kind::NamedRerouteUsage, [0.0; 2]).unwrap();
        assert!(!graph.check().problems.is_empty());
        graph.set(used, "name", Value::Text("Wet".into())).unwrap();
        graph.connect(used, "out", 1, "roughness").unwrap();
        // Another name takes along where it is used.
        graph.rename(named, "Rain").unwrap();
        assert_eq!(graph.node(used).unwrap().title(), "Rain");
        link(&mut graph, &[]);
        assert!(graph.compile(None).problems.is_empty());
        assert!((roughness(&graph) - 0.3).abs() < 1e-6);
        assert!(graph.unused().is_empty());
        // Copies lead to the copy.
        let copies = graph.paste(&graph.part(&[value, named, used]), [0.0; 2]);
        let titles = copies.iter().map(|id| graph.node(*id).unwrap().title());
        let titles: Vec<_> = titles.filter(|title| title.starts_with("Rain")).collect();
        assert_eq!(titles, ["Rain 2", "Rain 2"]);
    }

    #[test]
    fn nodes_become_a_function_and_back() {
        let mut graph = Graph::default();
        let add = |graph: &mut Graph, kind| graph.add(kind, [0.0; 2]).unwrap();
        let value = add(&mut graph, Kind::Constant);
        graph.set(value, "value", Value::Number(0.2)).unwrap();
        let twice = add(&mut graph, Kind::Add);
        let less = add(&mut graph, Kind::OneMinus);
        for input in ["a", "b"] {
            graph.connect(value, "out", twice, input).unwrap();
        }
        graph.connect(twice, "out", less, "input").unwrap();
        graph.connect(less, "out", 1, "roughness").unwrap();
        graph.connect(twice, "out", 1, "metallic").unwrap();
        link(&mut graph, &[]);
        assert!((roughness(&graph) - 0.6).abs() < 1e-6);
        let (function, node) = graph.collapse(&[twice, less], 7).unwrap();
        let functions = [(7, function)];
        link(&mut graph, &functions);
        let signature = graph.node(node).unwrap().call.clone().unwrap();
        assert_eq!((signature.inputs.len(), signature.outputs.len()), (1, 2));
        let compiled = graph.compile(None);
        assert!(compiled.problems.is_empty(), "{:?}", compiled.problems);
        assert_eq!(graph.nodes.len(), 3);
        assert!((roughness(&graph) - 0.6).abs() < 1e-6);
        let added = graph.expand(node).unwrap();
        link(&mut graph, &functions);
        assert_eq!((added.len(), graph.nodes.len()), (2, 4));
        assert!(graph.compile(None).problems.is_empty());
        assert!((roughness(&graph) - 0.6).abs() < 1e-6);
        assert!(graph.collapse(&[1], 8).is_err());
        let pin = Pin::output(value, "out");
        assert_eq!(graph.wires.iter().filter(|wire| pin.has(wire)).count(), 2);
    }

    /// The one node of a kind.
    fn only(graph: &Graph, kind: Kind) -> u32 {
        let mut nodes = graph.nodes.iter().filter(|node| node.kind == kind);
        let node = nodes.next().unwrap().id;
        assert!(nodes.next().is_none());
        node
    }

    #[test]
    fn an_expanded_function_gives_the_same() {
        // In a function that has nearly all the inputs it can have.
        let mut graph = Graph::new_function();
        for _ in 1..INPUTS.len() {
            graph.add(Kind::FunctionInput, [0.0; 2]).unwrap();
        }
        assert!(graph.add(Kind::FunctionInput, [0.0; 2]).is_err());
        // One value becomes three, of which one is taken, and the alpha of a color is 1.
        for (kind, part) in [("Vector3", "g"), ("Vector4", "a")] {
            let mut function = Graph::new_function();
            let (input, output) = (
                only(&function, Kind::FunctionInput),
                only(&function, Kind::FunctionOutput),
            );
            let text = Value::Text(kind.into());
            function.set(input, "type", text).unwrap();
            let mask = function.add(Kind::ComponentMask, [0.0; 2]).unwrap();
            for name in ["r", "g", "b", "a"] {
                let is_on = Value::Flag(name == part);
                function.set(mask, name, is_on).unwrap();
            }
            function.connect(input, "out", mask, "input").unwrap();
            function.connect(mask, "out", output, "input").unwrap();
            let functions = [(7, function)];
            let source = match part {
                "g" => Kind::Constant,
                _ => Kind::Constant3Vector,
            };
            let value = graph.add(source, [0.0; 2]).unwrap();
            let node = call(&mut graph, 7, &functions);
            graph.connect(value, "out", node, "in1").unwrap();
            graph.connect(node, "out1", 1, "roughness").unwrap();
            link(&mut graph, &functions);
            let before = roughness(&graph);
            graph.expand(node).unwrap();
            link(&mut graph, &functions);
            let problems = graph.compile(None).problems;
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(roughness(&graph), before, "{kind}");
        }
    }

    #[test]
    fn an_input_can_lead_to_another() {
        for is_connected in [false, true] {
            let mut function = Graph::new_function();
            let second = only(&function, Kind::FunctionInput);
            let first = function.add(Kind::FunctionInput, [0.0; 2]).unwrap();
            for input in [first, second] {
                let text = Value::Text("Vector3".into());
                function.set(input, "type", text).unwrap();
            }
            function.set(first, "x", Value::Number(0.5)).unwrap();
            let between = function.add(Kind::Saturate, [0.0; 2]).unwrap();
            function.connect(first, "out", between, "input").unwrap();
            function.connect(between, "out", second, "preview").unwrap();
            let functions = [(7, function)];
            let mut graph = Graph::default();
            let color = graph.add(Kind::Constant3Vector, [0.0; 2]).unwrap();
            let node = call(&mut graph, 7, &functions);
            if is_connected {
                graph.connect(color, "out", node, "in2").unwrap();
            }
            let part = graph.add(Kind::ComponentMask, [0.0; 2]).unwrap();
            for name in ["r", "g", "b", "a"] {
                graph.set(part, name, Value::Flag(name == "r")).unwrap();
            }
            graph.connect(node, "out1", part, "input").unwrap();
            graph.connect(part, "out", 1, "roughness").unwrap();
            link(&mut graph, &functions);
            let before = roughness(&graph);
            graph.expand(node).unwrap();
            link(&mut graph, &functions);
            assert!(graph.nodes.iter().all(|node| node.kind != Kind::Append));
            assert_eq!(roughness(&graph), before);
        }
    }

    #[test]
    fn expanding_twice_keeps_one_parameter() {
        let functions = [(7, doubled())];
        let mut graph = Graph::default();
        let first = call(&mut graph, 7, &functions);
        let second = call(&mut graph, 7, &functions);
        graph.connect(first, "out1", second, "in1").unwrap();
        graph.connect(second, "out1", 1, "roughness").unwrap();
        link(&mut graph, &functions);
        let before = roughness(&graph);
        for node in [first, second] {
            graph.expand(node).unwrap();
            link(&mut graph, &functions);
        }
        assert_eq!(
            graph
                .node(only(&graph, Kind::ScalarParameter))
                .unwrap()
                .title(),
            "More"
        );
        assert_eq!(roughness(&graph), before);
    }

    #[test]
    fn places_are_on_the_node() {
        let mut graph = Graph::new_function();
        let first = only(&graph, Kind::FunctionInput);
        let second = graph.add(Kind::FunctionInput, [0.0; 2]).unwrap();
        let place = |graph: &Graph, id| graph.node(id).unwrap().get("number").number();
        graph.set(second, "number", Value::Number(1.2)).unwrap();
        assert_eq!((place(&graph, first), place(&graph, second)), (2.0, 1.0));
        graph.set(second, "number", Value::Number(99.0)).unwrap();
        assert_eq!(place(&graph, second), 8.0);
    }

    #[test]
    fn a_node_more_changes_nothing() {
        let functions = [(7, doubled())];
        let mut graph = Graph::default();
        let node = call(&mut graph, 7, &functions);
        graph.connect(node, "out1", 1, "roughness").unwrap();
        link(&mut graph, &functions);
        let mut other = graph.clone();
        other.add(Kind::Constant, [0.0; 2]).unwrap();
        link(&mut other, &functions);
        assert!(graph.looks_like(&other));
    }

    #[test]
    fn a_function_around_another_keeps_the_names_of_its_pins() {
        let mut inner = doubled();
        let input = only(&inner, Kind::FunctionInput);
        inner
            .set(input, "name", Value::Text("Amount".into()))
            .unwrap();
        let functions = [(7, inner)];
        let mut graph = Graph::default();
        let value = graph.add(Kind::Constant, [0.0; 2]).unwrap();
        let node = call(&mut graph, 7, &functions);
        graph.connect(value, "out", node, "in1").unwrap();
        graph.connect(node, "out1", 1, "roughness").unwrap();
        let (outer, _) = graph.collapse(&[node], 8).unwrap();
        let input = only(&outer, Kind::FunctionInput);
        assert_eq!(outer.node(input).unwrap().title(), "Amount");
    }

    #[test]
    fn a_change_waits_behind_every_result() {
        use crate::{
            editor::{Command, Editor},
            material_editor::{Act, Edit},
        };
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let id = editor.act_now(Act::New(vec![1])).unwrap().unwrap();
        let add = |kind, input: &str| Edit::Add {
            kind,
            place: [-300.0, 0.0],
            settings: Vec::new(),
            wire: Some(Pin::input(1, input)),
        };
        let mut act = |act| editor.act_now(act).unwrap();
        let inside = act(Act::Edit(id, add(Kind::ScalarParameter, "roughness"))).unwrap();
        let other = act(Act::Edit(id, add(Kind::Constant, "metallic"))).unwrap();
        // Named as the one in the function is going to be.
        let function = act(Act::Collapse(id, vec![inside, other])).unwrap();
        act(Act::Edit(id, add(Kind::ScalarParameter, "specular")));
        act(Act::Apply(id));
        let instance = act(Act::Instance(id, vec![])).unwrap();
        let value = Some(Value::Number(0.9));
        act(Act::SetValue(instance, "Value".into(), value));
        let graph = editor.document.material(function).unwrap().draft().unwrap();
        let (number, shared) = (
            only(graph, Kind::Constant),
            only(graph, Kind::ScalarParameter),
        );
        let change = Edit::Set(number, "value".into(), Value::Number(0.7));
        editor.act_now(Act::Edit(function, change)).unwrap();
        assert!(editor.document.material(function).unwrap().is_waiting());
        editor.act_now(Act::Discard(function)).unwrap();
        // The other parameter of that name keeps its value.
        let rename = Edit::Rename(shared, "Shine".into());
        editor.act_now(Act::Edit(function, rename)).unwrap();
        editor.act_now(Act::Apply(function)).unwrap();
        let parameters = editor.document.parameters(instance).into_iter();
        let values: Vec<_> = parameters
            .map(|known| (known.name.clone(), known.value.number()))
            .collect();
        let expected = ["Shine", "Value"].map(|name| (name.to_string(), 0.9));
        assert_eq!(values, expected);
    }

    #[test]
    fn functions_change_what_uses_them() {
        use crate::{
            editor::{Command, Editor},
            material_editor::{Act, Edit},
        };
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        let id = editor.act_now(Act::New(vec![1])).unwrap().unwrap();
        let add = |kind, input: &str| Edit::Add {
            kind,
            place: [-300.0, 0.0],
            settings: Vec::new(),
            wire: Some(Pin::input(1, input)),
        };
        let node = editor.act_now(Act::Edit(id, add(Kind::ScalarParameter, "roughness")));
        let node = node.unwrap().unwrap();
        editor.act_now(Act::Apply(id)).unwrap();
        let instance = editor.act_now(Act::Instance(id, vec![])).unwrap().unwrap();
        let value = Some(Value::Number(0.9));
        editor
            .act_now(Act::SetValue(instance, "Value".into(), value))
            .unwrap();
        let function = editor.act_now(Act::Collapse(id, vec![node]));
        let function = function.unwrap().unwrap();
        editor.act_now(Act::Apply(id)).unwrap();
        // The instance still has the parameter, which is in the function now.
        let values = |editor: &Editor| {
            let parameters = editor.document.parameters(instance).into_iter();
            parameters
                .map(|known| (known.name.clone(), known.value.number()))
                .collect::<Vec<_>>()
        };
        assert_eq!(values(&editor), [("Value".to_string(), 0.9)]);
        assert!(editor.act_now(Act::Delete(function)).is_err());
        assert!(editor.document.functions_for(function).is_empty());
        // With another name, it keeps its value.
        let graph = editor.document.material(function).unwrap().draft().unwrap();
        let inner = graph.parameters()[0].id;
        let rename = Edit::Rename(inner, "Shine".into());
        editor.act_now(Act::Edit(function, rename)).unwrap();
        editor.act_now(Act::Apply(function)).unwrap();
        assert_eq!(values(&editor), [("Shine".to_string(), 0.9)]);
        // What is saved doesn't hold the function twice, and knows it again.
        let text = serde_json::to_string(&editor.document.materials).unwrap();
        assert_eq!(text.matches("Shine").count(), 2);
        let before = editor.document.clone();
        let inner = Edit::Set(inner, "value".into(), Value::Number(0.1));
        editor.act_now(Act::Edit(function, inner)).unwrap();
        assert!(before.looks_like(&editor.document));
        editor.act_now(Act::Apply(function)).unwrap();
        assert!(!before.looks_like(&editor.document));
    }
}
