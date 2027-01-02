//! A terminal: a program that runs in it, and what it has written. terminal_ui.rs draws it.
//!
//! The crate `alacritty_terminal` starts the program, reads what it writes on a thread of its own, and
//! keeps the text.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError, atomic::AtomicU16, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

use alacritty_terminal::{
    event::{Event, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point},
    sync::FairMutex,
    term::{Config, Term, TermMode},
    tty::{self, Options, Shell},
};
use egui::{Color32, Key, Modifiers};

/// How many lines can be scrolled back to.
const HISTORY: usize = 10_000;
/// A program that writes for this long, with no pause, works on something.
const WORKS: Duration = Duration::from_millis(1500);
/// It has stopped once it writes nothing for this long.
const PAUSE: Duration = Duration::from_millis(1200);
/// What a program writes this soon after a key only shows what was typed.
const ECHO: Duration = Duration::from_millis(400);
/// A bell this long after the last text is still a question.
const ASKS: Duration = Duration::from_secs(10);

/// Called on another thread when there is something new to show.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What to run.
#[derive(Clone, Default)]
pub struct Program {
    /// The program and what it is given, or the person's own shell.
    pub command: Option<(String, Vec<String>)>,
    pub folder: Option<PathBuf>,
    pub variables: HashMap<String, String>,
}

/// What the program seems to do. It can only be seen from outside.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    /// Nothing since the person typed something, or since it was started.
    Ready,
    Working,
    /// It rang the bell, which programs do when they need an answer.
    Waiting,
    /// It worked, and has stopped.
    Done,
    Ended,
}

/// When a program wrote something, to work out what it does.
#[derive(Default)]
struct Watch {
    /// Since when it has been writing without a pause, and when it did last.
    writing: Option<(Instant, Instant)>,
    typed: Option<Instant>,
    /// Something was entered. Before that, what moves is only a picture that welcomes the person.
    asked: bool,
    worked: bool,
    rang: bool,
    ended: bool,
}

impl Watch {
    fn wrote(&mut self, now: Instant) {
        if !self.asked || self.typed.is_some_and(|typed| now - typed < ECHO) {
            return;
        }
        let since = match self.writing {
            Some((since, last)) if now - last < PAUSE => since,
            _ => now,
        };
        self.writing = Some((since, now));
        if now - since >= WORKS {
            self.worked = true;
        }
    }

    /// A bell right after a key is about the key. Long after the work, agents ring to be remembered,
    /// while they are only done.
    fn rang(&mut self, now: Instant) {
        let is_recent = |time: Option<Instant>, limit| time.is_some_and(|time| now - time < limit);
        let wrote = self.writing.map(|(_, last)| last);
        self.rang |= is_recent(wrote, ASKS) && !is_recent(self.typed, ECHO);
    }

    fn typed(&mut self, now: Instant) {
        // A key pressed while it works doesn't end the work.
        if self.activity(now) != Activity::Working {
            self.writing = None;
            self.worked = false;
            self.typed = Some(now);
        }
        self.rang = false;
    }

    fn activity(&self, now: Instant) -> Activity {
        let works = |(since, last): (Instant, Instant)| last - since >= WORKS && now - last < PAUSE;
        if self.ended {
            Activity::Ended
        } else if self.rang {
            Activity::Waiting
        } else if self.writing.is_some_and(works) {
            Activity::Working
        } else if self.worked {
            Activity::Done
        } else {
            Activity::Ready
        }
    }
}

/// The size of a terminal, in letters.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size {
    pub columns: u16,
    pub lines: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines.into()
    }

    fn screen_lines(&self) -> usize {
        self.lines.into()
    }

    fn columns(&self) -> usize {
        self.columns.into()
    }
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.lines,
            num_cols: self.columns,
            // Only for programs that draw pictures, which aren't shown.
            cell_width: 8,
            cell_height: 17,
        }
    }
}

/// Takes what the terminal says on its thread.
#[derive(Clone)]
pub struct Listener {
    watch: Arc<Mutex<Watch>>,
    size: Arc<[AtomicU16; 2]>,
    /// There once the program runs.
    input: Arc<Mutex<Option<EventLoopSender>>>,
    copied: mpsc::Sender<String>,
    wake: Wake,
}

