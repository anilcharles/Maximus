//! How a terminal looks, and what the keyboard and the mouse do in it.

use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Term, TermMode, cell::Flags},
    vte::ansi::{Color, CursorShape},
};
use egui::{
    Align2, Color32, Event, EventFilter, FontId, Id, ImeEvent, Key, MouseWheelUnit, Painter,
    PointerButton, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

use crate::{
    terminal::{INK, PAPER, Size, Terminal, key_bytes, mouse_bytes, named},
    update_ui::open_outside,
    widgets::{BRIGHT, FOCUS, SELECTED, bold_code},
};

const LETTERS: f32 = 12.0;
const LINE: f32 = 17.0;
/// Around the text.
const MARGIN: Vec2 = vec2(10.0, 8.0);

/// A letter, as it is drawn.
#[derive(Clone, PartialEq)]
struct Letter {
    text: char,
    /// Accents and the like.
    marks: Vec<char>,
    ink: Color32,
    paper: Color32,
    flags: Flags,
}

/// Where the letters are.
#[derive(Clone, Copy)]
struct Grid {
    start: Pos2,
    letter: Vec2,
    size: Size,
}

impl Grid {
    fn cell(&self, column: usize, line: usize, wide: usize) -> Rect {
        let place = self.start + vec2(column as f32, line as f32) * self.letter;
        Rect::from_min_size(place, self.letter * vec2(wide as f32, 1.0))
    }

    /// The letter at a place in the window, and on which half of it that is.
    fn at(&self, place: Pos2) -> (usize, usize, Side) {
        let place = (place - self.start) / self.letter;
        let column = place.x.clamp(0.0, f32::from(self.size.columns) - 0.01);
        let line = place.y.clamp(0.0, f32::from(self.size.lines) - 0.01);
        let side = match column.fract() < 0.5 {
            true => Side::Left,
            false => Side::Right,
        };
        (column as usize, line as usize, side)
    }
}

/// Shows it in all the room there is.
pub fn show(ui: &mut Ui, id: Id, terminal: &mut Terminal) -> Response {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let font = FontId::monospace(LETTERS);
    let width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M'));
    let letter = vec2(width, LINE);
    let room = ((rect.size() - 2.0 * MARGIN) / letter).max(vec2(8.0, 3.0));
    let size = Size {
        columns: room.x as u16,
        lines: room.y as u16,
    };
    if terminal.fit(size) {
        ui.ctx().request_repaint();
    }
    let grid = Grid {
        start: rect.min + MARGIN,
        letter,
        size,
    };
    let response = response.on_hover_cursor(egui::CursorIcon::Text);
    if ui.input(|input| input.pointer.any_pressed()) && response.contains_pointer() {
        response.request_focus();
    }
    use_mouse(ui, &response, terminal, grid);
    if response.has_focus() {
        // All keys are for the program, also those that usually go from field to field.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
        use_keys(ui, terminal);
    }
    if let Some(text) = terminal.take_copied() {
        ui.copy_text(text);
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0.0, PAPER);
    let cursor = paint(&painter, terminal, grid, &font, response.has_focus());
    if response.has_focus() {
        ui.output_mut(|output| {
            output.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Terminal,
                rect,
                cursor_rect: cursor,
                should_interrupt_composition: false,
            });
        });
    }
    response
}

/// On Linux and Windows, a terminal copies and pastes with Shift too, because Ctrl C stops a program.
pub fn use_shift_keys(events: &mut [Event], clipboard: impl FnOnce() -> Option<String>) {
    if cfg!(target_os = "macos") {
        return;
    }
    let held = |event: &Event, wanted: Key| {
        matches!(event, Event::Key { key, modifiers, pressed: true, .. }
            if *key == wanted && modifiers.ctrl && modifiers.shift && !modifiers.alt)
    };
    if let Some(event) = events.iter_mut().find(|event| held(event, Key::V)) {
        *event = Event::Paste(clipboard().unwrap_or_default());
    }
}

