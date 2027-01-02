//! AI agents that run in the editor: Claude Code, Codex and OpenCode, each in a terminal of its own, and
//! a plain terminal. agents_ui.rs has the panel for them.
//!
//! An agent is the program that the person has installed, started the way their own terminal would. It
//! gets the address and the key of a server (mcp.rs) when it starts, so nothing has to be set up, and
//! nothing is written into its settings. That server is only for the agents here: whether other tools
//! may connect is up to the settings, and has nothing to do with it.
//!
//! Agents that the person types into the plain terminal get it too: see `in_terminal`.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::json;

use crate::{
    editor::Command,
    mcp,
    preferences::Preferences,
    terminal::{Activity, Program, Size, Terminal, Wake},
};

/// How long looking for the agents may take. A shell can wait for an answer when it starts.
const PATIENCE: Duration = Duration::from_secs(20);
/// Where the key of the server is for the agents. What they are started with can be seen by every program
/// on the computer, but this can't.
const KEY: &str = "MAXIMUS_KEY";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Claude,
    Codex,
    OpenCode,
    Shell,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::OpenCode, Self::Shell];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Shell => "Terminal",
        }
    }

    /// What it is called in a terminal.
    pub fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Shell => "",
        }
    }

    /// The command that its makers give for installing it.
    pub fn install(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Claude, false) => "curl -fsSL https://claude.ai/install.sh | bash",
            (Self::Claude, true) => "irm https://claude.ai/install.ps1 | iex",
            (Self::Codex, false) => "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
            (Self::Codex, true) => "irm https://chatgpt.com/codex/install.ps1 | iex",
            (Self::OpenCode, false) => "curl -fsSL https://opencode.ai/v2/install | bash",
            (Self::OpenCode, true) => "npm install -g @opencode/cli@latest",
            (Self::Shell, _) => "",
        }
    }
}

/// How an agent reaches the editor.
#[derive(Clone, Copy)]
struct Connection<'a> {
    address: &'a str,
    key: &'a str,
}

/// What starts an agent, and the variables that it gets.
fn command(
    kind: Kind,
    id: u32,
    connection: &Connection,
    is_standalone: bool,
) -> (Vec<String>, Vec<(String, String)>) {
    // Tells the server which one it is.
    let address = format!("{}?agent={id}", connection.address);
    let mut variables = vec![(KEY.to_string(), connection.key.to_string())];
    let mut words = vec![kind.program().to_string()];
    match kind {
        Kind::Claude => {
            let key = format!("Bearer ${{{KEY}}}");
            let servers = json!({ "mcpServers": { "maximus": {
                "type": "http", "url": address, "headers": { "Authorization": key },
            } } });
            // So that its tab can show when it waits for an answer.
            let settings = json!({ "preferredNotifChannel": "terminal_bell" });
            // This one takes every word up to the next option, also what a person types after it.
            words.extend(["--mcp-config".into(), servers.to_string()]);
            words.extend(["--settings".into(), settings.to_string()]);
        }
        Kind::Codex => {
            for setting in [
                format!("mcp_servers.maximus.url={address}"),
                format!("mcp_servers.maximus.bearer_token_env_var={KEY}"),
                "tui.notifications=['approval-requested']".into(),
                "tui.notification_method=bel".into(),
            ] {
                words.extend(["-c".into(), setting]);
            }
        }
        Kind::OpenCode => {
            let key = format!("Bearer {{env:{KEY}}}");
            let servers = json!({ "mcp": { "maximus": {
                "type": "remote", "url": address, "oauth": false, "headers": { "Authorization": key },
            } } });
            variables.push(("OPENCODE_CONFIG_CONTENT".into(), servers.to_string()));
            // Since version 2, it would otherwise ask a program in the background, which doesn't get
            // the variables.
            if is_standalone {
                words.push("--standalone".into());
            }
        }
        Kind::Shell => {}
    }
    (words, variables)
}

/// A word as a shell reads it.
fn quoted(word: &str) -> String {
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_./:".contains(letter);
    if word.chars().all(is_plain) {
        word.into()
    } else if cfg!(windows) {
        format!("\"{}\"", word.replace('"', "\\\""))
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Runs a line in the person's own shell. An app that is opened with a click doesn't know where their
/// programs are, but their shell does.
fn in_shell(line: String) -> (String, Vec<String>) {
    if cfg!(windows) {
        return ("cmd.exe".into(), vec![format!("/d /s /c \"{line}\"")]);
    }
    (shell(), vec!["-l".into(), "-i".into(), "-c".into(), line])
}

/// The person's own shell, except on Windows.
fn shell() -> String {
    let usual = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    };
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty());
    shell.unwrap_or_else(|| usual.into())
}