impl Listener {
    fn send(&self, text: String) {
        let input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(input) = &*input {
            let _ = input.send(Msg::Input(Cow::Owned(text.into_bytes())));
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::Wakeup => watch.wrote(Instant::now()),
            Event::Bell => watch.rang(Instant::now()),
            // Not at `ChildExit`: the last text is only read after that.
            Event::Exit => watch.ended = true,
            Event::PtyWrite(text) => self.send(text),
            Event::ClipboardStore(_, text) => {
                let _ = self.copied.send(text);
            }
            // Programs ask for the background to choose colors that can be read on it.
            Event::ColorRequest(index, answer) => {
                let color = named(index);
                let [r, g, b, _] = color.to_array();
                self.send(answer(alacritty_terminal::vte::ansi::Rgb { r, g, b }));
            }
            Event::TextAreaSizeRequest(answer) => {
                let [columns, lines] = [0, 1].map(|side| self.size[side].load(Ordering::Relaxed));
                self.send(answer(Size { columns, lines }.window()));
            }
            // A program that reads the clipboard could take a password out of it.
            _ => return,
        }
        drop(watch);
        (self.wake)();
    }
}

pub struct Terminal {
    pub term: Arc<FairMutex<Term<Listener>>>,
    listener: Listener,
    copied: mpsc::Receiver<String>,
    size: Size,
    /// A size that was asked for, and since when.
    wanted: Option<(Size, Instant)>,
    /// Parts of a line that the mouse wheel has turned.
    pub turned: f32,
}

impl Terminal {
    pub fn start(program: Program, size: Size, wake: Wake) -> Result<Self, String> {
        let (sender, copied) = mpsc::channel();
        let listener = Listener {
            watch: Arc::default(),
            size: Arc::new([size.columns, size.lines].map(AtomicU16::new)),
            input: Arc::default(),
            copied: sender,
            wake,
        };
        let config = Config {
            scrolling_history: HISTORY,
            ..Default::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let mut env = program.variables;
        for (name, value) in [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "Maximus"),
            ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
        ] {
            env.insert(name.into(), value.into());
        }
        let options = Options {
            shell: program.command.map(|(name, given)| Shell::new(name, given)),
            working_directory: program.folder,
            drain_on_exit: true,
            env,
            // What cmd.exe gets is written the way it wants it: see agents.rs.
            #[cfg(windows)]
            escape_args: false,
        };
        let failed = |error: std::io::Error| format!("The program could not be started: {error}");
        let pty = tty::new(&options, size.window(), 0).map_err(failed)?;
        let events = EventLoop::new(term.clone(), listener.clone(), pty, true, false);
        let events = events.map_err(failed)?;
        *(listener.input.lock()).unwrap_or_else(PoisonError::into_inner) = Some(events.channel());
        events.spawn();
        Ok(Self {
            term,
            listener,
            copied,
            size,
            wanted: None,
            turned: 0.0,
        })
    }

    fn message(&self, message: Msg) {
        let input = self.listener.input.lock();
        if let Some(input) = &*input.unwrap_or_else(PoisonError::into_inner) {
            let _ = input.send(message);
        }
    }

    /// Without counting as something that the person typed.
    pub fn tell(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.message(Msg::Input(bytes));
        }
    }

    /// Gives the program what was typed.
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // Going through the answers with the arrows gives none yet.
        if !bytes.starts_with(b"\x1b[") && !bytes.starts_with(b"\x1bO") {
            let watch = self.listener.watch.lock();
            let mut watch = watch.unwrap_or_else(PoisonError::into_inner);
            watch.typed(Instant::now());
            watch.asked |= bytes.contains(&b'\r');
        }
        self.term.lock().scroll_display(Scroll::Bottom);
        self.tell(bytes);
    }

    /// Gives the program text that it takes as one piece, if it can, and not as keys.
    pub fn paste(&self, text: &str) {
        let mode = *self.term.lock().mode();
        self.write(pasted(text, mode).into_bytes());
    }

    pub fn activity(&self) -> Activity {
        let watch = self.listener.watch.lock();
        watch
            .unwrap_or_else(PoisonError::into_inner)
            .activity(Instant::now())
    }

    /// What the program put into the clipboard.
    pub fn take_copied(&self) -> Option<String> {
        self.copied.try_iter().last()
    }

    /// Fits the text into another size, once that stays the same for a moment: a program draws
    /// everything again each time, which would flicker while an edge is dragged. Returns true while
    /// it waits.
    pub fn fit(&mut self, size: Size) -> bool {
        if size == self.size {
            self.wanted = None;
            return false;
        }
        match self.wanted {
            Some((wanted, since)) if wanted == size => {
                if since.elapsed() < Duration::from_millis(80) {
                    return true;
                }
            }
            _ => {
                self.wanted = Some((size, Instant::now()));
                return true;
            }
        }
        self.wanted = None;
        self.size = size;
        self.listener.size[0].store(size.columns, Ordering::Relaxed);
        self.listener.size[1].store(size.lines, Ordering::Relaxed);
        self.term.lock().resize(size);
        self.message(Msg::Resize(size.window()));
        false
    }

    /// Everything that is written in it, also what has scrolled away.
    pub fn text(&self) -> String {
        let term = self.term.lock();
        let last = Point::new(Line(term.screen_lines() as i32 - 1), term.last_column());
        term.bounds_to_string(Point::new(term.topmost_line(), Column(0)), last)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The thread ends, which ends the program.
        self.message(Msg::Shutdown);
    }
}

