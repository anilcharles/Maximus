//! What is around the nodes of a material: its tab, its preview, the details and the palette. Also
//! how materials and images look in the inspector and in the assets.

use egui::{
    Align, Align2, CentralPanel, Color32, Context, Frame, Id, Layout, Margin, Modal, Panel, Popup,
    PopupCloseBehavior, Pos2, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    TextureId, Ui, Vec2, pos2, vec2,
};
use glam::UVec2;

use crate::{
    document::Object,
    editor::{Command, Editor},
    editor_ui::{COMMAND, IMAGE_FOLDER, MATERIAL_FOLDER, SHIFT, count, empty, label_at, tile},
    editor_windows::{dialog_frame, heading},
    file_assets::FileAct,
    file_ui::icon_of,
    graph_ui::{TINTS, addition_row, color_parts, group_color, is_found, kind_row, paint_color},
    icons,
    material_editor::{Act, Asset, Edit},
    material_graph::{
        Blend, Displacement, GROUPS, Graph, KINDS, Kind, MOST_IMAGES, Node, Shading, Value,
    },
    material_preview::{PREVIEW, ball},
    materials::Source,
    widgets::*,
};

const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};
/// The room for the names of values in the details.
const NAMES: f32 = 116.0;

/// A text that only counts once the keyboard goes somewhere else.
pub fn text_field(ui: &mut Ui, id: Id, known: &str, focus: bool) -> Option<String> {
    let mut text = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| known.into());
    let field = TextEdit::singleline(&mut text)
        .id(id)
        .margin(Margin::symmetric(7, 3))
        .desired_width(ui.available_width());
    let output = field.show(ui);
    if focus {
        output.response.request_focus();
        let mut state = output.state;
        let all = egui::text::CCursorRange::select_all(&output.galley);
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
    if output.response.lost_focus() {
        ui.data_mut(|data| data.remove::<String>(id));
        // Esc puts the old text back.
        let is_given_up = ui.input(|input| input.key_pressed(egui::Key::Escape));
        return (!is_given_up && text != known).then_some(text);
    }
    if output.response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    } else {
        ui.data_mut(|data| data.remove::<String>(id));
    }
    None
}

/// A number that can be dragged or typed.
fn number_value(ui: &mut Ui, value: &mut f32, limits: std::ops::RangeInclusive<f32>) {
    let field = egui::DragValue::new(value)
        .speed(0.01)
        .range(limits)
        .custom_formatter(|number, _| short_number(number));
    let width = ui.available_width();
    number_field(ui, None, width, field);
}

fn color_value(ui: &mut Ui, value: &mut [f32; 3]) {
    ui.spacing_mut().interact_size = vec2(ui.available_width(), 20.0);
    // Only showing a color already rounds it a little, which must not count as a change.
    let mut shown = *value;
    if ui.color_edit_button_rgb(&mut shown).changed() {
        *value = shown;
    }
}

/// The same, with a bar for red, green and blue below it.
fn color_and_parts(ui: &mut Ui, value: &mut [f32; 3]) {
    ui.vertical(|ui| {
        color_value(ui, value);
        ui.add_space(4.0);
        color_parts(ui, value);
    });
}

/// What a list to choose from offers.
struct Choice {
    id: u32,
    name: String,
    picture: Option<TextureId>,
}