/// Takes the place of the person's .zshenv, which zsh reads first. Everything after it is theirs again.
const ZSHENV: &str = r#"# Written by Maximus, for the terminal in its Agents panel.
if [[ -n $MAXIMUS_ZDOTDIR ]]; then ZDOTDIR=$MAXIMUS_ZDOTDIR; else unset ZDOTDIR; fi
unset MAXIMUS_ZDOTDIR
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source ${ZDOTDIR:-$HOME}/.zshenv
eval "$MAXIMUS_CONNECT"
"#;

fn shell_name(shell: &str) -> &str {
    shell.rsplit('/').next().unwrap_or_default()
}

/// Makes `claude`, `codex` and `opencode` in a plain terminal start as the panel starts them. The shell
/// gets a function for each. `folder` is for a file
/// that zsh needs.
fn in_terminal(
    program: &mut Program,
    shell: &str,
    id: u32,
    connection: &Connection,
    is_standalone: bool,
    folder: Option<PathBuf>,
) -> std::io::Result<()> {
    let agents = [Kind::Claude, Kind::Codex, Kind::OpenCode].map(|kind| {
        let (words, variables) = command(kind, id, connection, is_standalone);
        program.variables.extend(variables);
        let words: Vec<_> = words.iter().map(|word| quoted(word)).collect();
        (kind.program(), format!("command {}", words.join(" ")))
    });
    match shell_name(shell) {
        "zsh" => {
            let folder = folder.ok_or(std::io::ErrorKind::NotFound)?;
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(".zshenv"), ZSHENV)?;
            let lines = agents.map(|(name, line)| format!("function {name} {{ {line} \"$@\"\n}}"));
            let own = std::env::var("ZDOTDIR").unwrap_or_default();
            program.variables.extend([
                ("MAXIMUS_CONNECT".into(), lines.join("\n")),
                ("MAXIMUS_ZDOTDIR".into(), own),
                ("ZDOTDIR".into(), folder.to_string_lossy().into()),
            ]);
        }
        "bash" => {
            // How bash itself hands on functions.
            program.variables.extend(agents.map(|(name, line)| {
                let name = format!("BASH_FUNC_{name}%%");
                (name, format!("() {{ {line} \"$@\"\n}}"))
            }));
        }
        "fish" => {
            let lines = agents.map(|(name, line)| format!("function {name}; {line} $argv; end"));
            let given = ["-l", "-i", "-C", &lines.join("; ")].map(String::from);
            program.command = Some((shell.into(), given.into()));
        }
        _ => return Err(std::io::ErrorKind::Unsupported.into()),
    }
    Ok(())
}

fn home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name).map(PathBuf::from)
}

/// Which agents are installed.
#[derive(Clone, Copy, Default)]
struct Found {
    agents: [bool; 3],
    /// OpenCode is version 2 or newer.
    standalone: bool,
}

impl Found {
    /// What a shell is asked. It has to be understood by bash, zsh and fish.
    fn question() -> String {
        let mut line = String::new();
        for kind in [Kind::Claude, Kind::Codex, Kind::OpenCode] {
            let name = kind.program();
            line += &format!("command -v {name} >/dev/null 2>&1 && echo found:{name}; ");
        }
        line + "opencode --help 2>&1 | grep -q -e --standalone && echo found:standalone; echo found:all"
    }

    fn read(answer: &str) -> Self {
        let has = |name: &str| answer.contains(&format!("found:{name}"));
        Self {
            agents: [Kind::Claude, Kind::Codex, Kind::OpenCode].map(|kind| has(kind.program())),
            standalone: has("standalone"),
        }
    }

    /// Windows gives every program the same folders to look in.
    fn in_folders() -> Self {
        let folders = std::env::var_os("PATH").unwrap_or_default();
        let is_there = |kind: Kind| {
            std::env::split_paths(&folders).any(|folder| {
                let file = |ending| folder.join(format!("{}.{ending}", kind.program()));
                ["exe", "cmd", "bat"].into_iter().any(|e| file(e).is_file())
            })
        };
        Self {
            agents: [Kind::Claude, Kind::Codex, Kind::OpenCode].map(is_there),
            standalone: true,
        }
    }
}

