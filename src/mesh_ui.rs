//! How modelling looks: its bar and menu, the mesh over the scene, and its part of the inspector.

use egui::{
    Align, Align2, Color32, Event, Key, Layout, Mesh, PointerButton, Popup, Pos2, RawInput, Rect,
    Response, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
};
use glam::Vec3;

use crate::{
    editor::{Command, Editor},
    editor_ui::{COMMAND, SHIFT, count, label_at, warning_at},
    mesh_edit::{Element, Kind, MeshCommand, Shaper},
    solid::{Edge, SMOOTH},
    widgets::*,
};

/// The edges of a mesh, light enough to be seen on dark objects, with a dark line around them for
/// light ones.
const WIRE: Color32 = Color32::from_rgb(205, 208, 212);
const AROUND: Color32 = Color32::from_rgb(7, 9, 12);

const SHAPERS: [(Shaper, &str, &str); 3] = [
    (Shaper::Extrude, "Extrude", "E"),
    (Shaper::Inset, "Inset", "I"),
    (Shaper::Bevel, "Bevel", "B"),
];

fn keys_of(shaper: Shaper, key: &str) -> String {
    match shaper {
        Shaper::Extrude => format!("{SHIFT}{key}"),
        _ => key.into(),
    }
}

impl Editor {
    /// Tab starts and stops modelling, or says why it can't, while the mouse is over the scene.
    /// Everywhere else it goes to the next button, as in every program.
    pub fn take_tab(&mut self, context: &egui::Context, input: &mut RawInput) {
        let is_over = context
            .pointer_latest_pos()
            .is_some_and(|point| self.viewport.rect.contains(point));
        let is_free = context.memory(|memory| memory.focused().is_none());
        if !is_over
            || !is_free
            || self.show_start
            || self.flying
            || self.drag.is_some()
            || self.is_asking()
            || Popup::is_any_open(context)
            || !self.can_edit()
            || !self.is_scene_seen()
            || self.selected.is_empty()
        {
            return;
        }
        let is_tab = |event: &Event| matches!(event, Event::Key { key: Key::Tab, modifiers, .. } if modifiers.is_none());
        let pressed = (input.events.iter()).any(|event| {
            is_tab(event)
                && matches!(
                    event,
                    Event::Key {
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
        });
        input.events.retain(|event| !is_tab(event));
        if pressed {
            self.commands.push(Command::Mesh(MeshCommand::Toggle));
        }
    }

    /// The Mesh menu.
    pub fn mesh_menu(&mut self, ui: &mut Ui) {
        let editing = self.modelling().is_some();
        let possible = editing || self.can_model();
        if menu_item(ui, "Edit Mesh", "Tab", editing, possible) {
            self.commands.push(Command::Mesh(MeshCommand::Toggle));
        }
        menu_line(ui);
        let kind = self.modelling().map(|editing| editing.selection.kind);
        for (index, (choice, name)) in Kind::ALL.into_iter().enumerate() {
            let key = (index + 1).to_string();
            if menu_item(ui, name, &key, kind == Some(choice), editing) {
                let command = MeshCommand::Choose(choice);
                self.commands.push(Command::Mesh(command));
            }
        }
        let all = Command::Mesh(MeshCommand::SelectAll);
        self.item(ui, "Select All", &format!("{COMMAND}A"), editing, all);
        menu_line(ui);
        for (shaper, name, key) in SHAPERS {
            let command = Command::Mesh(MeshCommand::Start(shaper, None));
            self.item(ui, name, &keys_of(shaper, key), editing, command);
        }
        let cut = Command::Mesh(MeshCommand::ToggleCut);
        self.item(ui, "Cut Around", "C", editing, cut);
        menu_line(ui);
        self.smaller_tools(ui, editing);
    }

    fn smaller_tools(&mut self, ui: &mut Ui, enabled: bool) {
        for (name, key, command) in [
            ("Subdivide", "", MeshCommand::Subdivide),
            ("Subdivide Smooth", "", MeshCommand::SubdivideSmooth),
            ("Symmetrize X", "", MeshCommand::Symmetrize(0)),
            ("Symmetrize Y", "", MeshCommand::Symmetrize(1)),
            ("Symmetrize Z", "", MeshCommand::Symmetrize(2)),
            ("Bridge", "", MeshCommand::Bridge),
            ("Connect Points", "J", MeshCommand::Connect),
            ("Merge Points", "M", MeshCommand::Merge),
            ("Fill Hole", "", MeshCommand::Fill),
            ("Dissolve Edges", "", MeshCommand::Dissolve),
            ("Flip Faces", "", MeshCommand::Flip),
        ] {
            self.item(ui, name, key, enabled, Command::Mesh(command));
        }
    }

    /// Below the bar of the viewport, while an object is modelled.
    pub fn mesh_bar(&mut self, ui: &mut Ui) {
        let Some(editing) = self.modelling() else {
            return;
        };
        let (kind, cutting) = (editing.selection.kind, editing.cutting);
        let mut chosen = None;
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let names = Kind::ALL.map(|(_, name)| name);
            let index = Kind::ALL.iter().position(|(known, _)| *known == kind);
            if let Some(clicked) = choices(ui, &names, index) {
                chosen = Some(MeshCommand::Choose(Kind::ALL[clicked].0));
            }
            separator(ui);
            for (shaper, name, key) in SHAPERS {
                let hint = format!("{name}  {}", keys_of(shaper, key));
                if ui.button(name).on_hover_text(hint).clicked() {
                    chosen = Some(MeshCommand::Start(shaper, None));
                }
            }
            let color = if cutting { Color32::WHITE } else { TEXT };
            let cut = egui::RichText::new("Cut").color(color);
            let cut = ui.add(egui::Button::new(cut).selected(cutting));
            if cut.on_hover_text("Cut around the mesh  C").clicked() {
                chosen = Some(MeshCommand::ToggleCut);
            }
            // In a small window these are only in the Mesh menu.
            if ui.available_width() > 130.0 {
                Popup::menu(&drop_button(ui, "More")).show(|ui| self.smaller_tools(ui, true));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Done")
                    .on_hover_text("Stop editing the mesh  Tab")
                    .clicked()
                {
                    chosen = Some(MeshCommand::Toggle);
                }
            });
        });
        self.commands.extend(chosen.map(Command::Mesh));
    }

    /// Clicks and drags in the viewport that belong to a tool. Returns true if nothing else may
    /// use them.
    pub fn model_with_mouse(&mut self, ui: &Ui, response: &Response) -> bool {
        if self.modelling().is_none() {
            return false;
        }
        let (pointer, modifiers) = ui.input(|input| (input.pointer.clone(), input.modifiers));
        let snap = self.snapping != modifiers.command;
        if let Some(editing) = &mut self.editing
            && editing.ending_click
        {
            editing.ending_click = pointer.any_down();
            return true;
        }
        if self.is_following() {
            if let Some(point) = pointer.latest_pos() {
                self.follow_mouse(point, snap);
            }
            // At once, not when the button is let go: until then the mouse may move.
            if pointer.button_pressed(PointerButton::Primary) {
                self.end_step(true);
            } else if pointer.button_pressed(PointerButton::Secondary) {
                self.end_step(false);
            }
            if !self.is_following()
                && let Some(editing) = &mut self.editing
            {
                editing.ending_click = pointer.any_down();
            }
            return true;
        }
        let from = self.editing.as_ref().and_then(|editing| editing.box_from);
        if let Some(from) = from {
            if !pointer.primary_down() {
                if let Some(to) = pointer.latest_pos() {
                    self.select_in(Rect::from_two_pos(from, to), modifiers.shift);
                }
                self.set_box(None);
            }
            return true;
        }
        if response.drag_started_by(PointerButton::Primary)
            && !modifiers.alt
            && self.selects_with_box(modifiers.shift, pointer.press_origin())
        {
            self.set_box(pointer.press_origin());
            return true;
        }
        if response.clicked()
            && let Some(point) = pointer.interact_pos()
        {
            if self.modelling().is_some_and(|editing| editing.cutting) {
                if let Some((edge, place, _)) = self.cut_at(point, snap) {
                    self.commands
                        .push(Command::Mesh(MeshCommand::Cut(edge, place)));
                }
            } else if response.double_clicked()
                && let Some(Element::Edge(edge)) = self.element_at(point)
            {
                let command = MeshCommand::SelectLoop(edge);
                self.commands.push(Command::Mesh(command));
            } else {
                self.click_mesh(point, modifiers.shift || modifiers.command);
            }
        }
        false
    }

    fn set_box(&mut self, from: Option<Pos2>) {
        if let Some(editing) = &mut self.editing {
            editing.box_from = from;
        }
    }

    /// The points, edges and faces over the scene.
    pub fn paint_mesh(&self, ui: &Ui) {
        let (Some(editing), Some(mesh), Some(seen)) = (self.modelling(), self.mesh(), self.seen())
        else {
            return;
        };
        let painter = ui.painter_at(self.viewport.rect);
        let transform = self.mesh_transform();
        let places: Vec<Vec3> = (mesh.points.iter())
            .map(|&point| transform.transform_point3(point))
            .collect();
        let selection = &editing.selection;
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let snap = self.snapping != ui.input(|input| input.modifiers.command);
        let is_free = self.drag.is_none() && !self.is_following() && editing.box_from.is_none();
        let pointer = pointer.filter(|point| is_free && self.viewport.rect.contains(*point));
        // A handle would take the click.
        let on_mesh = pointer.filter(|&point| self.handle_at(point).is_none());
        let hovered = on_mesh
            .filter(|_| !editing.cutting)
            .and_then(|point| self.element_at(point));

        let mut fills = Mesh::default();
        let mut fill = |face: u32, color: Color32| {
            let corners = &mesh.faces[face as usize];
            let places: Option<Vec<Pos2>> = (corners.iter())
                .map(|&point| self.viewport.project(places[point as usize]))
                .collect();
            let Some(places) = places else { return };
            let first = fills.vertices.len() as u32;
            for place in places {
                fills.colored_vertex(place, color);
            }
            for triangle in mesh.triangles(corners) {
                let [a, b, c] = triangle.map(|corner| first + corner as u32);
                fills.add_triangle(a, b, c);
            }
        };
        for &face in &selection.faces {
            if seen.faces[face as usize] {
                fill(face, OUTLINE.gamma_multiply(0.32));
            }
        }
        if let Some(Element::Face(face)) = hovered {
            fill(face, Color32::WHITE.gamma_multiply(0.12));
        }
        painter.add(Shape::mesh(fills));

        let line = |[a, b]: [u32; 2]| {
            let [a, b] = [a, b].map(|point| places[point as usize]);
            self.viewport.line(a, b)
        };
        // The edges of selected faces are lit up too, so that they can be told apart.
        let links = mesh.links();
        let is_lit = |edge: &[u32; 2]| match selection.kind {
            Kind::Points => edge.iter().all(|point| selection.points.contains(point)),
            Kind::Edges => selection.edges.contains(edge),
            Kind::Faces => links.edges[edge]
                .iter()
                .any(|face| selection.faces.contains(face)),
        };
        // Selected ones last, so that nothing is drawn over them.
        let (lit, plain): (Vec<&Edge>, Vec<&Edge>) =
            seen.edges.iter().partition(|edge| is_lit(edge));
        let few = plain.len() < 1500;
        for ends in plain.iter().filter_map(|edge| line(**edge)) {
            if few {
                painter.line_segment(ends, Stroke::new(2.6, AROUND.gamma_multiply(0.45)));
            }
            let faint = if few { 0.75 } else { 0.35 };
            painter.line_segment(ends, Stroke::new(1.0, WIRE.gamma_multiply(faint)));
        }
        for ends in lit.iter().filter_map(|edge| line(**edge)) {
            painter.line_segment(ends, Stroke::new(3.8, AROUND));
            painter.line_segment(ends, Stroke::new(2.2, OUTLINE));
        }
        if let Some(Element::Edge(edge)) = hovered
            && let Some(ends) = line(edge)
        {
            painter.line_segment(ends, Stroke::new(2.6, Color32::WHITE));
        }
        if selection.kind == Kind::Points {
            for (index, &place) in places.iter().enumerate() {
                let point = index as u32;
                let (Some(place), true) = (self.viewport.project(place), seen.points[index]) else {
                    continue;
                };
                let (size, color) = match () {
                    () if hovered == Some(Element::Point(point)) => (8.0, Color32::WHITE),
                    () if selection.points.contains(&point) => (7.0, OUTLINE),
                    () => (5.0, WIRE),
                };
                let square = Rect::from_center_size(place, Vec2::splat(size));
                painter.rect_filled(square.expand(1.0), 1.0, AROUND);
                painter.rect_filled(square, 0.0, color);
            }
        }
        if editing.cutting
            && let Some(point) = pointer
            && let Some((_, _, places)) = self.cut_at(point, snap)
        {
            let ends = places.windows(2);
            for ends in ends.filter_map(|ends| self.viewport.line(ends[0], ends[1])) {
                painter.line_segment(ends, Stroke::new(3.8, AROUND));
                painter.line_segment(ends, Stroke::new(2.2, FOCUS));
            }
            if let [place] = places[..]
                && let Some(place) = self.viewport.project(place)
            {
                painter.circle_filled(place, 4.0, FOCUS);
            }
        }
        if let (Some(from), Some(to)) = (
            editing.box_from,
            ui.input(|input| input.pointer.latest_pos()),
        ) {
            let area = Rect::from_two_pos(from, to);
            let line = Stroke::new(1.0, FOCUS);
            painter.rect(
                area,
                0.0,
                FOCUS.gamma_multiply(0.12),
                line,
                StrokeKind::Inside,
            );
        }
        self.paint_hint(ui);
    }

    /// Why the last tool did nothing: under the buttons of the tools, in the middle, where it is
    /// seen. Drawn after everything else over the scene, so that nothing covers it.
    pub fn paint_mesh_warning(&self, ui: &Ui) {
        let Some(note) = self.modelling().and_then(|editing| editing.note) else {
            return;
        };
        let rect = self.viewport.rect;
        // Below the bar of a piloted camera, and clear of the axes.
        let down = if self.piloted().is_some() { 46.0 } else { 10.0 };
        let top = pos2(rect.center().x, rect.top() + down);
        warning_at(ui, top, (rect.width() - 180.0).max(160.0), note);
    }

    /// What the mouse does right now.
    fn paint_hint(&self, ui: &Ui) {
        let Some(editing) = self.modelling() else {
            return;
        };
        // The warning says what to select, which the hint may not agree with.
        if editing.note.is_some() {
            return;
        }
        let step = editing.step.as_ref().filter(|_| self.is_following());
        let part = match editing.selection.kind {
            Kind::Points => "a point",
            Kind::Edges => "an edge",
            Kind::Faces => "a face",
        };
        let hint = match step {
            Some(step) => {
                let (name, how) = match step.shaper {
                    Shaper::Extrude => ("Extrude", "Move the mouse"),
                    Shaper::Inset => ("Inset", "Move the mouse to the right"),
                    _ => ("Bevel", "Move the mouse to the right"),
                };
                format!(
                    "{name} {:.2} m. {how}, click to keep it, Esc to go back",
                    step.amount
                )
            }
            None if editing.cutting => "Click an edge to cut around the mesh, Esc to stop".into(),
            None if editing.selection.is_empty() && self.selects_with_box(false, None) => {
                format!("Click {part} to select it, or drag a box. Alt and drag to turn around")
            }
            None if editing.selection.is_empty() => {
                format!("Click {part} to select it, Shift and click to select more")
            }
            None => return,
        };
        // Above what path tracing says.
        let up = if self.path_samples.is_some() {
            34.0
        } else {
            8.0
        };
        let corner = self.viewport.rect.left_bottom();
        label_at(
            ui,
            pos2(corner.x + 8.0, corner.y - up),
            Align2::LEFT_BOTTOM,
            &hint,
        );
    }

    /// The part of the inspector for a mesh. Shown for every object that has one, or could.
    pub fn mesh_section(&mut self, ui: &mut Ui) {
        if !self.can_model() {
            return;
        }
        let Some(editing) = self.modelling() else {
            section(ui, "Mesh", |ui| {
                let hint = "Change its points, edges and faces  Tab";
                if ui.button("Edit Mesh").on_hover_text(hint).clicked() {
                    self.commands.push(Command::Mesh(MeshCommand::Toggle));
                }
            });
            return;
        };
        let Some(mesh) = self.mesh() else { return };
        let selection = &editing.selection;
        let (all, name) = match selection.kind {
            Kind::Points => (mesh.points.len(), "point"),
            Kind::Edges => (mesh.links().edges.len(), "edge"),
            Kind::Faces => (mesh.faces.len(), "face"),
        };
        let selected = format!("{} of {}", selection.len(), count(all, name));
        let mut smooth = mesh.smooth;
        section(ui, "Mesh", |ui| {
            property(ui, "Selected", false, |ui| {
                ui.label(selected);
            });
            number(ui, "Smooth", &mut smooth, SMOOTH, 0.0..=180.0, false);
        });
        if smooth != mesh.smooth {
            self.set_smooth(smooth);
            return;
        }
        let Some(step) = self.last_step().filter(|_| !self.is_following()) else {
            return;
        };
        let (mut amount, mut segments) = (step.amount, step.segments as f32);
        let limits = step.limits();
        let (title, name) = match step.shaper {
            Shaper::Extrude => ("Last Step: Extrude", "Distance"),
            Shaper::Inset => ("Last Step: Inset", "Width"),
            Shaper::Bevel => ("Last Step: Bevel", "Width"),
            Shaper::Cut => ("Last Step: Cut", "Place"),
        };
        // Finer than what is possible, for sizes that are used.
        let shown = match step.shaper {
            Shaper::Extrude => -5.0..=5.0,
            _ => *limits.start()..=limits.end().min(5.0),
        };
        let shaper = step.shaper;
        section(ui, title, |ui| {
            if shaper != Shaper::Cut || segments == 1.0 {
                let usual = amount;
                number(ui, name, &mut amount, usual, shown, false);
            }
            let (name, usual) = match shaper {
                Shaper::Bevel => ("Segments", segments),
                Shaper::Cut => ("Cuts", segments),
                _ => return,
            };
            number(ui, name, &mut segments, usual, 1.0..=12.0, false);
        });
        let segments = segments.round().max(1.0) as u32;
        let step = self.last_step().map(|step| (step.amount, step.segments));
        if step != Some((amount, segments)) {
            self.adjust_step(amount, segments);
        }
    }
}