/// Gives the program what is typed.
fn use_keys(ui: &Ui, terminal: &Terminal) {
    let events = ui.input(|input| input.events.clone());
    let is_mac = cfg!(target_os = "macos");
    for event in events {
        let mode = *terminal.term.lock().mode();
        match event {
            Event::Text(text) => {
                let alt = ui.input(|input| input.modifiers.alt) && !is_mac;
                // On a Mac, Option writes other letters, such as the @ of a German keyboard.
                let text = if alt { format!("\x1b{text}") } else { text };
                terminal.write(text.into_bytes());
            }
            Event::Ime(ImeEvent::Commit(text)) => terminal.write(text.into_bytes()),
            Event::Paste(text) => terminal.paste(&text),
            Event::Copy => {
                let mut term = terminal.term.lock();
                let selected = term.selection_to_string().filter(|text| !text.is_empty());
                match selected {
                    Some(text) => {
                        ui.copy_text(text);
                        if !is_mac {
                            // The next one stops the program.
                            term.selection = None;
                        }
                    }
                    None => {
                        drop(term);
                        if !is_mac {
                            terminal.write(b"\x03".to_vec());
                        }
                    }
                }
            }
            Event::Cut if !is_mac => terminal.write(b"\x18".to_vec()),
            // An agent takes the picture out of the clipboard itself after this key.
            Event::PasteImage(_) => terminal.write(b"\x16".to_vec()),
            Event::Key {
                key: Key::C,
                pressed: true,
                modifiers,
                ..
            } if !is_mac && modifiers.ctrl && modifiers.shift => {
                let selected = terminal.term.lock().selection_to_string();
                if let Some(text) = selected.filter(|text| !text.is_empty()) {
                    ui.copy_text(text);
                }
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let pages = match key {
                    Key::PageUp => Some(Scroll::PageUp),
                    Key::PageDown => Some(Scroll::PageDown),
                    _ => None,
                };
                if let Some(pages) = pages.filter(|_| modifiers.shift_only()) {
                    terminal.term.lock().scroll_display(pages);
                } else if let Some(bytes) = key_bytes(key, modifiers, mode) {
                    terminal.term.lock().selection = None;
                    terminal.write(bytes);
                }
            }
            _ => {}
        }
    }
}

fn use_mouse(ui: &Ui, response: &Response, terminal: &mut Terminal, grid: Grid) {
    let Some(place) = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())
    else {
        return;
    };
    let (column, line, side) = grid.at(place);
    let modifiers = ui.input(|input| input.modifiers);
    let mode = *terminal.term.lock().mode();
    // With Shift, text can be selected in programs that use the mouse themselves.
    let is_for_program =
        mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE);
    let is_for_program = is_for_program && !modifiers.shift;
    let at = (column, line);
    if response.contains_pointer() {
        let lines = turned_lines(ui, terminal, f32::from(grid.size.lines));
        if lines != 0 {
            let up = lines > 0;
            let times = lines.unsigned_abs() as usize;
            if is_for_program {
                let button = if up { 64 } else { 65 };
                terminal.tell(mouse_bytes(button, true, at, modifiers).repeat(times));
            } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let key = if up { Key::ArrowUp } else { Key::ArrowDown };
                let bytes = key_bytes(key, egui::Modifiers::NONE, mode).unwrap_or_default();
                terminal.tell(bytes.repeat(times));
            } else {
                terminal.term.lock().scroll_display(Scroll::Delta(lines));
            }
        }
    }
    if modifiers.command && response.clicked() {
        if let Some(link) = link_at(terminal, column, line) {
            open_outside(link.as_ref());
        }
        return;
    }
    if is_for_program {
        for event in ui.input(|input| input.events.clone()) {
            if let Event::PointerButton {
                button, pressed, ..
            } = event
            {
                let button = match button {
                    PointerButton::Primary => 0,
                    PointerButton::Middle => 1,
                    PointerButton::Secondary => 2,
                    _ => continue,
                };
                terminal.tell(mouse_bytes(button, pressed, at, modifiers));
            }
        }
        let moved = ui.input(|input| input.pointer.delta()) != Vec2::ZERO;
        let drags = mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION);
        if moved && response.dragged() && drags {
            terminal.tell(mouse_bytes(32, true, at, modifiers));
        } else if moved && mode.contains(TermMode::MOUSE_MOTION) {
            terminal.tell(mouse_bytes(35, true, at, modifiers));
        }
        return;
    }
    let mut term = terminal.term.lock();
    let point = Point::new(
        Line(line as i32) - term.grid().display_offset(),
        Column(column),
    );
    let kind = if response.triple_clicked() {
        Some(SelectionType::Lines)
    } else if response.double_clicked() {
        Some(SelectionType::Semantic)
    } else if response.drag_started_by(PointerButton::Primary) {
        Some(SelectionType::Simple)
    } else {
        None
    };
    if let Some(kind) = kind {
        // A drag is only noticed once the mouse has moved.
        let start = ui.input(|input| input.pointer.press_origin());
        let (column, line, side) = match start.filter(|_| kind == SelectionType::Simple) {
            Some(start) => grid.at(start),
            None => (column, line, side),
        };
        let offset = term.grid().display_offset();
        let from = Point::new(Line(line as i32) - offset, Column(column));
        term.selection = Some(Selection::new(kind, from, side));
    }
    if kind.is_some() || response.dragged_by(PointerButton::Primary) {
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
    } else if response.clicked() {
        term.selection = None;
    }
}