fn pasted(text: &str, mode: TermMode) -> String {
    let text = text.replace("\r\n", "\n").replace('\n', "\r");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // The text could hold the end of the paste itself, and go on with keys of its own.
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
    } else {
        text
    }
}

/// What a key sends to the program. `None` if it comes as text, or is for the editor.
pub fn key_bytes(key: Key, modifiers: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let is_mac = cfg!(target_os = "macos");
    let Modifiers {
        alt, ctrl, shift, ..
    } = modifiers;
    let bytes = |text: &str| Some(text.as_bytes().to_vec());
    if is_mac && modifiers.mac_cmd {
        // As in other apps of a Mac. All others are for the editor.
        return match key {
            Key::ArrowLeft => bytes("\x01"),
            Key::ArrowRight => bytes("\x05"),
            Key::Backspace => bytes("\x15"),
            _ => None,
        };
    }
    if is_mac && alt {
        match key {
            Key::ArrowLeft => return bytes("\x1bb"),
            Key::ArrowRight => return bytes("\x1bf"),
            _ => {}
        }
    }
    // 1, and more for each key that is held.
    let held = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let arrow = |letter: char| {
        Some(match held {
            1 if mode.contains(TermMode::APP_CURSOR) => format!("\x1bO{letter}").into_bytes(),
            1 => format!("\x1b[{letter}").into_bytes(),
            _ => format!("\x1b[1;{held}{letter}").into_bytes(),
        })
    };
    let numbered = |number: u8| {
        Some(match held {
            1 => format!("\x1b[{number}~").into_bytes(),
            _ => format!("\x1b[{number};{held}~").into_bytes(),
        })
    };
    let function = |letter: char| {
        Some(match held {
            1 => format!("\x1bO{letter}").into_bytes(),
            _ => format!("\x1b[1;{held}{letter}").into_bytes(),
        })
    };
    match key {
        // Agents start a new line with this, instead of sending what was typed.
        Key::Enter if shift || alt => bytes("\x1b\r"),
        Key::Enter => bytes("\r"),
        Key::Tab if shift => bytes("\x1b[Z"),
        Key::Tab => bytes("\t"),
        Key::Escape => bytes("\x1b"),
        Key::Backspace if alt => bytes("\x1b\x7f"),
        Key::Backspace if ctrl => bytes("\x17"),
        Key::Backspace => bytes("\x7f"),
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Insert => numbered(2),
        Key::Delete => numbered(3),
        Key::PageUp => numbered(5),
        Key::PageDown => numbered(6),
        Key::F1 => function('P'),
        Key::F2 => function('Q'),
        Key::F3 => function('R'),
        Key::F4 => function('S'),
        Key::F5 => numbered(15),
        Key::F6 => numbered(17),
        Key::F7 => numbered(18),
        Key::F8 => numbered(19),
        Key::F9 => numbered(20),
        Key::F10 => numbered(21),
        Key::F11 => numbered(23),
        Key::F12 => numbered(24),
        // With Alt Gr, which Windows gives as both, a letter comes as text.
        _ if ctrl && !alt => {
            let code = match key {
                Key::Space => 0,
                Key::OpenBracket => 0x1b,
                Key::Backslash => 0x1c,
                Key::CloseBracket => 0x1d,
                Key::Minus => 0x1f,
                _ => {
                    let &[letter @ b'A'..=b'Z'] = key.name().as_bytes() else {
                        return None;
                    };
                    letter - b'A' + 1
                }
            };
            Some(vec![code])
        }
        _ => None,
    }
}