/// A list with pictures that opens below or next to a button. Returns what was chosen.
fn pick(ui: &Ui, button: &Response, choices: &[Choice], chosen: Option<u32>) -> Option<u32> {
    let search_id = button.id.with("search");
    let popup = Popup::menu(button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let picked = popup.show(|ui| {
        ui.set_width(236.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut wanted: String = ui.data(|data| data.get_temp(search_id).unwrap_or_default());
        search(ui, &mut wanted, 236.0);
        ui.add_space(3.0);
        let low = wanted.to_lowercase();
        let mut picked = None;
        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            let mut found = choices.iter();
            let found: Vec<_> = found
                .by_ref()
                .filter(|choice| choice.name.to_lowercase().contains(&low))
                .collect();
            if found.is_empty() {
                ui.label(soft("Nothing has that name."));
            }
            for choice in found {
                let size = vec2(ui.available_width(), 34.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let fill = match chosen == Some(choice.id) {
                    true => SELECTED,
                    false if response.hovered() => HOVER,
                    false => Color32::TRANSPARENT,
                };
                ui.painter().rect_filled(rect, 3.0, fill);
                let middle = rect.left_center() + vec2(18.0, 0.0);
                let square = Rect::from_center_size(middle, Vec2::splat(28.0));
                ui.painter().rect_filled(square, 2.0, FIELD);
                if let Some(picture) = choice.picture {
                    (ui.painter()).image(picture, square, WHOLE, Color32::WHITE);
                }
                let place = rect.with_min_x(square.right() + 8.0);
                text_in(ui, place, Align::Min, &choice.name, font(13.0), TEXT);
                if response.clicked() {
                    picked = Some(choice.id);
                }
            }
        });
        ui.data_mut(|data| data.insert_temp(search_id, wanted));
        if picked.is_some() {
            ui.close();
        }
        picked
    });
    let picked = picked.and_then(|popup| popup.inner);
    if picked.is_some() || !Popup::is_id_open(ui.ctx(), Popup::default_response_id(button)) {
        ui.data_mut(|data| data.remove::<String>(search_id));
    }
    picked
}

impl Editor {
    /// The picture of an image, for buttons and nodes.
    pub fn picture_of(&mut self, ctx: &Context, image: u32) -> Option<TextureId> {
        let file = &self.document.image(image)?.file;
        let small = self.library.small_image(file)?;
        if let Some((known, texture)) = self.materials.pictures.get(&image)
            && std::sync::Arc::ptr_eq(known, small)
        {
            return Some(texture.id());
        }
        let small = small.clone();
        let size = small.size().min(256);
        let level = (small.size() / size).ilog2() as usize;
        let mut pixels = small.pixels(level);
        // Images can keep other numbers where they are transparent. Those should be seen, too.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let size = [size as usize; 2];
        let picture = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
        let options = egui::TextureOptions::LINEAR.with_mipmap_mode(None);
        let texture = ctx.load_texture(format!("image {image}"), picture, options);
        let id = texture.id();
        self.materials.pictures.insert(image, (small, texture));
        Some(id)
    }

    /// The tabs of the materials that are open.
    pub fn material_tabs(&mut self, ui: &mut Ui) {
        let shown = self.materials.shown;
        for id in self.materials.open.clone() {
            let Some(material) = self.document.material(id).cloned() else {
                continue;
            };
            let mark = if material.is_waiting() { " *" } else { "" };
            let name = format!("{}{mark}", material.name);
            let mut close = false;
            let is_shown = shown == Some(id);
            let tab = document_tab(ui, &name, is_shown, Some((icons::MATERIAL, &mut close)));
            if close || tab.middle_clicked() {
                self.act(Act::Close(id));
            } else if tab.clicked() {
                self.act(Act::Open(id));
            }
            if material.is_waiting() {
                tab.on_hover_text("Not applied to the scene yet");
            }
        }
    }

    /// Everything between the toolbar and the status bar while a material is open.
    pub fn material_workspace(&mut self, ui: &mut Ui) {
        let panel = |margin: Margin| Frame::new().fill(PANEL).outer_margin(margin);
        let none = Margin::ZERO;
        let editable = self.can_edit();
        Panel::left("material")
            .default_size(292.0)
            .size_range(250.0..=460.0)
            .show_separator_line(false)
            .frame(panel(Margin { right: 2, ..none }))
            .show(ui, |ui| {
                self.preview(ui);
                ui.add_enabled_ui(editable, |ui| self.details(ui));
            });
        Panel::right("palette")
            .default_size(208.0)
            .size_range(150.0..=400.0)
            .show_separator_line(false)
            .frame(panel(Margin { left: 2, ..none }))
            .show(ui, |ui| self.palette(ui));
        CentralPanel::no_frame().frame(panel(none)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.document_tabs(ui);
            self.graph_toolbar(ui);
            let room = ui.available_height() - self.messages_height();
            let size = vec2(ui.available_width(), room.max(40.0));
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            inside(ui, rect, |ui| self.graph_area(ui));
            self.graph_messages(ui);
        });
    }

    fn preview(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Preview"], 0);
        let side = ui.available_width();
        // In a small window, there is still room for the details below.
        let most = (ui.available_height() * 0.45).clamp(86.0, 240.0);
        let size = vec2(side, (side * 0.68).min(most));
        let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
        let square = Rect::from_center_size(rect.center(), Vec2::splat(rect.height() - 12.0));
        ui.painter().image(PREVIEW, square, WHOLE, Color32::WHITE);
        // Twice as large as it is shown, for smooth edges.
        let pixels = square.width() * ui.ctx().pixels_per_point() * 2.0;
        self.materials.previews.size = UVec2::splat(pixels.round() as u32);
        if response.dragged() {
            let moved = response.drag_delta() * 0.01;
            let [yaw, pitch] = &mut self.materials.turned;
            *yaw += moved.x;
            *pitch = (*pitch + moved.y).clamp(-1.5, 1.5);
        }
        response.on_hover_text("Drag to turn it");
        let shapes = [
            (icons::SPHERE, "On a ball"),
            (icons::CUBE, "On a cube"),
            (icons::PLANE, "On a plane"),
        ];
        let corner = rect.right_bottom() - vec2(33.0, 3.0 * 26.0 + 4.0);
        let buttons = Rect::from_min_size(corner, vec2(28.0, 3.0 * 26.0));
        inside(ui, buttons, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (index, (icon, hint)) in shapes.into_iter().enumerate() {
                let look = if self.materials.shape == index {
                    Look::Selected
                } else {
                    Look::Plain
                };
                if icon_button(ui, icon, hint, look, true).clicked() {
                    self.materials.shape = index;
                    // From the front, a cube would be a square.
                    self.materials.turned = if index == 1 { [0.6, 0.45] } else { [0.0; 2] };
                }
            }
        });
        let previewed = self.materials.previewed;
        let previewed = previewed.and_then(|id| self.shown_graph()?.1.node(id));
        if let Some(name) = previewed.map(Node::title) {
            let place = rect.left_top() + vec2(8.0, 8.0);
            label_at(ui, place, Align2::LEFT_TOP, &format!("Only {name}"));
            let button = Rect::from_min_size(rect.right_top() + vec2(-33.0, 6.0), vec2(28.0, 24.0));
            let hint = "Show the whole material again";
            let close = inside(ui, button, |ui| {
                icon_button(ui, icons::CLOSE, hint, Look::Plain, true)
            });
            if close.clicked() {
                self.materials.previewed = None;
            }
        }
    }

    fn details(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Details"], 0);
        let rename = std::mem::take(&mut self.materials.rename);
        let Some((id, graph)) = self.shown_graph() else {
            return;
        };
        let graph = graph.clone();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let nodes = &self.materials.nodes;
            let node = match nodes[..] {
                [] => None,
                [id] => graph.node(id).filter(|node| node.kind != Kind::Material),
                _ => return empty(ui, &format!("{} selected.", count(nodes.len(), "node"))),
            };
            match node {
                Some(node) => self.node_details(ui, &graph, node, rename),
                None => self.material_details(ui, id, &graph, rename),
            }
        });
    }

    /// What can be changed on the whole material.
    fn material_details(&mut self, ui: &mut Ui, id: u32, graph: &Graph, rename: bool) {
        let Some(material) = self.document.material(id).cloned() else {
            return;
        };
        bar(ui, 36.0, PANEL, 10.0, |ui| {
            let (square, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            icons::MATERIAL.paint(ui.painter(), square, TEXT);
            ui.add_space(5.0);
            let field = Id::unique(("material name", id));
            if let Some(name) = text_field(ui, field, &material.name, rename) {
                self.act(Act::Rename(id, name));
            }
        });
        let main = graph.main();
        let mut edits = Vec::new();
        let mut turn_on = false;
        if graph.is_function() {
            section(ui, "Material Function", |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(soft(
                    "Other materials can use this as a node. What is connected to the Material \
                     node here is only for trying it out.",
                ));
                wide_property(ui, "Description", NAMES, false, |ui| {
                    let field = Id::unique(("function about", id));
                    if let Some(about) = text_field(ui, field, &graph.about, false) {
                        edits.push(Edit::About(about));
                    }
                });
            });
        }
        section(ui, "Material", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            wide_property(ui, "Blend Mode", NAMES, false, |ui| {
                Popup::menu(&drop_button(ui, graph.blend.name())).show(|ui| {
                    for blend in Blend::ALL {
                        let on = blend == graph.blend;
                        if menu_item(ui, blend.name(), blend.about(), on, true) {
                            edits.push(Edit::Blend(blend, graph.clip));
                        }
                    }
                });
            });
            if graph.blend == Blend::Masked {
                let usual = Graph::default().clip;
                let mut clip = graph.clip;
                let reset = wide_property(ui, "Clip Value", NAMES, clip != usual, |ui| {
                    value_bar(ui, &mut clip, 0.0..=1.0, false, "", Some(usual));
                });
                if reset {
                    clip = usual;
                }
                if clip != graph.clip {
                    edits.push(Edit::Blend(Blend::Masked, clip));
                }
            }
            let mut two_sided = graph.two_sided;
            let hint = "Also seen from behind, such as a leaf, a curtain or a sheet of glass";
            let reset = wide_property(ui, "Two Sided", NAMES, two_sided, |ui| {
                check(ui, &mut two_sided, "").on_hover_text(hint);
            });
            if reset {
                two_sided = false;
            }
            if two_sided != graph.two_sided {
                edits.push(Edit::TwoSided(two_sided));
            }
            wide_property(ui, "Shading Model", NAMES, false, |ui| {
                Popup::menu(&drop_button(ui, graph.shading.name())).show(|ui| {
                    for shading in Shading::ALL {
                        let on = shading == graph.shading;
                        if menu_item(ui, shading.name(), shading.about(), on, true) {
                            edits.push(Edit::Shade(shading));
                        }
                    }
                });
            });
            let (mut translucent, mut subsurface) = (graph.translucent, graph.subsurface);
            if graph.shading == Shading::Foliage {
                let hint = "How much light shines through to the other side, as in a leaf";
                wide_property(ui, "Light Through", NAMES, false, |ui| {
                    value_bar(ui, &mut translucent, 0.01..=1.0, false, "", Some(0.4))
                        .on_hover_text(hint);
                });
            }
            if graph.shading == Shading::Subsurface {
                let hint = "How far light gets inside. Skin has about 4 mm";
                wide_property(ui, "Scatter Radius", NAMES, false, |ui| {
                    let limits = 0.1..=crate::subsurface::FURTHEST;
                    value_bar(ui, &mut subsurface, limits, false, " mm", Some(4.0))
                        .on_hover_text(hint);
                });
                let is_off = !self.settings.has("subsurface");
                if is_off {
                    ui.label(soft(
                        "Realtime doesn't show this yet, because Subsurface scattering is off.",
                    ));
                    turn_on = ui.button("Turn On in Render").clicked();
                }
            }
            if (translucent, subsurface) != (graph.translucent, graph.subsurface) {
                edits.push(Edit::Inside(translucent, subsurface));
            }
        });
        if turn_on {
            self.settings.switch("subsurface", true);
        }
        section(ui, "When Nothing Is Connected", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for setting in main.kind.info().settings {
                if graph.why_idle(setting.id).is_some() {
                    continue;
                }
                edits.extend(node_value(ui, graph, main, setting.id, setting.name));
            }
        });
        section(ui, "Displacement", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if graph.wire_to(main.id, "displacement").is_none() {
                let text = "Connect a height, such as R of a height image or Noise, to \
                            Displacement. White comes out of the surface, and black goes in. Objects that \
                            play animations from their file stay smooth.";
                ui.label(soft(text));
                return;
            }
            edits.extend(displacement_values(ui, graph.displacement));
        });
        for edit in edits {
            self.edit_nodes(edit);
        }
        section(ui, "Parameters", |ui| {
            let parameters = graph.parameters();
            let owners = graph.flat().owners;
            if parameters.is_empty() {
                let text = "None yet. A parameter is a value that Material Instances can change.";
                ui.label(soft(text));
            }
            for node in parameters {
                let row = Row {
                    icon: None,
                    text: &node.title(),
                    right: "",
                    selected: false,
                    dim: false,
                    indent: 0.0,
                };
                if row.show(ui, 22.0, 0.0).clicked() {
                    // One in a function leads to the node that uses that.
                    self.go_to_node(owners.get(&node.id).copied().unwrap_or(node.id));
                }
            }
        });
        section(ui, "Used By", |ui| {
            let users = self.document.users(id);
            ui.label(soft(count(users, "object")));
            self.followers(ui, id);
        });
    }

    /// The instances of a material, and the materials that use it as a function. A click goes there.
    fn followers(&mut self, ui: &mut Ui, id: u32) {
        let instances = self.document.instances(id).map(|known| (known, "instance"));
        let callers = self.document.callers(id).map(|known| (known, "as a node"));
        let all: Vec<_> = instances
            .chain(callers)
            .map(|(known, how)| (known.id, known.name.clone(), how))
            .collect();
        for (id, name, how) in all {
            let row = Row {
                icon: None,
                text: &name,
                right: how,
                selected: false,
                dim: false,
                indent: 0.0,
            };
            if row.show(ui, 22.0, 0.0).clicked() {
                self.act(Act::Open(id));
            }
        }
    }

    fn node_details(&mut self, ui: &mut Ui, graph: &Graph, node: &Node, rename: bool) {
        let info = node.kind.info();
        Frame::new()
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                let size = vec2(ui.available_width(), 18.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let middle = rect.left_center() + vec2(5.0, 0.0);
                let dot = Rect::from_center_size(middle, Vec2::splat(9.0));
                (ui.painter()).rect_filled(dot, 2.0, group_color(info.group));
                let place = rect.with_min_x(rect.left() + 17.0);
                text_in(ui, place, Align::Min, info.name, bold(13.0), BRIGHT);
                ui.add_space(5.0);
                ui.label(soft(info.about));
            });
        let mut edits = Vec::new();
        let mut focus = rename;
        let names_itself = node.kind.names_itself();
        section(ui, "Node", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if !names_itself {
                let focus = std::mem::take(&mut focus);
                let is_named = !node.label.is_empty();
                let reset = wide_property(ui, "Name", NAMES, is_named, |ui| {
                    let field = Id::unique(("node name", node.id));
                    if let Some(name) = text_field(ui, field, &node.title(), focus) {
                        edits.push(Edit::Rename(node.id, name));
                    }
                });
                if reset {
                    edits.push(Edit::Rename(node.id, String::new()));
                }
            }
            if !matches!(node.kind, Kind::Comment | Kind::Reroute) {
                let reset = wide_property(ui, "Note", NAMES, !node.note.is_empty(), |ui| {
                    let field = Id::unique(("node note", node.id));
                    if let Some(note) = text_field(ui, field, &node.note, false) {
                        edits.push(Edit::Note(node.id, note));
                    }
                });
                if reset {
                    edits.push(Edit::Note(node.id, String::new()));
                }
            }
        });
        if info.settings.is_empty() {
            for edit in edits {
                self.edit_nodes(edit);
            }
            return;
        }
        section(ui, "Values", |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for setting in info.settings {
                match (node.kind, setting.id) {
                    // Its corner changes these.
                    (Kind::Comment, "width" | "height") => {}
                    (Kind::Comment, "tint") => {
                        wide_property(ui, "Color", NAMES, false, |ui| {
                            let chosen = node.get("tint").number() as usize;
                            for (index, tint) in TINTS.into_iter().enumerate() {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                                let edge = if index == chosen { BRIGHT } else { GAP };
                                let stroke = Stroke::new(1.5, edge);
                                ui.painter()
                                    .rect(rect, 3.0, tint, stroke, StrokeKind::Inside);
                                if response.clicked() {
                                    let value = Value::Number(index as f32);
                                    edits.push(Edit::Set(node.id, "tint".into(), value));
                                }
                            }
                        });
                    }
                    (kind, "image") if kind.has_image() => {
                        edits.extend(self.image_details(ui, node));
                    }
                    (kind, id) if let Some(choices) = kind.choices(id) => {
                        wide_property(ui, setting.name, NAMES, false, |ui| {
                            let known = node.get(id);
                            Popup::menu(&drop_button(ui, known.text())).show(|ui| {
                                for choice in choices {
                                    let about = match *choice {
                                        "Color" => "pictures",
                                        "Linear" => "one value each",
                                        "Normal" => "bumps",
                                        _ => "",
                                    };
                                    let on = *choice == known.text();
                                    if menu_item(ui, choice, about, on, true) {
                                        let value = Value::Text((*choice).into());
                                        edits.push(Edit::Set(node.id, id.into(), value));
                                    }
                                }
                            });
                        });
                    }
                    (Kind::MaterialFunction, "function") => {
                        let chosen = node.get("function").number() as u32;
                        edits.extend(self.function_choice(ui, node.id, chosen));
                    }
                    (Kind::FunctionInput, "x" | "y" | "z" | "w")
                        if graph.wire_to(node.id, "preview").is_some()
                            || !node.has_part(setting.id) => {}
                    (Kind::NamedRerouteUsage, "name") => {
                        wide_property(ui, "Name", NAMES, false, |ui| {
                            let known = node.title();
                            Popup::menu(&wide_drop(ui, &known)).show(|ui| {
                                let named = graph.nodes.iter();
                                let named = named.filter(|n| n.kind == Kind::NamedReroute);
                                for name in named.map(Node::title) {
                                    if menu_item(ui, &name, "", name == known, true) {
                                        let value = Value::Text(name);
                                        edits.push(Edit::Set(node.id, "name".into(), value));
                                    }
                                }
                            });
                        });
                    }
                    (_, id @ ("name" | "group" | "text")) => {
                        let known = node.get(id);
                        let focus = std::mem::take(&mut focus);
                        wide_property(ui, setting.name, NAMES, false, |ui| {
                            let field = Id::unique(("setting", node.id, id));
                            if let Some(text) = text_field(ui, field, known.text(), focus) {
                                let value = Value::Text(text);
                                edits.push(Edit::Set(node.id, id.into(), value));
                            }
                        });
                    }
                    (Kind::ScalarParameter, "value") => {
                        let known = node.get("value").number();
                        let [least, most] = ["least", "most"].map(|id| node.get(id).number());
                        let mut value = known;
                        wide_property(ui, setting.name, NAMES, false, |ui| {
                            let limits = least..=most.max(least + 1e-3);
                            value_bar(ui, &mut value, limits, false, "", None);
                        });
                        if value != known {
                            edits.push(Edit::Set(node.id, "value".into(), Value::Number(value)));
                        }
                    }
                    (_, id) => edits.extend(node_value(ui, graph, node, id, setting.name)),
                }
            }
        });
        if node.kind.as_parameter().is_some() {
            Frame::new()
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    let button = ui.button("Convert to Parameter");
                    let hint = "Gives it a name, so that instances can change it";
                    if button.on_hover_text(hint).clicked() {
                        edits.push(Edit::MakeParameter(node.id));
                    }
                });
        }
        for edit in edits {
            self.edit_nodes(edit);
        }
    }

    /// Which function a node uses.
    fn function_choice(&mut self, ui: &mut Ui, node: u32, chosen: u32) -> Option<Edit> {
        let functions = self
            .document
            .functions_for(self.materials.shown.unwrap_or(0));
        let functions: Vec<_> = functions
            .into_iter()
            .map(|(id, name)| (id, name.to_string()))
            .collect();
        let known = functions.iter().find(|(id, _)| *id == chosen);
        let name = known.map_or("None", |(_, name)| name);
        let mut edit = None;
        wide_property(ui, "Function", NAMES, false, |ui| {
            Popup::menu(&wide_drop(ui, name)).show(|ui| {
                if functions.is_empty() {
                    ui.label(soft(
                        "There is none yet. Select nodes and choose Collapse to Function.",
                    ));
                }
                for (id, name) in &functions {
                    if menu_item(ui, name, "", *id == chosen, true) {
                        let value = Value::Number(*id as f32);
                        edit = Some(Edit::Set(node, "function".into(), value));
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            let any = known.is_some();
            let button = ui.add_enabled(any, egui::Button::new("Edit Function"));
            if button.clicked() {
                self.act(Act::Open(chosen));
            }
            let hint = "Puts its nodes here instead";
            let button = ui.add_enabled(any, egui::Button::new("Expand"));
            if button.on_hover_text(hint).clicked() {
                edit = Some(Edit::Expand(node));
            }
        });
        edit
    }

    /// The image of a node, with a list to choose another.
    fn image_details(&mut self, ui: &mut Ui, node: &Node) -> Option<Edit> {
        let known = node.get("image").number() as u32;
        let mut edit = None;
        ui.horizontal(|ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::click());
            ui.painter().rect_filled(rect, 2.0, FIELD);
            match self.picture_of(ui.ctx(), known) {
                Some(picture) => {
                    ui.painter().image(picture, rect, WHOLE, Color32::WHITE);
                }
                None => {
                    let square = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
                    icons::IMAGE.paint(ui.painter(), square, DIM);
                }
            }
            let choices = self.image_choices(ui.ctx());
            let mut chosen = pick(ui, &response, &choices, Some(known));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let name = self.document.image(known).map(|image| image.name.as_str());
                let button = wide_drop(ui, name.unwrap_or("No image"));
                chosen = chosen.or(pick(ui, &button, &choices, Some(known)));
                if ui.button("Import Image…").clicked()
                    && let Some(material) = self.materials.shown
                {
                    self.act(Act::Import(Some((material, node.id))));
                }
            });
            edit = chosen.map(|image| self.image_edit(node.id, image));
        });
        ui.add_space(3.0);
        edit
    }

    fn image_choices(&mut self, ctx: &Context) -> Vec<Choice> {
        let images: Vec<_> = self.document.images.clone();
        let choices = images.iter().map(|image| Choice {
            id: image.id,
            name: image.name.clone(),
            picture: self.picture_of(ctx, image.id),
        });
        let mut choices: Vec<_> = choices.collect();
        choices.sort_by_key(|choice| choice.name.to_lowercase());
        choices
    }

    /// `parents` leaves out instances.
    fn material_choices(&self, parents: bool) -> Vec<Choice> {
        let materials = self.document.materials.iter();
        let materials = materials.filter(|known| !parents || !known.is_instance());
        let choices = materials.map(|material| Choice {
            id: material.id,
            name: material.name.clone(),
            picture: Some(ball(material.id)),
        });
        let mut choices: Vec<_> = choices.collect();
        choices.sort_by_key(|choice| choice.name.to_lowercase());
        choices
    }

    fn palette(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        tabs(ui, &["Palette"], 0);
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let width = ui.available_width();
            search(ui, &mut self.materials.searches[1], width);
        });
        let editable = self.is_in_graph();
        let wanted = self.materials.searches[1].clone();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut any = false;
            for group in GROUPS {
                let kinds = KINDS.iter().filter(|info| info.group == group);
                let kinds: Vec<_> = kinds.filter(|info| is_found(info.kind, &wanted)).collect();
                let functions = group == "Functions" && self.has_function(&wanted);
                if kinds.is_empty() && !functions {
                    continue;
                }
                any = true;
                let size = vec2(ui.available_width(), 22.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let place = rect.with_min_x(rect.left() + 10.0);
                text_in(ui, place, Align::Min, group, font(12.5), SOFT);
                for info in kinds {
                    let row = kind_row(ui, info.kind, false);
                    let row = row.interact(match editable {
                        true => Sense::click_and_drag(),
                        false => Sense::hover(),
                    });
                    if row.clicked() {
                        self.add_node_somewhere(info.kind);
                    }
                    row.dnd_set_drag_payload(info.kind);
                    if row.dragged()
                        && let Some(point) = ui.ctx().pointer_latest_pos()
                    {
                        let layer = egui::LayerId::new(egui::Order::Tooltip, row.id);
                        let painter = ui.ctx().layer_painter(layer);
                        let place = point + vec2(14.0, 6.0);
                        let text = painter.layout_no_wrap(info.name.into(), bold(13.0), BRIGHT);
                        let area = Rect::from_min_size(place, text.size() + vec2(16.0, 6.0));
                        painter.rect_filled(area, 3.0, group_color(info.group));
                        painter.galley(place + vec2(8.0, 3.0), text, BRIGHT);
                    }
                    let hint =
                        format!("{} Click to add it, or drag it into the graph.", info.about);
                    row.on_hover_text(hint);
                }
                if group == "Functions" {
                    self.palette_functions(ui, &wanted, editable);
                }
            }
            if !any {
                empty(ui, "No node has that name.");
            }
        });
    }

    fn has_function(&self, wanted: &str) -> bool {
        let wanted = wanted.trim().to_lowercase();
        let functions = self
            .document
            .functions_for(self.materials.shown.unwrap_or(0));
        let mut names = functions.iter().map(|(_, name)| name.to_lowercase());
        names.any(|name| name.contains(&wanted))
    }

    /// The functions of the scene, which can be dragged into the graph like other nodes.
    fn palette_functions(&mut self, ui: &mut Ui, wanted: &str, editable: bool) {
        let wanted = wanted.trim().to_lowercase();
        let functions = self
            .document
            .functions_for(self.materials.shown.unwrap_or(0));
        let functions = functions.into_iter();
        let functions = functions.filter(|(_, name)| name.to_lowercase().contains(&wanted));
        let functions: Vec<_> = functions.map(|(id, name)| (id, name.to_string())).collect();
        for (id, name) in functions {
            let row = addition_row(ui, Kind::MaterialFunction, &name, false);
            let row = row.interact(match editable {
                true => Sense::click_and_drag(),
                false => Sense::hover(),
            });
            if row.clicked() {
                self.add_function_somewhere(id);
            }
            row.dnd_set_drag_payload(Asset::Material(id));
            let about = self.document.material(id).and_then(|known| known.draft());
            let about = about.map_or("", |graph| graph.about.as_str());
            row.on_hover_text(format!(
                "{about} Click to add it, or drag it into the graph."
            ));
        }
    }

    /// The code that the nodes became, and what it costs.
    pub fn shader_window(&mut self, ctx: &Context) {
        if !self.materials.show_code {
            return;
        }
        let Some((_, graph)) = self.shown_graph() else {
            return;
        };
        let compiled = graph.compile(None);
        let cost = compiled.cost();
        let mut images: Vec<_> = graph.images().collect();
        images.sort_unstable();
        images.dedup();
        let code = compiled.code.replace('#', "1");
        let mut open = true;
        egui::Window::new("Shader Code")
            .open(&mut open)
            .default_size([560.0, 420.0])
            .show(ctx, |ui| {
                if code.is_empty() {
                    ui.label(soft("There is no code while the nodes have a problem."));
                    return;
                }
                ui.label(format!(
                    "{} math steps, {}, {}, {}",
                    cost.steps,
                    count(cost.reads, "image read"),
                    count(images.len(), "image"),
                    count(compiled.slots.len(), "value"),
                ));
                ui.label(soft(
                    "Counted in the code of this material, for each pixel that it covers. More \
                     take longer to draw.",
                ));
                ui.add_space(6.0);
                if ui.button("Copy Code").clicked() {
                    ui.ctx().copy_text(code.clone());
                }
                ui.add_space(6.0);
                ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    let text = egui::RichText::new(&code).monospace().size(12.0);
                    ui.add(egui::Label::new(text).extend().selectable(true));
                });
            });
        self.materials.show_code = open;
    }

    fn graph_toolbar(&mut self, ui: &mut Ui) {
        let Some((id, graph)) = self.shown_graph() else {
            return;
        };
        let editable = self.can_edit();
        let unused = !graph.unused().is_empty();
        let is_waiting = (self.document.material(id)).is_some_and(|known| known.is_waiting());
        bar(ui, 32.0, PANEL, 6.0, |ui| {
            let hint = format!("Save, and apply  {COMMAND}S");
            if icon_button(ui, icons::SAVE, &hint, Look::Plain, editable).clicked() {
                self.commands.push(Command::Save);
            }
            let apply = ui.add_enabled_ui(is_waiting && editable, |ui| {
                wide_button(ui, icons::TICK, "Apply", is_waiting && editable, 80.0)
            });
            let apply = apply
                .inner
                .on_hover_text("Show the changes in the scene  Enter");
            if apply.clicked() {
                self.act(Act::Apply(id));
            }
            separator(ui);
            let hint = "Go to the Material node";
            if icon_button(ui, icons::TARGET, hint, Look::Plain, true).clicked()
                && let Some(main) = self.shown_graph().map(|(_, graph)| graph.main().id)
            {
                self.go_to_node(main);
            }
            let hint = "Show everything, or what is selected  F";
            if icon_button(ui, icons::FIT, hint, Look::Plain, true).clicked() {
                self.fit_graph();
            }
            ui.add_enabled_ui(unused && editable, |ui| {
                let hint =
                    "Remove nodes that change nothing, neither here nor in a result of a function";
                if flat_button(ui, "Clean Graph").on_hover_text(hint).clicked() {
                    self.edit_nodes(Edit::Clean);
                }
            });
            ui.add_enabled_ui(editable, |ui| {
                let hint = "A variant with its own values, without nodes";
                let button = flat_button(ui, "Create Instance");
                if button.on_hover_text(hint).clicked() {
                    self.act(Act::Instance(id, Vec::new()));
                }
            });
            Popup::menu(&flat_button(ui, "View")).show(|ui| {
                let on = self.materials.only_related;
                if menu_item(ui, "Hide Unrelated Nodes", "", on, true) {
                    self.materials.only_related = !on;
                }
                let on = self.materials.show_code;
                if menu_item(ui, "Shader Code and Cost", "", on, true) {
                    self.materials.show_code = !on;
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let zoom = format!("{}%", (self.graph_zoom() * 100.0).round());
                let button = flat_button(ui, &zoom).on_hover_text("Back to 100%");
                if button.clicked() {
                    self.zoom_graph(1.0, None);
                }
                let width = ui.available_width().clamp(60.0, 150.0);
                let text = &mut self.materials.searches[0];
                search_for(ui, text, width, "Find in graph");
                if is_waiting && ui.available_width() > 90.0 {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Not applied").color(WARNING));
                }
            });
        });
    }

    fn messages_height(&self) -> f32 {
        let open = match self.shown_graph() {
            Some((_, graph)) if self.materials.show_problems => {
                graph.compile(None).problems.len().min(5)
            }
            _ => 0,
        };
        26.0 + 22.0 * open as f32
    }

    /// Below the nodes: what is wrong with them, and what they use.
    fn graph_messages(&mut self, ui: &mut Ui) {
        let Some((_, graph)) = self.shown_graph() else {
            return;
        };
        let compiled = graph.compile(None);
        let mut images: Vec<_> = graph.images().collect();
        images.sort_unstable();
        images.dedup();
        let errors = compiled.problems.iter().filter(|p| p.is_error).count();
        if self.materials.show_problems {
            for problem in compiled.problems.iter().take(5) {
                let icon = if problem.is_error {
                    icons::ERROR
                } else {
                    icons::WARN
                };
                let row = Row {
                    icon: Some(icon),
                    text: &problem.text,
                    right: "Show",
                    selected: false,
                    dim: false,
                    indent: 0.0,
                };
                if row.show(ui, 22.0, 10.0).clicked() {
                    self.go_to_node(problem.node);
                }
            }
        }
        bar(ui, 26.0, PANEL, 10.0, |ui| {
            let (icon, color, text) = match (errors, compiled.problems.len()) {
                (0, 0) => (icons::TICK, SOFT, "No problems".into()),
                (0, notes) => (icons::WARN, WARNING, count(notes, "note")),
                (errors, _) => (icons::ERROR, HALT, count(errors, "problem")),
            };
            let (square, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            icon.paint(ui.painter(), square, color);
            ui.add_space(4.0);
            if compiled.problems.is_empty() {
                ui.label(soft(text));
            } else if flat_button(ui, &text)
                .on_hover_text("Show or hide what is wrong")
                .clicked()
            {
                self.materials.show_problems = !self.materials.show_problems;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let nodes = count(compiled.used.len(), "node");
                ui.label(soft(format!(
                    "{nodes} in use, {} of {MOST_IMAGES} images",
                    images.len()
                )));
                ui.add_space(10.0);
                let (text, color) = match &self.materials.note {
                    Some(note) if note.is_error => (note.text.as_str(), HALT),
                    Some(note) => (note.text.as_str(), BRIGHT),
                    None if errors > 0 => ("The preview shows the last nodes that worked.", SOFT),
                    None => return,
                };
                let size = vec2(ui.available_width() - 6.0, 22.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                text_in(ui, rect, Align::Min, text, font(13.0), color);
                response.on_hover_text(text);
            });
        });
    }

    /// The question before a tab with changes closes.
    pub fn closing_dialog(&mut self, ctx: &Context) {
        let Some(id) = self.materials.closing else {
            return;
        };
        let Some(material) = self.document.material(id) else {
            self.materials.closing = None;
            return;
        };
        let question = format!("Apply the changes to {}?", material.name);
        let graph = material.draft();
        let is_wrong = graph.is_some_and(|graph| graph.compile(None).code.is_empty());
        let modal = Modal::new(Id::unique("not applied"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(360.0);
                heading(ui, &question);
                ui.label(soft(if is_wrong {
                    "The nodes have a problem, so they can't be applied. You can go on editing, or \
                     throw the changes away."
                } else {
                    "The scene still shows it as it was before."
                }));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let apply =
                        !is_wrong && wide_button(ui, icons::TICK, "Apply", true, 90.0).clicked();
                    let apply = apply.then_some(Some(true));
                    let discard = ui.button("Discard Changes").clicked();
                    let discard = discard.then_some(Some(false));
                    let cancel = ui.button("Cancel").clicked().then_some(None);
                    apply.or(discard).or(cancel)
                })
                .inner
            });
        match modal.inner {
            Some(Some(apply)) => self.close_waiting(apply),
            Some(None) => self.materials.closing = None,
            None if modal.should_close() => self.materials.closing = None,
            None => {}
        }
    }

    pub fn material_menu(&mut self, ui: &mut Ui) {
        let editable = self.can_edit();
        let in_graph = self.is_in_graph();
        let known = self.materials.shown.or(match self.materials.asset {
            Some(Asset::Material(id)) => Some(id),
            _ => self.selected_object().and_then(|object| object.material),
        });
        let act = |editor: &mut Self, ui: &mut Ui, name, keys: &str, enabled, act| {
            editor.item(ui, name, keys, enabled, Command::Material(act));
        };
        // What is selected gets it, because it is what one looks at.
        let users: Vec<_> = match in_graph {
            true => Vec::new(),
            false => self.selected.clone(),
        };
        let objects = &self.document.objects;
        let can_have = |index: &usize| objects.get(*index).is_some_and(|o| o.shape.has_material());
        let users: Vec<_> = users.into_iter().filter(can_have).collect();
        let new = Act::New(users.clone());
        act(self, ui, "New Material", "", editable, new);
        let function = Act::NewFunction;
        act(self, ui, "New Material Function", "", editable, function);
        let id = known.unwrap_or(0);
        let any = editable && known.is_some();
        let instance = Act::Instance(id, users);
        act(self, ui, "Create Material Instance", "", any, instance);
        menu_line(ui);
        let root = known.and_then(|id| {
            let material = self.document.material(id)?;
            Some(material.resolve(&self.document.materials)?.0.id)
        });
        let edit = Act::Open(root.unwrap_or(0));
        let enabled = root.is_some() && !in_graph;
        act(self, ui, "Edit Material", "", enabled, edit);
        let is_waiting = (self.document.material(id)).is_some_and(|known| known.is_waiting());
        let enabled = is_waiting && in_graph;
        act(self, ui, "Apply", "Enter", enabled, Act::Apply(id));
        let nodes = self.materials.nodes.clone();
        let enabled = editable && in_graph && !nodes.is_empty();
        let collapse = Act::Collapse(id, nodes);
        act(self, ui, "Collapse to Function", "", enabled, collapse);
        let unused = self
            .shown_graph()
            .is_some_and(|(_, graph)| !graph.unused().is_empty());
        let clean = Act::Edit(id, Edit::Clean);
        act(self, ui, "Clean Graph", "", in_graph && unused, clean);
        menu_line(ui);
        let keys = format!("{SHIFT}{COMMAND}I");
        act(
            self,
            ui,
            "Import Image…",
            &keys,
            editable,
            Act::Import(None),
        );
    }

    /// The material of the selected objects, in the inspector, where `object` is the main one.
    /// Returns true if it has one, so that its own color doesn't count.
    pub fn object_material(&mut self, ui: &mut Ui, object: &Object) -> bool {
        let users = self.selected.clone();
        let known = object.material.and_then(|id| self.document.material(id));
        let known = known.cloned();
        ui.horizontal(|ui| {
            let (rect, thumbnail) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::click());
            ui.painter().rect_filled(rect, 3.0, FIELD);
            match &known {
                Some(known) => {
                    let picture = ball(known.id);
                    (ui.painter()).image(picture, rect.shrink(2.0), WHOLE, Color32::WHITE);
                }
                None => {
                    let area = Rect::from_center_size(rect.center(), Vec2::splat(30.0));
                    paint_color(ui.painter(), area, object.color);
                }
            }
            if let Some(known) = &known
                && thumbnail.on_hover_text("Edit it").clicked()
            {
                self.act(Act::Open(known.id));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let name = known.as_ref().map_or("Simple Color", |known| &known.name);
                let button = wide_drop(ui, name);
                let mut choices = self.material_choices(false);
                choices.insert(
                    0,
                    Choice {
                        id: 0,
                        name: "Simple Color".into(),
                        picture: None,
                    },
                );
                let chosen = known.as_ref().map_or(0, |known| known.id);
                if let Some(id) = pick(ui, &button, &choices, Some(chosen)) {
                    let id = Some(id).filter(|id| *id != 0);
                    self.act(Act::Assign(users.clone(), id));
                }
                ui.horizontal(|ui| {
                    let text = match &known {
                        Some(known) => {
                            let users = count(self.document.users(known.id), "object");
                            let what = if known.is_instance() {
                                "Instance, on"
                            } else {
                                "On"
                            };
                            format!("{what} {users}")
                        }
                        None => "Only this object".into(),
                    };
                    ui.label(soft(text).size(SMALL));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let hint = "Make a new material for this object";
                        if icon_button(ui, icons::PLUS, hint, Look::Plain, true).clicked() {
                            self.act(Act::New(users.clone()));
                        }
                        if let Some(known) = &known
                            && !known.is_instance()
                        {
                            if ui.button("Edit").clicked() {
                                self.act(Act::Open(known.id));
                            }
                            let hint = "Give this object a variant with values of its own";
                            let button = ui.button("Instance").on_hover_text(hint);
                            if button.clicked() {
                                self.act(Act::Instance(known.id, users.clone()));
                            }
                        }
                    });
                });
            });
        });
        ui.add_space(4.0);
        if let Some(known) = &known
            && known.is_instance()
        {
            self.instance_values(ui, known.id);
        }
        known.is_some()
    }

    /// The parent of an instance, and its parameters.
    fn instance_values(&mut self, ui: &mut Ui, id: u32) {
        let Some(material) = self.document.material(id) else {
            return;
        };
        let Source::Instance { parent, .. } = material.source else {
            return;
        };
        let name = self.document.material(parent);
        let name = name.map_or(String::new(), |parent| parent.name.clone());
        property(ui, "Parent", false, |ui| {
            let room = ui.available_width() - 46.0;
            let button = ui
                .scope(|ui| {
                    ui.set_max_width(room);
                    wide_drop(ui, &name)
                })
                .inner;
            let choices: Vec<_> = self.material_choices(false);
            let own = |choice: &Choice| choice.id != id;
            let choices: Vec<_> = choices.into_iter().filter(own).collect();
            if let Some(parent) = pick(ui, &button, &choices, Some(parent)) {
                self.act(Act::SetParent(id, parent));
            }
            if ui.button("Edit").clicked() {
                let parent = self.document.material(id);
                let root = parent.and_then(|own| own.resolve(&self.document.materials));
                self.commands
                    .extend(root.map(|(root, ..)| Command::Material(Act::Open(root.id))));
            }
        });
        let images = self.image_choices(ui.ctx());
        let parameters = self.document.parameters(id);
        let text = match parameters.is_empty() {
            true => "The parent has no parameters to change.",
            false => "Tick a value to change it here. The rest follows the parent.",
        };
        ui.label(soft(text).size(SMALL));
        let mut acts = Vec::new();
        let mut group = String::new();
        for parameter in &parameters {
            let own = parameter.node.get("group");
            if own.text() != group {
                group = own.text().into();
                ui.add_space(3.0);
                ui.label(soft(group.as_str()).size(SMALL));
            }
            let set = |value| Act::SetValue(id, parameter.name.clone(), value);
            let is_changed = parameter.is_own && parameter.value != parameter.usual;
            let mut on = parameter.is_own;
            let size = vec2(ui.available_width(), 22.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let tick = Rect::from_min_size(rect.min, vec2(18.0, 22.0));
            if inside(ui, tick, |ui| check(ui, &mut on, "")).changed() {
                acts.push(set(on.then(|| parameter.usual.clone())));
            }
            let place = rect.with_min_x(tick.right() + 4.0);
            let reset = inside(ui, place, |ui| {
                ui.add_enabled_ui(parameter.is_own, |ui| {
                    let names = (place.width() * 0.38).clamp(60.0, 130.0);
                    wide_property(ui, &parameter.name, names, is_changed, |ui| match parameter
                        .value
                        .clone()
                    {
                        Value::Flag(known) => {
                            let mut value = known;
                            check(ui, &mut value, "");
                            if value != known {
                                acts.push(set(Some(Value::Flag(value))));
                            }
                        }
                        Value::Number(known) if parameter.node.kind.has_image() => {
                            let known = known as u32;
                            let image = self.document.image(known);
                            let name = image.map_or("No image", |image| image.name.as_str());
                            let button = wide_drop(ui, name);
                            if let Some(image) = pick(ui, &button, &images, Some(known)) {
                                acts.push(set(Some(Value::Number(image as f32))));
                            }
                        }
                        Value::Color(known) => {
                            let mut value = known;
                            color_value(ui, &mut value);
                            if value != known {
                                acts.push(set(Some(Value::Color(value))));
                            }
                        }
                        known => {
                            let known = known.number();
                            let mut value = known;
                            let [least, most] = ["least", "most"]
                                .map(|setting| parameter.node.get(setting).number());
                            let limits = least..=most.max(least + 1e-3);
                            value_bar(ui, &mut value, limits, false, "", None);
                            if value != known {
                                acts.push(set(Some(Value::Number(value))));
                            }
                        }
                    })
                })
                .inner
            });
            if reset {
                acts.push(set(Some(parameter.usual.clone())));
            }
        }
        for act in acts {
            self.act(act);
        }
    }

    /// A material or an image that was chosen in the assets, in the inspector.
    pub fn asset_inspector(&mut self, ui: &mut Ui, asset: Asset) {
        let rename = std::mem::take(&mut self.rename);
        match asset {
            Asset::Shape(_) => {}
            Asset::File(id) => self.file_inspector(ui, id, rename),
            Asset::Code(id) => self.code_inspector(ui, id, rename),
            Asset::Group(id) => self.group_inspector(ui, id, rename),
            Asset::Sound(id) => self.sound_inspector(ui, id, rename),
            Asset::Attenuation(id) => self.attenuation_inspector(ui, id, rename),
            Asset::Reusable(id) => self.reusable_inspector(ui, id, rename),
            Asset::Material(id) => {
                let Some(material) = self.document.material(id).cloned() else {
                    return;
                };
                let kind = if material.is_instance() {
                    "Instance"
                } else {
                    "Material"
                };
                let field = Id::unique(("asset name", id));
                let name = asset_name(ui, icons::MATERIAL, &material.name, kind, field, rename);
                if let Some(name) = name {
                    self.act(Act::Rename(id, name));
                }
                big_picture(ui, Some(ball(id)));
                let title = if material.is_instance() {
                    "Material Instance"
                } else {
                    "Material"
                };
                section(ui, title, |ui| {
                    if material.is_instance() {
                        self.instance_values(ui, id);
                    } else {
                        ui.horizontal(|ui| {
                            if ui.button("Edit").clicked() {
                                self.act(Act::Open(id));
                            }
                            if ui.button("Create Instance").clicked() {
                                self.act(Act::Instance(id, Vec::new()));
                            }
                        });
                    }
                });
                section(ui, "Scenes", |ui| {
                    let needed = self.document.shared().materials.contains(&id);
                    // Something shared needs it, so there is no choice.
                    let is_fixed = needed && !material.shared;
                    property(ui, "In all", false, |ui| {
                        let mut shared = needed;
                        ui.add_enabled_ui(!is_fixed, |ui| {
                            check(ui, &mut shared, "");
                        });
                        if shared != needed {
                            self.act(Act::Share(id, shared));
                        }
                    });
                    ui.label(soft(match (needed, is_fixed) {
                        (_, true) => {
                            "Every scene of the project has it, because a reusable object or \
                                      another material for all scenes needs it."
                        }
                        (true, _) => {
                            "Every scene of the project has it, and a change is made in all."
                        }
                        _ => "Only this scene has it. Tick this to use it in every scene.",
                    }));
                });
                section(ui, "Used By", |ui| {
                    let users = self.document.users(id);
                    ui.label(soft(count(users, "object")));
                    self.followers(ui, id);
                    let graph = self.document.material(id).and_then(|known| known.draft());
                    let is_function = graph.is_some_and(|graph| graph.is_function());
                    if users == 0 && !is_function {
                        ui.label(soft("Drag it from the assets onto an object to use it."));
                    }
                });
            }
            Asset::Image(id) => {
                let Some(image) = self.document.image(id).cloned() else {
                    return;
                };
                let field = Id::unique(("image name", id));
                let name = asset_name(ui, icons::IMAGE, &image.name, "Image", field, rename);
                if let Some(name) = name {
                    self.act(Act::RenameImage(id, name));
                }
                let picture = self.picture_of(ui.ctx(), id);
                big_picture(ui, picture);
                section(ui, "Image", |ui| {
                    property(ui, "File", false, |ui| {
                        let name = image.file.file_name().unwrap_or_default().to_string_lossy();
                        let label = egui::Label::new(soft(name)).truncate();
                        ui.add(label)
                            .on_hover_text(image.file.display().to_string());
                    });
                    if let Some(known) = self.library.image(&image.file) {
                        property(ui, "Size", false, |ui| {
                            ui.label(soft(format!("{0} x {0} pixels", known.size())));
                        });
                    } else {
                        ui.label(soft("The file could not be read."));
                    }
                    property(ui, "Used by", false, |ui| {
                        let readers = self.document.readers(id).join(", ");
                        let text = match readers.is_empty() {
                            true => "No material".into(),
                            false => readers,
                        };
                        ui.add(egui::Label::new(soft(text)).truncate());
                    });
                });
            }
        }
    }

    /// Materials and images in the assets that fit the folder and what is searched for.
    pub fn material_tiles(&mut self, ui: &mut Ui, found: &dyn Fn(&str) -> bool) {
        if self.example.is_some() {
            return;
        }
        let editable = self.can_edit();
        let own = self.seen_asset_folder();
        if matches!(self.folder, 0 | MATERIAL_FOLDER) || own.is_some() {
            let mut materials = self.document.materials.clone();
            materials.retain(|known| own.is_none() || known.folder == own);
            materials.sort_by_key(|material| material.name.to_lowercase());
            for material in materials.iter().filter(|known| found(&known.name)) {
                let asset = Asset::Material(material.id);
                let response = self.asset_tile(ui, &material.name, asset, Some(ball(material.id)));
                let is_function = material.draft().is_some_and(|graph| graph.is_function());
                if material.is_instance() || is_function {
                    let rect = response.rect;
                    let badge =
                        Rect::from_min_size(rect.right_top() - vec2(28.0, 0.0), vec2(28.0, 17.0));
                    ui.painter().rect_filled(badge, 2.0, BAR);
                    let text = if is_function { "Func" } else { "Inst" };
                    text_in(ui, badge, Align::Center, text, font(11.0), TEXT);
                }
                if response.double_clicked() {
                    self.act(Act::Open(material.id));
                }
                let hint = match material.is_instance() {
                    true => "Drag it onto an object",
                    false if is_function => "Double click to edit, or drag it into another graph",
                    false => "Double click to edit, or drag it onto an object",
                };
                let id = material.id;
                response.context_menu(|ui| {
                    let mut item = |ui: &mut Ui, name, keys: &str, enabled, act| {
                        self.item(ui, name, keys, enabled, Command::Material(act));
                    };
                    item(ui, "Edit", "", true, Act::Open(id));
                    item(
                        ui,
                        "Create Instance",
                        "",
                        editable,
                        Act::Instance(id, Vec::new()),
                    );
                    menu_line(ui);
                    let keys = format!("{COMMAND}D");
                    item(ui, "Duplicate", &keys, editable, Act::Duplicate(id));
                    if menu_item(ui, "Rename", "F2", false, editable) {
                        self.commands.push(Command::Rename);
                    }
                    self.asset_folder_menu(ui, asset, editable);
                    let delete = Command::Material(Act::Delete(id));
                    self.item(ui, "Delete", "Delete", editable, delete);
                });
                response.on_hover_text(format!("{}\n{hint}", material.name));
            }
        }
        if matches!(self.folder, 0 | IMAGE_FOLDER) || own.is_some() {
            let mut images = self.document.images.clone();
            images.retain(|known| own.is_none() || known.folder == own);
            images.sort_by_key(|image| image.name.to_lowercase());
            for image in images.iter().filter(|image| found(&image.name)) {
                let picture = self.picture_of(ui.ctx(), image.id);
                let asset = Asset::Image(image.id);
                let response = self.asset_tile(ui, &image.name, asset, picture);
                let id = image.id;
                response.context_menu(|ui| {
                    if menu_item(ui, "Rename", "F2", false, editable) {
                        self.commands.push(Command::Rename);
                    }
                    self.asset_folder_menu(ui, asset, editable);
                    let delete = Command::Material(Act::DeleteImage(id));
                    self.item(ui, "Delete", "Delete", editable, delete);
                });
                let hint = match self.materials.shown.is_some() {
                    true => "Drag it into the graph",
                    false => "Drag it onto an object to make a material of it",
                };
                response.on_hover_text(format!("{}\n{hint}", image.name));
            }
        }
    }

    pub fn asset_tile(
        &mut self,
        ui: &mut Ui,
        name: &str,
        asset: Asset,
        picture: Option<TextureId>,
    ) -> Response {
        let icon = match (asset, picture) {
            (Asset::Image(_), None) => Some(icons::IMAGE),
            (Asset::File(id), None) => (self.document.file(id)).map(|file| icon_of(file.kind)),
            _ => None,
        };
        let response = tile(ui, name, icon, true);
        if self.materials.reveal == Some(asset) {
            self.materials.reveal = None;
            response.scroll_to_me(None);
        }
        let rect = response.rect;
        let area = rect.with_max_y(rect.bottom() - 22.0);
        if let Some(picture) = picture {
            // As wide as the tile for an image, and square for a ball.
            let (area, part) = match asset {
                Asset::Image(_) => {
                    let part = area.height() / area.width() / 2.0;
                    let part = Rect::from_min_max(pos2(0.0, 0.5 - part), pos2(1.0, 0.5 + part));
                    (area, part)
                }
                _ => {
                    let square = Vec2::splat(area.height() - 4.0);
                    (Rect::from_center_size(area.center(), square), WHOLE)
                }
            };
            ui.painter().image(picture, area, part, Color32::WHITE);
        }
        if self.materials.asset == Some(asset) {
            let stroke = Stroke::new(1.5, FOCUS);
            ui.painter()
                .rect_stroke(rect, 3.0, stroke, StrokeKind::Inside);
        }
        if response.clicked() || response.secondary_clicked() {
            self.choose(asset);
        }
        if self.can_edit() {
            response.dnd_set_drag_payload(asset);
        }
        if response.dragged()
            && let Some(point) = ui.ctx().pointer_latest_pos()
        {
            let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
            let painter = ui.ctx().layer_painter(layer);
            let square = Rect::from_center_size(point, Vec2::splat(44.0));
            match (picture, icon) {
                (Some(picture), _) => {
                    painter.image(picture, square, WHOLE, Color32::from_white_alpha(230));
                }
                (None, Some(icon)) => icon.paint(&painter, square.shrink(8.0), Color32::WHITE),
                (None, None) => {}
            }
        }
        response
    }

    /// Lets go of something from the assets over the scene.
    pub fn drop_on_scene(&mut self, ui: &Ui, response: &Response) {
        let point = ui.input(|input| input.pointer.latest_pos());
        let Some(point) = point else { return };
        if self.drop_code(ui, response, point)
            || self.drop_reusable(ui, response, point)
            || self.drop_sound(ui, response, point)
        {
            return;
        }
        let hovered = response.dnd_hover_payload::<Asset>();
        let dropped = response.dnd_release_payload::<Asset>();
        let is_material = |asset: &Asset| matches!(asset, Asset::Material(_) | Asset::Image(_));
        if hovered.as_ref().is_some_and(|asset| !is_material(asset)) {
            let stroke = Stroke::new(2.0, FOCUS);
            ui.painter()
                .rect_stroke(response.rect, 0.0, stroke, StrokeKind::Inside);
        } else if hovered.is_some() {
            let place = point + vec2(28.0, 14.0);
            let text = match self.material_target(point) {
                Some(index) => {
                    let stroke = Stroke::new(2.0, FOCUS);
                    let line = self.outline(&self.document.objects[index]);
                    if let Some(line) = line {
                        let painter = ui.painter_at(response.rect);
                        painter.add(egui::Shape::closed_line(line, stroke));
                    }
                    format!("Put it on {}", self.document.objects[index].name)
                }
                None => "Drop it on an object".into(),
            };
            label_at(ui, place, Align2::LEFT_TOP, &text);
        }
        let Some(asset) = dropped else { return };
        match (*asset, self.material_target(point)) {
            (Asset::Shape(shape), _) => {
                self.commands.push(Command::Add(shape, Some(point)));
            }
            (Asset::Material(id), Some(index)) => {
                self.act(Act::Assign(vec![index], Some(id)));
                self.commands.push(Command::Select(Some(index)));
            }
            (Asset::Image(id), Some(index)) => self.act(Act::FromImage(id, vec![index])),
            (Asset::File(id), _) => {
                let place = FileAct::Place(id, Some(point));
                self.commands.push(Command::File(place));
            }
            // See `drop_code`, `drop_reusable` and `drop_sound`.
            (Asset::Code(_) | Asset::Reusable(_) | Asset::Sound(_) | Asset::Attenuation(_), _)
            | (Asset::Group(_), _)
            | (_, None) => {}
        }
    }

    /// What the status bar says while a material is open.
    pub fn graph_status(&self) -> Option<String> {
        let (_, graph) = self.shown_graph()?;
        Some(match self.materials.nodes[..] {
            [] => "No node selected".into(),
            [id] => format!("{} selected", graph.node(id)?.title()),
            _ => format!("{} selected", count(self.materials.nodes.len(), "node")),
        })
    }
}