/// How many lines the mouse wheel has turned in this frame, up if more than 0.
fn turned_lines(ui: &Ui, terminal: &mut Terminal, page: f32) -> i32 {
    let turned: f32 = ui.input(|input| {
        let lines = input.events.iter().filter_map(|event| match event {
            Event::MouseWheel { unit, delta, .. } => Some(match unit {
                MouseWheelUnit::Point => delta.y / LINE,
                MouseWheelUnit::Line => delta.y * 3.0,
                MouseWheelUnit::Page => delta.y * page,
            }),
            _ => None,
        });
        lines.sum()
    });
    if turned * terminal.turned < 0.0 {
        terminal.turned = 0.0;
    }
    terminal.turned += turned;
    let whole = terminal.turned.trunc();
    terminal.turned -= whole;
    whole as i32
}

/// The address of a website at a place, if there is one.
fn link_at(terminal: &Terminal, column: usize, line: usize) -> Option<String> {
    let term = terminal.term.lock();
    let point = Point::new(
        Line(line as i32) - term.grid().display_offset(),
        Column(column),
    );
    let known = term.grid()[point]
        .hyperlink()
        .map(|link| link.uri().to_owned());
    let link = known.or_else(|| written_link(&term, point))?;
    // Anything else could start a program.
    let is_website = link.starts_with("https://") || link.starts_with("http://");
    is_website.then_some(link)
}

/// An address that is only text. It can go on for several lines.
fn written_link<T>(term: &Term<T>, point: Point) -> Option<String> {
    let grid = term.grid();
    let last = term.last_column();
    let goes_on = |line: Line| grid[line][last].flags.contains(Flags::WRAPLINE);
    let (mut first, mut end) = (point.line, point.line);
    while first > term.topmost_line() && goes_on(first - 1) {
        first -= 1;
    }
    while end < term.bottommost_line() && goes_on(end) {
        end += 1;
    }
    let letters: Vec<char> = (first.0..=end.0)
        .flat_map(|line| (0..term.columns()).map(move |column| (line, column)))
        .map(|(line, column)| grid[Line(line)][Column(column)].c)
        .collect();
    let at = (point.line.0 - first.0) as usize * term.columns() + point.column.0;
    link_in(&letters, at)
}

fn link_in(letters: &[char], at: usize) -> Option<String> {
    let belongs =
        |letter: &char| !letter.is_whitespace() && !"\"'<>`│".contains(*letter) && *letter != '\0';
    if !belongs(letters.get(at)?) {
        return None;
    }
    let start = at
        - letters[..at]
            .iter()
            .rev()
            .take_while(|l| belongs(l))
            .count();
    let word: String = letters[start..].iter().take_while(|l| belongs(l)).collect();
    let link = &word[word.find("http")?..];
    Some(link.trim_end_matches(['.', ',', ')', ']', ';', ':']).into())
}