pub enum Stage {
    /// Until it is known how.
    Connecting,
    Runs(Terminal),
    Failed(String),
}

pub struct Agent {
    pub id: u32,
    pub kind: Kind,
    pub name: String,
    pub stage: Stage,
    /// For a plain terminal: agents that are typed into it are connected.
    pub connects: bool,
    /// Where it works, and how that is called.
    folder: Option<PathBuf>,
    pub place: String,
    /// Typed once the terminal is ready.
    then: Option<String>,
}

impl Agent {
    pub fn activity(&self) -> Activity {
        match &self.stage {
            Stage::Connecting => Activity::Ready,
            Stage::Runs(terminal) => terminal.activity(),
            Stage::Failed(_) => Activity::Ended,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.activity(), Activity::Working | Activity::Waiting)
    }

    pub fn terminal(&self) -> Option<&Terminal> {
        match &self.stage {
            Stage::Runs(terminal) => Some(terminal),
            _ => None,
        }
    }
}

pub struct Agents {
    /// The panel is there.
    pub open: bool,
    pub list: Vec<Agent>,
    /// The one that is seen. Without one, it is the page that starts others.
    pub shown: Option<u32>,
    /// The one that is to be closed while it still works.
    pub closing: Option<u32>,
    /// What would end all of them, such as to quit.
    pub leaving: Option<Command>,
    /// The person has agreed to that. They only end with Maximus, because it can still be cancelled.
    pub may_end: bool,
    /// The terminal should get the keyboard.
    pub wants_focus: bool,
    last: u32,
    /// Unknown until the person's shell has said it.
    found: Option<Found>,
    looking: Option<(Terminal, Instant)>,
    /// There while agents are.
    server: Option<mcp::Server>,
    wake: Wake,
    news: Arc<AtomicBool>,
}

impl Agents {
    pub fn new(open: bool) -> Self {
        Self {
            open,
            list: Vec::new(),
            shown: None,
            closing: None,
            leaving: None,
            may_end: false,
            wants_focus: false,
            last: 0,
            found: None,
            looking: None,
            server: None,
            wake: Arc::new(|| {}),
            news: Arc::default(),
        }
    }

    /// `wake` is called from another thread when a terminal has something new.
    pub fn wake_with(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        let news = self.news.clone();
        self.wake = Arc::new(move || {
            // One is enough until it was seen.
            if !news.swap(true, Ordering::AcqRel) {
                wake();
            }
        });
    }

    /// True if a terminal has something new since the last time.
    pub fn take_news(&self) -> bool {
        self.news.swap(false, Ordering::AcqRel)
    }

    /// Whether the server of the agents is needed.
    pub fn need_server(&self) -> bool {
        !self.list.is_empty()
    }

    pub fn next_call(&self) -> Option<mcp::Call> {
        self.server.as_ref()?.next_call()
    }

    pub fn is_connected(&self, id: u32) -> bool {
        let server = self.server.as_ref();
        server.is_some_and(|server| server.agents.has(id))
    }

    /// One of them works, or waits for an answer.
    pub fn are_busy(&self) -> bool {
        self.list.iter().any(Agent::is_busy)
    }

    /// `None` while it isn't known.
    pub fn is_installed(&self, kind: Kind) -> Option<bool> {
        match kind {
            Kind::Shell => Some(true),
            _ => self.found.map(|found| found.agents[kind as usize]),
        }
    }

    /// Finds out which agents are installed.
    pub fn look(&mut self) {
        if cfg!(windows) {
            self.found = Some(Found::in_folders());
            return;
        }
        if self.looking.is_some() {
            return;
        }
        let program = Program {
            command: Some(in_shell(Found::question())),
            folder: home(),
            ..Default::default()
        };
        let size = Size {
            columns: 200,
            lines: 50,
        };
        match Terminal::start(program, size, self.wake.clone()) {
            Ok(terminal) => self.looking = Some((terminal, Instant::now())),
            Err(error) => log::warn!("could not look for agents: {error}"),
        }
    }

    pub fn shown_agent(&mut self) -> Option<&mut Agent> {
        let shown = self.shown?;
        self.list.iter_mut().find(|agent| agent.id == shown)
    }