/// How the displacement moves the surface.
fn displacement_values(ui: &mut Ui, known: Displacement) -> Option<Edit> {
    let usual = Displacement::default();
    let mut next = known;
    let changed = next.height != usual.height;
    let reset = wide_property(ui, "Magnitude", NAMES, changed, |ui| {
        let field = egui::DragValue::new(&mut next.height)
            .speed(0.002)
            .range(-Displacement::HIGHEST..=Displacement::HIGHEST)
            .suffix(" m")
            .custom_formatter(|number, _| short_number(number));
        let width = ui.available_width();
        number_field(ui, None, width, field)
            .on_hover_text("How far it is from where the value is 0 to where it is 1. Noise starts at -1, unless its \
                 Output Min is 0");
    });
    if reset {
        next.height = usual.height;
    }
    let changed = next.center != usual.center;
    let reset = wide_property(ui, "Center", NAMES, changed, |ui| {
        value_bar(
            ui,
            &mut next.center,
            0.0..=1.0,
            false,
            "",
            Some(usual.center),
        )
        .on_hover_text("The value that stays where it is. Less goes in, and more comes out");
    });
    if reset {
        next.center = usual.center;
    }
    let changed = next.detail != usual.detail;
    let reset = wide_property(ui, "Triangles", NAMES, changed, |ui| {
        let [least, most] = Displacement::DETAILS;
        let bar = value_bar(
            ui,
            &mut next.detail,
            least..=most,
            false,
            " k",
            Some(usual.detail),
        );
        bar.on_hover_text(
            "About how many thousands of triangles each object gets. More show smaller bumps, and \
             take more memory and longer to make",
        );
    });
    if reset {
        next.detail = usual.detail;
    }
    (next != known).then_some(Edit::Displace(next))
}