/// Draws the text, and returns where the cursor is.
fn paint(
    painter: &Painter,
    terminal: &Terminal,
    grid: Grid,
    font: &FontId,
    has_focus: bool,
) -> Rect {
    let term = terminal.term.lock();
    let content = term.renderable_content();
    let (columns, lines) = (term.columns(), term.screen_lines());
    let color = |color: Color| {
        let index = match color {
            Color::Spec(rgb) => return Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            Color::Named(name) => name as usize,
            Color::Indexed(index) => index.into(),
        };
        let changed = content.colors[index];
        changed.map_or_else(
            || named(index),
            |rgb| Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        )
    };
    let empty = Letter {
        text: ' ',
        marks: Vec::new(),
        ink: INK,
        paper: PAPER,
        flags: Flags::empty(),
    };
    let mut rows = vec![vec![empty; columns]; lines];
    let offset = content.display_offset as i32;
    for cell in content.display_iter {
        let (line, column) = (cell.point.line.0 + offset, cell.point.column.0);
        let flags = cell.flags;
        let (mut ink, mut paper) = (color(cell.fg), color(cell.bg));
        if flags.contains(Flags::BOLD) && ink == INK {
            ink = BRIGHT;
        }
        if flags.contains(Flags::DIM) {
            ink = ink.lerp_to_gamma(paper, 0.4);
        }
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut ink, &mut paper);
        }
        if content
            .selection
            .is_some_and(|range| range.contains(cell.point))
        {
            paper = SELECTED;
        }
        let row = usize::try_from(line).ok().and_then(|l| rows.get_mut(l));
        if let Some(letter) = row.and_then(|row| row.get_mut(column)) {
            *letter = Letter {
                text: cell.c,
                marks: cell.zerowidth().unwrap_or_default().to_vec(),
                ink,
                paper,
                flags,
            };
        }
    }
    let cursor = content.cursor;
    drop(term);
    for (line, row) in rows.iter().enumerate() {
        paint_row(painter, grid, line, row, font);
    }
    let line = cursor.point.line.0 + offset;
    let (Ok(line), column) = (usize::try_from(line), cursor.point.column.0) else {
        return grid.cell(0, 0, 1);
    };
    let Some(letter) = rows.get(line).and_then(|row| row.get(column)) else {
        return grid.cell(0, 0, 1);
    };
    let wide = letter.flags.contains(Flags::WIDE_CHAR);
    let place = grid.cell(column, line, 1 + usize::from(wide));
    match cursor.shape {
        CursorShape::Hidden => {}
        _ if !has_focus => {
            let edge = Stroke::new(1.0, FOCUS);
            painter.rect_stroke(place, 0.0, edge, StrokeKind::Inside);
        }
        CursorShape::Beam => {
            painter.rect_filled(place.with_max_x(place.left() + 2.0), 0.0, BRIGHT);
        }
        CursorShape::Underline => {
            painter.rect_filled(place.with_min_y(place.bottom() - 2.0), 0.0, BRIGHT);
        }
        _ => {
            painter.rect_filled(place, 0.0, INK);
            paint_letter(painter, place, letter.text, &letter.marks, font, PAPER);
        }
    }
    place
}

fn paint_row(painter: &Painter, grid: Grid, line: usize, row: &[Letter], font: &FontId) {
    // The colors behind the text come first, or they would cut into letters beside them.
    let mut start = 0;
    while start < row.len() {
        let paper = row[start].paper;
        let same = row[start..].iter().take_while(|l| l.paper == paper).count();
        if paper != PAPER {
            painter.rect_filled(grid.cell(start, line, same), 0.0, paper);
        }
        start += same;
    }
    let mut start = 0;
    while start < row.len() {
        let letter = &row[start];
        let place = grid.cell(start, line, 1);
        let looks = letter.flags & !Flags::WRAPLINE;
        if looks
            .intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            start += 1;
            continue;
        }
        let is_plain = |letter: &Letter| letter.text.is_ascii() && letter.marks.is_empty();
        let same = |other: &&Letter| {
            is_plain(other) && other.ink == letter.ink && other.flags & !Flags::WRAPLINE == looks
        };
        let count = match is_plain(letter) {
            true => row[start..].iter().take_while(same).count(),
            false => 1,
        };
        let wide = match looks.contains(Flags::WIDE_CHAR) {
            true => 2,
            false => count,
        };
        let whole = grid.cell(start, line, wide);
        if is_plain(letter) {
            let text: String = (row[start..start + count].iter())
                .map(|l| if l.text < ' ' { ' ' } else { l.text })
                .collect();
            if !text.trim().is_empty() {
                paint_text(painter, place, text, font, letter.ink, looks);
            }
        } else if !paint_block(painter, whole, letter.text, letter.ink) {
            paint_letter(painter, whole, letter.text, &letter.marks, font, letter.ink);
        }
        let edge = Stroke::new(1.0, letter.ink);
        if looks.intersects(Flags::ALL_UNDERLINES) {
            painter.hline(whole.x_range(), whole.bottom() - 2.5, edge);
        }
        if looks.contains(Flags::STRIKEOUT) {
            painter.hline(whole.x_range(), whole.center().y, edge);
        }
        start += count;
    }
}

