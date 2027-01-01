//! What the editor shows of a synth around its nodes: the wave and the tones that it makes, and the rows
//! of its nodes in the details. cue_ui.rs has everything that synths share with Sound Cues.

use egui::{Align2, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, vec2};

use crate::{
    cue_graph::{Field, LIT, WORD, facts_of, rough, set_field},
    cues::{Cue, CueNode},
    editor::Editor,
    synth::{SynthKind, Takes},
    synth_player::{self, Clips},
    widgets::*,
};

/// The frames that the pictures are made of. A power of two, for the tones.
const FRAMES: usize = 4096;
/// How many bars the tones have, and from which to which they go, in hertz.
const BARS: usize = 46;
const TONES: [f32; 2] = [30.0, 12_000.0];
/// The bar of a number that comes from another node.
const WIRED: Color32 = Color32::from_rgb(47, 66, 40);

/// How strong each tone of a sound is, by the place of its frequency. `sound` has a power of two frames.
fn tones(sound: &[f32]) -> Vec<f32> {
    let count = sound.len();
    debug_assert!(count.is_power_of_two());
    let bits = count.trailing_zeros();
    let turn = std::f32::consts::TAU / count as f32;
    // Softer at both ends, or the cut there would sound like more tones.
    let window = |place: usize| 0.5 - 0.5 * (turn * place as f32).cos();
    let mut all: Vec<[f32; 2]> = (0..count)
        .map(|place| {
            let from = place.reverse_bits() >> (usize::BITS - bits);
            [sound[from] * window(from), 0.0]
        })
        .collect();
    let mut half = 1;
    while half < count {
        for start in (0..count).step_by(half * 2) {
            for place in 0..half {
                let angle = -std::f32::consts::PI * place as f32 / half as f32;
                let (sin, cos) = angle.sin_cos();
                let [a, b] = all[start + place];
                let [c, d] = all[start + place + half];
                let [c, d] = [c * cos - d * sin, c * sin + d * cos];
                all[start + place] = [a + c, b + d];
                all[start + place + half] = [a - c, b - d];
            }
        }
        half *= 2;
    }
    let size = count as f32 / 4.0;
    let all = all[..count / 2].iter();
    all.map(|[a, b]| a.hypot(*b) / size).collect()
}

/// The place of a frequency from left to right, from 0 to 1.
fn place_of(tone: f32) -> f32 {
    (tone / TONES[0]).ln() / (TONES[1] / TONES[0]).ln()
}

/// How high the bar of each part of the tones is, from 0 to 1.
fn bars(sound: &[f32], rate: f32) -> [f32; BARS] {
    let all = tones(sound);
    let step = rate / sound.len() as f32;
    let edge = |bar: usize| TONES[0] * (TONES[1] / TONES[0]).powf(bar as f32 / BARS as f32);
    std::array::from_fn(|bar| {
        let [low, high] = [edge(bar), edge(bar + 1)].map(|tone| tone / step);
        let from = (low.round() as usize).min(all.len() - 1);
        let to = (high.round() as usize).clamp(from + 1, all.len());
        let strong = all[from..to].iter().copied().fold(0.0, f32::max);
        // From 72 decibels below the loudest.
        ((20.0 * strong.max(1e-9).log10() + 72.0) / 72.0).clamp(0.0, 1.0)
    })
}