/// A value of a node that is a number, a color or a switch.
fn node_value(ui: &mut Ui, graph: &Graph, node: &Node, id: &str, name: &str) -> Option<Edit> {
    let settings = node.kind.info().settings;
    let setting = settings.iter().find(|setting| setting.id == id)?;
    if graph.wire_to(node.id, id).is_some() {
        wide_property(ui, name, NAMES, false, |ui| {
            ui.label(soft("connected"));
        });
        return None;
    }
    let known = node.get(id);
    let usual = setting.usual.value();
    let mut value = known.clone();
    let usual_number = Some(usual.number());
    let reset = wide_property(ui, name, NAMES, known != usual, |ui| match &mut value {
        Value::Flag(on) => {
            check(ui, on, "");
        }
        Value::Color(color) => color_and_parts(ui, color),
        Value::Number(number) if node.kind == Kind::Material => {
            let [least, most] = crate::graph_ui::bounds_of(node, id);
            value_bar(ui, number, least..=most, false, "", usual_number);
        }
        Value::Number(number) => {
            let [least, most] = crate::graph_ui::bounds_of(node, id);
            number_value(ui, number, least..=most);
        }
        Value::Text(_) => {}
    });
    if reset {
        value = usual;
    }
    (value != known).then(|| Edit::Set(node.id, id.into(), value))
}