/// A button or the wheel of the mouse, for a program that uses the mouse. `place` counts from 0.
pub fn mouse_bytes(
    button: u8,
    pressed: bool,
    place: (usize, usize),
    modifiers: Modifiers,
) -> Vec<u8> {
    let held =
        4 * u8::from(modifiers.shift) + 8 * u8::from(modifiers.alt) + 16 * u8::from(modifiers.ctrl);
    let end = if pressed { 'M' } else { 'm' };
    let (column, line) = (place.0 + 1, place.1 + 1);
    format!("\x1b[<{};{column};{line}{end}", button + held).into_bytes()
}

/// The first 16 colors. They fit the editor, and can all be read on its background.
const COLORS: [Color32; 16] = [
    Color32::from_rgb(54, 57, 61),
    Color32::from_rgb(224, 113, 108),
    Color32::from_rgb(132, 189, 114),
    Color32::from_rgb(220, 181, 101),
    Color32::from_rgb(106, 169, 236),
    Color32::from_rgb(190, 145, 220),
    Color32::from_rgb(98, 190, 196),
    Color32::from_rgb(211, 213, 216),
    Color32::from_rgb(120, 125, 131),
    Color32::from_rgb(240, 139, 134),
    Color32::from_rgb(158, 212, 140),
    Color32::from_rgb(238, 204, 132),
    Color32::from_rgb(143, 193, 247),
    Color32::from_rgb(211, 172, 237),
    Color32::from_rgb(133, 214, 219),
    Color32::from_rgb(241, 241, 238),
];
pub const INK: Color32 = Color32::from_rgb(211, 213, 216);
pub const PAPER: Color32 = Color32::from_rgb(21, 22, 24);