    /// Opens a tab with an agent, or a terminal where `then` is typed. It works in the folder of the
    /// project, if that has one.
    pub fn start(&mut self, kind: Kind, project: Option<PathBuf>, then: Option<String>) {
        self.last += 1;
        let (id, usual) = (self.last, kind.name());
        let names = (1..).map(|number| match number {
            1 => usual.to_string(),
            _ => format!("{usual} {number}"),
        });
        let is_free = |name: &String| self.list.iter().all(|agent| agent.name != *name);
        let name = { names }.find(is_free).unwrap_or_default();
        let folder = project.or_else(home);
        let place = match folder
            .as_ref()
            .filter(|folder| Some(*folder) != home().as_ref())
        {
            Some(folder) => folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            None => "Home folder".into(),
        };
        self.list.push(Agent {
            id,
            kind,
            name,
            stage: Stage::Connecting,
            connects: false,
            folder,
            place,
            then,
        });
        (self.open, self.shown, self.wants_focus) = (true, Some(id), true);
    }

    pub fn start_again(&mut self, id: u32) {
        if let Some(agent) = self.list.iter_mut().find(|agent| agent.id == id) {
            agent.stage = Stage::Connecting;
            self.wants_focus = true;
        }
    }

    /// Closes a tab, or asks first if that would end something.
    pub fn close(&mut self, id: u32) {
        let agent = self.list.iter().find(|agent| agent.id == id);
        if agent.is_some_and(Agent::is_busy) {
            self.closing = Some(id);
        } else {
            self.end(id);
        }
    }

    pub fn end(&mut self, id: u32) {
        self.closing = self.closing.filter(|closing| *closing != id);
        let Some(place) = self.list.iter().position(|agent| agent.id == id) else {
            return;
        };
        self.list.remove(place);
        if self.shown == Some(id) {
            let next = self.list.get(place).or(self.list.last());
            self.shown = next.map(|agent| agent.id);
            self.wants_focus = self.shown.is_some();
        }
    }