fn paint_text(
    painter: &Painter,
    place: Rect,
    text: String,
    font: &FontId,
    ink: Color32,
    looks: Flags,
) {
    let format = TextFormat {
        font_id: match looks.contains(Flags::BOLD) {
            true => bold_code(font.size),
            false => font.clone(),
        },
        color: ink,
        italics: looks.contains(Flags::ITALIC),
        ..Default::default()
    };
    let mut job = LayoutJob::single_section(text, format);
    job.wrap.max_width = f32::INFINITY;
    let galley = painter.layout_job(job);
    let top = place.center().y - galley.size().y / 2.0;
    let at = pos2(place.left(), top);
    painter.galley(at, galley, ink);
}

/// A letter that can have another width in its font, in the middle of its place.
fn paint_letter(
    painter: &Painter,
    place: Rect,
    letter: char,
    marks: &[char],
    font: &FontId,
    ink: Color32,
) {
    let text: String = [letter].iter().chain(marks).collect();
    painter.text(
        place.center(),
        Align2::CENTER_CENTER,
        text,
        font.clone(),
        ink,
    );
}

/// Draws lines and blocks, which have to touch those beside them. Returns false for anything else.
fn paint_block(painter: &Painter, place: Rect, letter: char, ink: Color32) -> bool {
    let code = letter as u32;
    let part = |x: [f32; 2], y: [f32; 2]| {
        let at = |x: f32, y: f32| place.lerp_inside(vec2(x, y));
        let part = Rect::from_min_max(at(x[0], y[0]), at(x[1], y[1]));
        painter.rect_filled(part, 0.0, ink);
    };
    match code {
        0x2580 => part([0.0, 1.0], [0.0, 0.5]),
        // From the bottom, an eighth more each.
        0x2581..=0x2588 => part([0.0, 1.0], [1.0 - (code - 0x2580) as f32 / 8.0, 1.0]),
        // From the left, an eighth less each.
        0x2589..=0x258f => part([0.0, (0x2590 - code) as f32 / 8.0], [0.0, 1.0]),
        0x2590 => part([0.5, 1.0], [0.0, 1.0]),
        0x2591..=0x2593 => {
            let part = (code - 0x2590) as f32 / 4.0;
            painter.rect_filled(place, 0.0, ink.gamma_multiply(part));
        }
        0x2594 => part([0.0, 1.0], [0.0, 0.125]),
        0x2595 => part([0.875, 1.0], [0.0, 1.0]),
        0x2596..=0x259f => {
            // Quarters: 1 is at the top left, 2 at the top right, 4 and 8 below them.
            const QUARTERS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
            let quarters = QUARTERS[(code - 0x2596) as usize];
            for quarter in 0..4 {
                if quarters & 1 << quarter != 0 {
                    let (x, y) = ((quarter % 2) as f32 / 2.0, (quarter / 2) as f32 / 2.0);
                    part([x, x + 0.5], [y, y + 0.5]);
                }
            }
        }
        // Braille, which turns while programs work: eight dots, by the bits of the letter.
        0x2800..=0x28ff => {
            const DOTS: [(f32, f32); 8] = [
                (0.0, 0.0),
                (0.0, 1.0),
                (0.0, 2.0),
                (1.0, 0.0),
                (1.0, 1.0),
                (1.0, 2.0),
                (0.0, 3.0),
                (1.0, 3.0),
            ];
            for (bit, (x, y)) in DOTS.into_iter().enumerate() {
                if code & 1 << bit != 0 {
                    let at = place.lerp_inside(vec2(0.27 + 0.46 * x, 0.2 + 0.2 * y));
                    painter.circle_filled(at, 0.1 * place.height() * 0.8, ink);
                }
            }
        }
        // Record, in front of what an agent says and does.
        0x23fa => {
            painter.circle_filled(place.center(), 0.42 * place.width(), ink);
        }
        // Play, and pause.
        0x23f5 => {
            let at = |x, y| place.lerp_inside(vec2(x, y));
            let corners = vec![at(0.1, 0.28), at(0.95, 0.5), at(0.1, 0.72)];
            painter.add(Shape::convex_polygon(corners, ink, Stroke::NONE));
        }
        0x23f8 => {
            part([0.15, 0.4], [0.3, 0.7]);
            part([0.6, 0.85], [0.3, 0.7]);
        }
        // From an action to what came of it.
        0x23bf => {
            part([0.35, 0.5], [0.0, 0.56]);
            part([0.35, 1.0], [0.5, 0.56]);
        }
        0x23af => part([0.0, 1.0], [0.47, 0.53]),
        // Small squares, of bars that show progress.
        0x2b1d | 0x25aa => part([0.3, 0.7], [0.42, 0.58]),
        0x2b25 | 0x2b22 => {
            let (middle, size) = (place.center(), 0.48 * place.width());
            let corners = [Vec2::UP, Vec2::RIGHT, Vec2::DOWN, Vec2::LEFT];
            let corners = corners.map(|corner| middle + size * corner).to_vec();
            painter.add(Shape::convex_polygon(corners, ink, Stroke::NONE));
        }
        _ => {
            // To the left, to the right, up and down.
            let (arms, is_heavy) = match letter {
                '─' | '╌' | '┄' | '┈' => ([1, 1, 0, 0], false),
                '━' | '╍' | '┅' | '┉' => ([1, 1, 0, 0], true),
                '│' | '╎' | '┆' | '┊' => ([0, 0, 1, 1], false),
                '┃' | '╏' | '┇' | '┋' => ([0, 0, 1, 1], true),
                '┌' | '╭' => ([0, 1, 0, 1], false),
                '┐' | '╮' => ([1, 0, 0, 1], false),
                '└' | '╰' => ([0, 1, 1, 0], false),
                '┘' | '╯' => ([1, 0, 1, 0], false),
                '├' => ([0, 1, 1, 1], false),
                '┤' => ([1, 0, 1, 1], false),
                '┬' => ([1, 1, 0, 1], false),
                '┴' => ([1, 1, 1, 0], false),
                '┼' => ([1, 1, 1, 1], false),
                '╴' => ([1, 0, 0, 0], false),
                '╶' => ([0, 1, 0, 0], false),
                '╵' => ([0, 0, 1, 0], false),
                '╷' => ([0, 0, 0, 1], false),
                '╹' => ([0, 0, 1, 0], true),
                '╻' => ([0, 0, 0, 1], true),
                '╸' => ([1, 0, 0, 0], true),
                '╺' => ([0, 1, 0, 0], true),
                _ => return false,
            };
            let half = if is_heavy { 1.0 } else { 0.5 };
            let pixels = painter.pixels_per_point();
            // Its edges are on whole pixels.
            let corner = (place.center().to_vec2() - Vec2::splat(half)) * pixels;
            let middle = corner.round() / pixels + Vec2::splat(half);
            let [left, right, up, down] = arms.map(|arm| arm == 1);
            if left || right {
                let from = if left { place.left() } else { middle.x - half };
                let to = if right {
                    place.right()
                } else {
                    middle.x + half
                };
                let y = [middle.y - half, middle.y + half];
                let line = Rect::from_min_max(pos2(from, y[0]), pos2(to, y[1]));
                painter.rect_filled(line, 0.0, ink);
            }
            if up || down {
                let from = if up { place.top() } else { middle.y - half };
                let to = if down {
                    place.bottom()
                } else {
                    middle.y + half
                };
                let x = [middle.x - half, middle.x + half];
                let line = Rect::from_min_max(pos2(x[0], from), pos2(x[1], to));
                painter.rect_filled(line, 0.0, ink);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn shift_pastes_instead_of_sending_a_key() {
        let mut events = vec![Event::Key {
            key: Key::V,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        }];
        use_shift_keys(&mut events, || Some("text".into()));
        assert_eq!(events, [Event::Paste("text".into())]);
    }

    #[test]
    fn links_are_found_in_text() {
        let text: Vec<char> = "Open (https://example.com/a?b=c). Then go on"
            .chars()
            .collect();
        let link = Some("https://example.com/a?b=c".to_string());
        assert_eq!(link_in(&text, 20), link);
        assert_eq!(link_in(&text, 2), None);
        assert_eq!(link_in(&text, 4), None);
        assert_eq!(link_in(&text, 400), None);
    }
}
