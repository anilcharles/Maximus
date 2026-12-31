//! How the demo looks among the examples: on the start screen and in the assets.

use std::time::Duration;

use egui::{Color32, Rect, Ui, Vec2, vec2};

use crate::{
    demos::{Demos, State, V8},
    editor::Command,
    icons,
    update_ui::megabytes,
    widgets::FOCUS,
};

/// What a click on the demo does.
pub fn demo_command(demos: &Demos) -> Command {
    match demos.is_busy() {
        true => Command::StopDemo,
        false => Command::OpenDemo,
    }
}

/// What the start screen says below the demo.
pub fn demo_about(demos: &Demos) -> String {
    let size = megabytes(V8.size);
    match demos.state {
        State::Absent => format!("{}, {size} MB to download", V8.about),
        State::Loading => {
            let loaded = megabytes((demos.part() * V8.size as f32) as u64);
            format!("Downloading, {loaded} of {size} MB")
        }
        State::Checking => "Unpacking".into(),
        State::Here => V8.about.into(),
    }
}

pub fn demo_hint(demos: &Demos) -> String {
    match demos.state {
        State::Absent => format!("{}. Click to download it", demo_about(demos)),
        State::Loading => format!("{}. Click to stop", demo_about(demos)),
        State::Checking | State::Here => demo_about(demos),
    }
}

/// Shows on the picture of the demo that it has to be downloaded, or how far that is.
pub fn demo_state(ui: &Ui, demos: &Demos, picture: Rect) {
    let shade = Color32::from_black_alpha(190);
    match demos.state {
        State::Here => {}
        State::Absent => {
            let square = Rect::from_min_size(picture.right_top(), Vec2::splat(22.0));
            let square = square.translate(vec2(-26.0, 4.0));
            ui.painter().rect_filled(square, 3.0, shade);
            icons::GET.paint(ui.painter(), square.shrink(3.0), Color32::WHITE);
        }
        State::Loading | State::Checking => {
            let bar = picture.with_min_y(picture.bottom() - 6.0);
            ui.painter().rect_filled(bar, 0.0, shade);
            let done = bar.with_max_x(bar.left() + bar.width() * demos.part().min(1.0));
            ui.painter().rect_filled(done, 0.0, FOCUS);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    #[test]
    fn a_click_starts_the_download_and_the_next_one_stops_it() {
        let mut demos = Demos::new(None);
        assert_eq!(demo_command(&demos), Command::OpenDemo);
        assert!(demo_about(&demos).ends_with("111 MB to download"));
        demos.state = State::Loading;
        assert_eq!(demo_command(&demos), Command::StopDemo);
        demos.state = State::Here;
        assert_eq!(demo_command(&demos), Command::OpenDemo);
    }

    #[test]
    fn a_scene_that_changed_is_kept_while_the_demo_loads() {
        let mut editor = Editor::new(None, None);
        editor.run_now(Command::New);
        editor.run_now(Command::Delete);
        editor.commands.push(Command::OpenDemo);
        editor.run_commands();
        // Nothing asks about the changes, because the scene stays.
        assert!(editor.waiting.is_none() && editor.is_unsaved());
    }
}