/// One of the tabs above the viewport. `close` is for those that have a button for it.
pub fn document_tab(
    ui: &mut Ui,
    name: &str,
    chosen: bool,
    close: Option<(icons::Icon, &mut bool)>,
) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(name.into(), font(13.0), Color32::PLACEHOLDER);
    let [before, after] = if close.is_some() {
        [32.0, 32.0]
    } else {
        [12.0; 2]
    };
    let width = galley.size().x.min(200.0);
    let size = vec2(width + before + after, 26.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let mut color = if response.hovered() { BRIGHT } else { SOFT };
    if chosen {
        color = BRIGHT;
        ui.painter().rect_filled(rect, 0.0, PANEL);
        let line = rect.with_max_y(rect.top() + 2.0);
        ui.painter().rect_filled(line, 0.0, FOCUS);
    }
    let text = Rect::from_x_y_ranges(
        rect.left() + before..=rect.right() - after + 2.0,
        rect.y_range(),
    );
    text_in(
        ui,
        text.translate(vec2(0.0, 1.0)),
        Align::Min,
        name,
        font(13.0),
        color,
    );
    if let Some((picture, close)) = close {
        let icon = Rect::from_center_size(rect.left_center() + vec2(19.0, 1.0), Vec2::splat(14.0));
        picture.paint(ui.painter(), icon, color);
        let place =
            Rect::from_center_size(rect.right_center() - vec2(15.0, -1.0), Vec2::splat(18.0));
        let button = ui.interact(place, response.id.with("close"), Sense::click());
        if button.hovered() {
            ui.painter().rect_filled(place, 3.0, HOVER);
        }
        icons::CLOSE.paint(ui.painter(), place.shrink(3.5), color);
        *close = button.on_hover_text("Close").clicked();
    }
    response
}