/// A color by its number: the 16 above, a cube of 6 x 6 x 6, grays, and those with a purpose.
pub fn named(index: usize) -> Color32 {
    let step = |value: usize| match value {
        0 => 0,
        _ => 55 + 40 * value as u8,
    };
    match index {
        0..16 => COLORS[index],
        16..232 => {
            let index = index - 16;
            Color32::from_rgb(step(index / 36), step(index / 6 % 6), step(index % 6))
        }
        232..=255 => Color32::from_gray(8 + 10 * (index - 232) as u8),
        257 => PAPER,
        // The first eight, darker.
        259..=266 => COLORS[index - 259].lerp_to_gamma(PAPER, 0.35),
        268 => INK.lerp_to_gamma(PAPER, 0.35),
        _ => INK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        columns: 40,
        lines: 10,
    };

    fn run(command: &str) -> Terminal {
        let command = if cfg!(windows) {
            ("cmd.exe".to_string(), vec![format!("/d /c {command}")])
        } else {
            ("/bin/sh".to_string(), vec!["-c".into(), command.into()])
        };
        let program = Program {
            command: Some(command),
            variables: [("MAXIMUS_TEST".to_string(), "pier".to_string())].into(),
            ..Default::default()
        };
        Terminal::start(program, SIZE, Arc::new(|| {})).unwrap()
    }

    fn wait_for(terminal: &Terminal, is_there: impl Fn(&Terminal) -> bool) {
        let start = Instant::now();
        while !is_there(terminal) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{}",
                terminal.text()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_program_runs_and_ends() {
        let variable = if cfg!(windows) {
            "%MAXIMUS_TEST%"
        } else {
            "$MAXIMUS_TEST"
        };
        let terminal = run(&format!("echo harbor {variable}"));
        wait_for(&terminal, |terminal| terminal.activity() == Activity::Ended);
        assert!(
            terminal.text().contains("harbor pier"),
            "{}",
            terminal.text()
        );
    }

    #[test]
    fn it_has_only_ended_once_everything_is_read() {
        let listener = Listener {
            watch: Arc::default(),
            size: Arc::new([SIZE.columns, SIZE.lines].map(AtomicU16::new)),
            input: Arc::default(),
            copied: mpsc::channel().0,
            wake: Arc::new(|| {}),
        };
        let ended = || listener.watch.lock().unwrap().ended;
        listener.send_event(Event::ChildExit(Default::default()));
        assert!(!ended(), "its last text is still to come");
        listener.send_event(Event::Exit);
        assert!(ended());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_gets_what_is_typed_and_its_size() {
        let mut terminal = run("read line; echo got $line; stty size; read more; stty size");
        terminal.write(b"barrel\r".to_vec());
        wait_for(&terminal, |terminal| terminal.text().contains("10 40"));
        assert!(terminal.text().contains("got barrel"));
        let size = Size {
            columns: 52,
            lines: 12,
        };
        assert!(terminal.fit(size), "it waits until the size stays");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!terminal.fit(size));
        terminal.write(b"\r".to_vec());
        wait_for(&terminal, |terminal| terminal.text().contains("12 52"));
    }

    #[cfg(unix)]
    #[test]
    fn closing_it_ends_the_program() {
        let terminal = run("echo pid=$$; exec sleep 600");
        wait_for(&terminal, |terminal| {
            terminal.text().contains("pid=") && terminal.text().contains('\n')
        });
        let text = terminal.text();
        let pid = text
            .split("pid=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        let runs = || {
            let mut check = std::process::Command::new("kill");
            check.args(["-0", pid]).stderr(std::process::Stdio::null());
            check.status().unwrap().success()
        };
        assert!(runs());
        drop(terminal);
        let start = Instant::now();
        while runs() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn work_is_told_from_typing() {
        let start = Instant::now();
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        let mut watch = Watch::default();
        for step in 0..30 {
            watch.wrote(at(100 * step));
        }
        assert_eq!(watch.activity(at(3000)), Activity::Ready);
        watch.asked = true;
        // A prompt that is drawn once is no work.
        watch.wrote(at(4000));
        assert_eq!(watch.activity(at(4010)), Activity::Ready);
        for key in 0..30 {
            watch.typed(at(5000 + 100 * key));
            watch.wrote(at(5010 + 100 * key));
        }
        assert_eq!(watch.activity(at(8000)), Activity::Ready);
        for step in 0..30 {
            watch.wrote(at(10_000 + 100 * step));
        }
        assert_eq!(watch.activity(at(13_000)), Activity::Working);
        watch.rang(at(13_000));
        // Something on the screen can go on moving while it waits.
        for step in 30..60 {
            watch.wrote(at(10_000 + 100 * step));
        }
        assert_eq!(watch.activity(at(16_100)), Activity::Waiting);
        watch.typed(at(16_500));
        assert_eq!(watch.activity(at(16_500)), Activity::Ready);
        for step in 0..30 {
            watch.wrote(at(17_000 + 100 * step));
        }
        assert_eq!(watch.activity(at(22_000)), Activity::Done);
        watch.rang(at(80_000));
        assert_eq!(watch.activity(at(80_000)), Activity::Done);
    }

    #[test]
    fn keys_are_written_as_programs_know_them() {
        let none = TermMode::empty();
        let key = |key, modifiers, mode| {
            key_bytes(key, modifiers, mode).map(|bytes| String::from_utf8(bytes).unwrap())
        };
        let plain = Modifiers::NONE;
        assert_eq!(key(Key::ArrowUp, plain, none).unwrap(), "\x1b[A");
        let program = TermMode::APP_CURSOR;
        assert_eq!(key(Key::ArrowUp, plain, program).unwrap(), "\x1bOA");
        assert_eq!(
            key(Key::ArrowUp, Modifiers::CTRL, none).unwrap(),
            "\x1b[1;5A"
        );
        assert_eq!(key(Key::C, Modifiers::CTRL, none).unwrap(), "\x03");
        assert_eq!(key(Key::Enter, Modifiers::SHIFT, none).unwrap(), "\x1b\r");
        // Letters come as text, also those with Alt Gr.
        assert_eq!(key(Key::C, plain, none), None);
        assert_eq!(key(Key::Q, Modifiers::CTRL | Modifiers::ALT, none), None);
    }

    #[test]
    fn pasted_text_can_not_press_keys() {
        let mode = TermMode::BRACKETED_PASTE;
        let text = pasted("one\ntwo\x1b[201~\nrm", mode);
        assert_eq!(text, "\x1b[200~one\rtwo[201~\rrm\x1b[201~");
    }
}