/// Where a picture of a wave should begin to stand still: where it goes up through the middle.
fn rises_at(sound: &[f32], within: usize) -> usize {
    let mut pairs = sound[..within.min(sound.len())].windows(2);
    pairs
        .position(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .unwrap_or(0)
}

fn paint_waveform(painter: &Painter, area: Rect, sound: &[f32]) {
    let count = sound.len() / 2;
    let start = rises_at(sound, count);
    let seen = &sound[start..start + count];
    let middle = Stroke::new(1.0, LINE);
    painter.hline(area.x_range(), area.center().y, middle);
    // Quiet ones are still seen, but not as large as loud ones.
    let most = seen.iter().fold(0f32, |most, level| most.max(level.abs()));
    let scale = area.height() / 2.0 / most.max(0.25);
    let columns = area.width().max(2.0) as usize;
    let line = (0..=columns).map(|column| {
        let at = (column * (count - 1)) / columns;
        let x = area.left() + area.width() * column as f32 / columns as f32;
        Pos2::new(x, area.center().y - seen[at] * scale)
    });
    painter.add(Shape::line(line.collect(), Stroke::new(1.3, LIT)));
}

fn paint_tones(painter: &Painter, area: Rect, sound: &[f32], rate: f32) {
    let bottom = area.bottom() - 13.0;
    let wide = area.width() / BARS as f32;
    for (bar, high) in bars(sound, rate).into_iter().enumerate() {
        let left = area.left() + wide * bar as f32;
        let top = bottom - (bottom - area.top()) * high;
        let bar = Rect::from_min_max(
            Pos2::new(left, top.min(bottom - 1.0)),
            Pos2::new(left + wide - 1.5, bottom),
        );
        painter.rect_filled(bar, 0.0, LIT.gamma_multiply(0.75));
    }
    for (tone, name) in [
        (50.0, "50"),
        (200.0, "200"),
        (1000.0, "1 kHz"),
        (5000.0, "5 kHz"),
    ] {
        let place = Pos2::new(area.left() + area.width() * place_of(tone), area.bottom());
        painter.text(place, Align2::CENTER_BOTTOM, name, font(11.0), SOFT);
    }
}

/// A number that comes from another node, which can't be changed here.
fn wired_bar(ui: &mut Ui, place: Option<f32>, text: &str, hint: &str) {
    let size = vec2(ui.available_width().max(30.0), 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, 3.0, FIELD);
    if let Some(place) = place {
        let filled = rect.with_max_x(rect.left() + rect.width() * place);
        painter.rect_filled(filled, 3.0, WIRED);
    }
    let line = Stroke::new(1.0, WORD.gamma_multiply(0.5));
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(Shape::dashed_line(&corners, line, 3.0, 3.0));
    let end = rect.right_center() - vec2(8.0, 0.0);
    painter.text(end, Align2::RIGHT_CENTER, text, font(NORMAL), WORD);
    response.on_hover_text(hint);
}

impl Editor {
    /// What a node of the synth that is seen gives now, or while nothing plays if that is known.
    pub fn synth_gives(&self, id: u32) -> Option<f32> {
        let (shown, cue) = self.shown_cue()?;
        let plays = self.hearing.previews(shown);
        let synth = self.hearing.seen_synth().filter(|_| plays);
        let now = synth.and_then(|synth| synth.gives(id));
        now.or_else(|| cue.still(id, &self.hearing.try_values))
    }

    /// The wave and the tones of a synth: what is heard, or how it starts while nothing plays.
    /// Returns true after a click.
    pub fn synth_pictures(&mut self, ui: &mut Ui, id: u32, cue: &Cue) -> bool {
        let plays = self.hearing.previews(id);
        let synth = self.hearing.seen_synth().filter(|_| plays);
        let (sound, rate) = match synth {
            Some(synth) => (synth.last(), self.hearing.rate()),
            None => {
                const RATE: f32 = 48_000.0;
                let values = &self.hearing.try_values;
                // Files are left out, so that nothing has to be read for it.
                let frames = synth_player::render(cue, values, &Clips::new(), RATE, FRAMES);
                let both = frames.iter().map(|frame| (frame.left + frame.right) / 2.0);
                (both.collect(), RATE)
            }
        };
        let mut is_clicked = false;
        for (name, height) in [("Waveform", 74.0), ("Frequencies", 74.0)] {
            let size = vec2(ui.available_width(), height);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let painter = ui.painter_at(rect);
            let line = Stroke::new(1.0, LINE);
            painter.rect(rect, 3.0, FIELD, line, StrokeKind::Inside);
            let area = rect.shrink2(vec2(2.0, 4.0));
            let area = area.with_min_y(area.top() + 16.0);
            if name == "Waveform" {
                paint_waveform(&painter, area, &sound);
            } else {
                paint_tones(&painter, area, &sound, rate);
            }
            let corner = rect.min + Vec2::new(7.0, 4.0);
            painter.text(corner, Align2::LEFT_TOP, name, font(SMALL), SOFT);
            let hint = match plays {
                true => "Stop  Enter",
                false => "Listen to it  Enter",
            };
            is_clicked |= response.on_hover_text(hint).clicked();
        }
        is_clicked
    }

    /// Where the lines of a node come from, as sentences.
    pub fn synth_sources(&self, cue: &Cue, node: &CueNode) -> String {
        let lines = node.inputs.iter().enumerate();
        let lines = lines.filter_map(|(place, input)| {
            let line = node.kind.line(place)?;
            let from = self.document.cue_title(cue.node(input.from?)?);
            Some(format!(" {} comes from {from}.", line.name))
        });
        lines.collect()
    }

    /// The choices and the numbers of a node of a synth.
    pub fn synth_rows(&mut self, ui: &mut Ui, node: &CueNode, kind: &SynthKind, names: f32) {
        let id = node.id;
        if let Some((name, all, chosen)) = kind.choices() {
            let mut new = None;
            wide_property(ui, name, names, false, |ui| {
                new = match all.len() > 3 {
                    true => tight_choices(ui, all, Some(chosen)),
                    false => choices(ui, all, Some(chosen)),
                };
            });
            if let Some(new) = new {
                self.edit_cue(|cue| {
                    set_field(cue, id, Field::Chosen, new as f32);
                    Ok(())
                });
            }
        }
        for (place, line) in kind.lines().iter().enumerate() {
            if !matches!(line.takes, Takes::Number | Takes::Fixed) {
                continue;
            }
            let field = Field::Input(place);
            let Some(from) = node.inputs.get(place).and_then(|input| input.from) else {
                self.field_row(ui, node, field, line.name, line.hint);
                continue;
            };
            let now = self.synth_gives(from);
            let facts = facts_of(node, field);
            let way = facts.filter(|facts| facts.has_bar);
            let way = way.zip(now).map(|(facts, now)| facts.scale.place(now));
            let text = now.map_or("Changes".into(), |now| {
                format!("{}{}", rough(now), line.unit)
            });
            wide_property(ui, line.name, names, false, |ui| {
                let hint = "It comes from another node. Alt click its pin in the graph to set it here";
                wired_bar(ui, way, &text, hint);
            });
        }
        if let SynthKind::Trigger { name } = kind {
            let text = format!("A script starts it with sound.hit({name:?}).");
            ui.label(soft(text));
        }
    }

    /// Buttons that do what scripts do with `hit`, while it plays.
    pub fn hit_rows(&mut self, ui: &mut Ui, id: u32, names: f32) {
        let plays = self.hearing.previews(id);
        for name in self.document.hits_of(id) {
            wide_property(ui, &name, names, false, |ui| {
                let button = ui.add_enabled(plays, egui::Button::new("Start"));
                let hint = format!("The same as sound.hit({name:?}) in a script");
                if button.on_hover_text(hint).clicked() {
                    self.hearing.try_hit(&name);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_has_its_bar() {
        const RATE: f32 = 48_000.0;
        let sound = |tone: f32| {
            let turn = std::f32::consts::TAU * tone / RATE;
            let all = (0..FRAMES).map(|place| (turn * place as f32).sin());
            all.collect::<Vec<_>>()
        };
        for tone in [100.0, 440.0, 5000.0] {
            let all = bars(&sound(tone), RATE);
            let most = (0..BARS).max_by(|a, b| all[*a].total_cmp(&all[*b])).unwrap();
            let wanted = place_of(tone) * BARS as f32;
            let away = (most as f32 + 0.5 - wanted).abs();
            assert!(away < 1.6, "{tone} Hz is at {most}, not {wanted}");
            assert!(all[most] > 0.95, "{}", all[most]);
            assert!(all[if tone > 1000.0 { 3 } else { 40 }] < 0.3);
        }
        assert!(bars(&[0.0; FRAMES], RATE).iter().all(|high| *high == 0.0));
    }
}