/// A button that is only text until the mouse is over it.
pub fn flat_button(ui: &mut Ui, text: &str) -> Response {
    ui.scope(|ui| {
        let widget = &mut ui.visuals_mut().widgets.inactive;
        widget.weak_bg_fill = Color32::TRANSPARENT;
        widget.bg_stroke = Stroke::NONE;
        ui.button(text)
    })
    .inner
}

/// A button that opens a list, as wide as there is room.
pub fn wide_drop(ui: &mut Ui, text: &str) -> Response {
    let size = vec2(ui.available_width().max(40.0), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let edge = if response.hovered() { EDGE } else { LINE };
    ui.painter()
        .rect(rect, 3.0, BAR, Stroke::new(1.0, edge), StrokeKind::Inside);
    let place = Rect::from_x_y_ranges(rect.left() + 9.0..=rect.right() - 22.0, rect.y_range());
    text_in(ui, place, Align::Min, text, font(13.0), TEXT);
    let arrow = Rect::from_center_size(rect.right_center() - vec2(12.0, 0.0), Vec2::splat(12.0));
    icons::DOWN.paint(ui.painter(), arrow, TEXT);
    response
}

pub fn asset_name(
    ui: &mut Ui,
    icon: icons::Icon,
    name: &str,
    kind: &str,
    field: Id,
    rename: bool,
) -> Option<String> {
    bar(ui, 36.0, PANEL, 10.0, |ui| {
        let (square, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        icon.paint(ui.painter(), square, TEXT);
        ui.add_space(5.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(soft(kind).size(SMALL));
            ui.add_space(5.0);
            text_field(ui, field, name, rename)
        })
        .inner
    })
}

pub fn big_picture(ui: &mut Ui, picture: Option<TextureId>) {
    let size = vec2(ui.available_width(), 132.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let square = Rect::from_center_size(rect.center(), Vec2::splat(120.0));
    ui.painter().rect_filled(square, 3.0, FIELD);
    if let Some(picture) = picture {
        ui.painter().image(picture, square, WHOLE, Color32::WHITE);
    }
}