    /// Call often, also while nothing is drawn: starts what was asked for, and notices what has ended.
    pub fn go_on(&mut self) {
        if let Some((terminal, since)) = &self.looking {
            let has_ended = terminal.activity() == Activity::Ended;
            if has_ended || since.elapsed() > PATIENCE {
                let text = terminal.text();
                if text.contains("found:all") {
                    self.found = Some(Found::read(&text));
                } else {
                    log::warn!(
                        "the shell did not say which agents there are: {}",
                        text.trim()
                    );
                }
                self.looking = None;
            }
        }
        if !self.need_server() {
            self.server = None;
        }
        let is_standalone = self.found.is_some_and(|found| found.standalone);
        for agent in &mut self.list {
            if let Stage::Runs(terminal) = &agent.stage
                && agent.then.is_some()
                && !terminal.text().trim().is_empty()
                && let Some(then) = agent.then.take()
            {
                terminal.write(format!("{then}\r").into_bytes());
            }
            if !matches!(agent.stage, Stage::Connecting) {
                continue;
            }
            if matches!(agent.kind, Kind::OpenCode | Kind::Shell) && self.looking.is_some() {
                // How it is started depends on what the shell says about it.
                continue;
            }
            let mut program = Program {
                folder: agent.folder.clone(),
                ..Default::default()
            };
            if self.server.is_none() {
                // Any port that is free, so that it also works in a second Maximus.
                let wake = self.wake.clone();
                let server =
                    mcp::key(None, true).and_then(|key| mcp::Server::start(0, key, move || wake()));
                match server {
                    Ok(server) => self.server = Some(server),
                    // A plain terminal is of use without it.
                    Err(error) if agent.kind == Kind::Shell => {
                        log::warn!("agents in the terminal can't connect: {error}");
                    }
                    Err(error) => {
                        agent.stage = Stage::Failed(error);
                        continue;
                    }
                }
            }
            let connection = self.server.as_ref().map(|server| Connection {
                address: &server.address,
                key: &server.key,
            });
            if let Some(connection) = connection
                && agent.kind == Kind::Shell
            {
                let folder = Preferences::file().map(|file| file.with_file_name("terminal"));
                let shell = shell();
                let done = match cfg!(windows) {
                    true => Err(std::io::ErrorKind::Unsupported.into()),
                    false => in_terminal(
                        &mut program,
                        &shell,
                        agent.id,
                        &connection,
                        is_standalone,
                        folder,
                    ),
                };
                agent.connects = done.is_ok();
                if let Err(error) = done {
                    log::warn!("agents in the terminal can't connect: {error}");
                }
            } else if let Some(connection) = connection {
                let (words, variables) = command(agent.kind, agent.id, &connection, is_standalone);
                let words: Vec<_> = words.iter().map(|word| quoted(word)).collect();
                program.command = Some(in_shell(words.join(" ")));
                program.variables = variables.into_iter().collect();
            }
            // It gets its real size as soon as it is drawn.
            let size = Size {
                columns: 54,
                lines: 48,
            };
            agent.stage = match Terminal::start(program, size, self.wake.clone()) {
                Ok(terminal) => Stage::Runs(terminal),
                Err(error) => Stage::Failed(error),
            };
        }
        // As everywhere, a terminal is gone when its shell is.
        let ended = self.list.iter().filter(|agent| {
            agent.kind == Kind::Shell
                && agent.terminal().is_some()
                && agent.activity() == Activity::Ended
        });
        for id in ended.map(|agent| agent.id).collect::<Vec<_>>() {
            self.end(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONNECTION: Connection = Connection {
        address: "http://127.0.0.1:47823/mcp",
        key: "secret",
    };

    #[test]
    fn the_key_is_in_no_command() {
        for kind in [Kind::Claude, Kind::Codex, Kind::OpenCode] {
            let (words, variables) = command(kind, 7, &CONNECTION, true);
            let words = words.join(" ");
            assert!(!words.contains("secret"), "{words}");
            assert!(variables.contains(&(KEY.to_string(), "secret".to_string())));
            let known = variables
                .iter()
                .map(|(_, value)| value.as_str())
                .chain([words.as_str()]);
            assert!(known.into_iter().any(|text| text.contains("/mcp?agent=7")));
        }
    }

    #[test]
    fn only_a_new_opencode_is_asked_to_stand_alone() {
        let old = command(Kind::OpenCode, 1, &CONNECTION, false).0;
        assert_eq!(old, ["opencode"]);
        let new = command(Kind::OpenCode, 1, &CONNECTION, true).0;
        assert_eq!(new, ["opencode", "--standalone"]);
    }

    /// Not a test: says what this program was started with, for the test below.
    #[test]
    fn what_was_handed_over() {
        for word in std::env::args() {
            println!("<{word}>");
        }
    }

    /// Runs the line that an agent is started with, with this program in its place. On Windows once
    /// more through a batch file, because npm installs them that way.
    #[test]
    fn a_shell_hands_over_every_word() {
        let program = std::env::current_exe().unwrap();
        let mut programs = vec![program.to_string_lossy().to_string()];
        let folder = std::env::temp_dir().join(format!("maximus-agents-{}", std::process::id()));
        if cfg!(windows) {
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join("agent.cmd");
            std::fs::write(&file, format!("@\"{}\" %*\r\n", programs[0])).unwrap();
            programs.push(file.to_string_lossy().to_string());
        }
        for program in programs {
            for kind in [Kind::Claude, Kind::Codex, Kind::OpenCode] {
                let (words, _) = command(kind, 1, &CONNECTION, true);
                let mut all = vec![program.clone()];
                let test = "agents::tests::what_was_handed_over";
                all.extend(["--exact", "--nocapture", test, "--"].map(String::from));
                all.extend_from_slice(&words[1..]);
                let line: Vec<_> = all.iter().map(|word| quoted(word)).collect();
                let program = Program {
                    command: Some(in_shell(line.join(" "))),
                    ..Default::default()
                };
                let size = Size {
                    columns: 500,
                    lines: 60,
                };
                let terminal = Terminal::start(program, size, Arc::new(|| {})).unwrap();
                let start = Instant::now();
                while terminal.activity() != Activity::Ended {
                    assert!(start.elapsed() < PATIENCE, "{}", terminal.text());
                    std::thread::sleep(Duration::from_millis(20));
                }
                for word in &words[1..] {
                    let said = terminal.text();
                    assert!(said.contains(&format!("<{word}>")), "{word}\n{said}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Claude Code would take a question, or a word such as `mcp`, for the file of a server.
    #[test]
    fn what_follows_claude_is_not_taken_for_a_server() {
        let words = command(Kind::Claude, 1, &CONNECTION, false).0;
        let servers = words.iter().position(|word| word == "--mcp-config");
        assert!(words[servers.unwrap() + 2].starts_with("--"));
    }

    /// What is typed into the terminal starts a stand-in for each agent, also if the person's own
    /// settings change the path and the name's meaning.
    #[cfg(unix)]
    #[test]
    fn agents_in_the_terminal_are_connected() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("maximus-typed-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        for name in ["claude", "codex", "opencode"] {
            let file = folder.join("bin").join(name);
            let says =
                "#!/bin/sh\nfor word; do echo \"<$word>\"; done\necho \"key:$MAXIMUS_KEY\"\n";
            std::fs::write(&file, says).unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        }
        let own = format!("export PATH=\"{}/bin:$PATH\"\n", folder.display());
        let aliased = format!("{own}alias claude='claude --own'\necho own:$MAXIMUS_ZDOTDIR:\n");
        std::fs::write(folder.join(".zshrc"), aliased).unwrap();
        std::fs::write(folder.join(".bash_profile"), &own).unwrap();
        std::fs::create_dir_all(folder.join(".config/fish")).unwrap();
        std::fs::write(folder.join(".config/fish/config.fish"), &own).unwrap();
        for shell in ["/bin/zsh", "/bin/bash", "/usr/bin/fish"] {
            if !std::path::Path::new(shell).exists() {
                continue;
            }
            let mut program = Program {
                command: Some((shell.into(), vec!["-l".into(), "-i".into()])),
                ..Default::default()
            };
            let home = folder.to_string_lossy().to_string();
            program.variables.insert("HOME".into(), home.clone());
            program
                .variables
                .insert("XDG_CONFIG_HOME".into(), format!("{home}/.config"));
            let files = Some(folder.join("terminal"));
            in_terminal(&mut program, shell, 7, &CONNECTION, true, files).unwrap();
            let size = Size {
                columns: 500,
                lines: 60,
            };
            let terminal = Terminal::start(program, size, Arc::new(|| {})).unwrap();
            let typed = "claude 'two words'; codex resume; opencode mcp; echo $OPENCODE_CONFIG_CONTENT; exit\r";
            terminal.write(typed.as_bytes().to_vec());
            let start = Instant::now();
            while terminal.activity() != Activity::Ended {
                assert!(start.elapsed() < PATIENCE, "{shell}: {}", terminal.text());
                std::thread::sleep(Duration::from_millis(20));
            }
            let said = terminal.text();
            for kind in [Kind::Claude, Kind::Codex] {
                for word in &command(kind, 7, &CONNECTION, false).0[1..] {
                    assert!(
                        said.contains(&format!("<{word}>")),
                        "{shell} {word}\n{said}"
                    );
                }
            }
            let rest = [
                "<two words>",
                "<resume>",
                "<--standalone>",
                "<mcp>",
                "key:secret",
                "{\"mcp\":",
            ];
            for word in rest {
                assert!(said.contains(word), "{shell} {word}\n{said}");
            }
            if shell == "/bin/zsh" {
                assert!(said.contains("<--own>") && said.contains("own::"), "{said}");
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_shell_says_what_is_installed() {
        let found = Found::read("Welcome!\nfound:claude\nfound:opencode\nfound:all\n");
        assert_eq!(found.agents, [true, false, true]);
        assert!(!found.standalone);
    }

    #[test]
    fn tabs_open_and_close() {
        let mut agents = Agents::new(false);
        agents.start(Kind::Claude, None, None);
        agents.start(Kind::Claude, None, None);
        assert!(agents.open && agents.need_server());
        let names: Vec<_> = agents.list.iter().map(|agent| agent.name.clone()).collect();
        assert_eq!(names, ["Claude Code", "Claude Code 2"]);
        agents.close(2);
        assert_eq!(agents.shown, Some(1));
        agents.close(1);
        assert_eq!(agents.shown, None);
        assert!(!agents.need_server());
    }

    /// Quitting asks first, and ends nothing while the question about unsaved changes can be cancelled.
    #[cfg(unix)]
    #[test]
    fn quitting_asks_while_one_works() {
        let mut editor = crate::editor::Editor::new(None, None);
        let wait = "while true; do echo; sleep 0.1; done";
        editor.agents.start(Kind::Shell, None, Some(wait.into()));
        let start = Instant::now();
        while !editor.agents.are_busy() {
            editor.agents.go_on();
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        editor.commands.push(Command::Quit);
        assert!(editor.run_commands().is_empty());
        assert_eq!(editor.agents.leaving.take(), Some(Command::Quit));
        editor.agents.may_end = true;
        editor.commands.push(Command::Quit);
        assert_eq!(editor.run_commands().len(), 1);
        assert_eq!(editor.agents.list.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_terminal_types_a_command_and_closes_when_it_ends() {
        let mut agents = Agents::new(true);
        agents.start(Kind::Shell, None, Some("exit".into()));
        let start = Instant::now();
        while !agents.list.is_empty() {
            agents.go_on();
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
