use crate::terminals::{Command, Pty, Terminals};
use crate::{Later, Update};
use base::js::{test, text};
use base::proc::{launch, system32};
use base::{Env, Value, agents::find_cli, fail, is_ok, json, re};
use base64::{Engine, prelude::BASE64_STANDARD};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct ShellApp {
    pub id: &'static str,
    pub name: &'static str,
    pub file: PathBuf,
    pub args: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct Editor {
    pub id: &'static str,
    pub name: &'static str,
    /// None only for File Explorer.
    pub file: Option<PathBuf>,
}
/// The shells and editors on this computer.
#[derive(Clone, Debug, Default)]
pub struct Detected {
    pub shells: Vec<ShellApp>,
    pub editors: Vec<Editor>,
}

fn is_batch(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd"))
}

pub fn detect(env: &Env) -> Detected {
    let programs: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| env.get(k)).map(PathBuf::from).collect();
    let apps = env.get("LOCALAPPDATA").map(|p| Path::new(p).join("Programs"));
    let existing = |files: Vec<PathBuf>| files.into_iter().find(|f| f.is_file());
    let installed = |name: &str| find_cli(name, env);
    let mut found = Detected::default();
    let mut shell = |id, name, file: Option<PathBuf>, arg: &str| {
        if let Some(file) = file.filter(|f| !is_batch(f)) {
            found.shells.push(ShellApp { id, name, file, args: vec![arg.into()] });
        }
    };
    shell("powershell", "Windows PowerShell", existing(vec![system32(env, "WindowsPowerShell").join("v1.0").join("powershell.exe")])
        .or_else(|| installed("powershell")), "-NoLogo");
    shell("pwsh", "PowerShell 7", installed("pwsh")
        .or_else(|| existing(programs.iter().map(|p| p.join("PowerShell").join("7").join("pwsh.exe")).collect())), "-NoLogo");
    shell("cmd", "Command Prompt", existing(vec![system32(env, "cmd.exe")]).or_else(|| installed("cmd")), "/d");
    let mut git_roots: Vec<PathBuf> = programs.iter().chain(&apps).map(|p| p.join("Git")).collect();
    if let Some(root) = installed("git").as_deref().and_then(Path::parent).and_then(Path::parent) {
        git_roots.push(root.into());
    }
    shell("bash", "Git Bash", existing(git_roots.iter().map(|p| p.join("bin").join("bash.exe")).collect()), "-i");
    let mut editor = |id, name, file: Option<PathBuf>| {
        if file.is_some() || id == "explorer" {
            found.editors.push(Editor { id, name, file });
        }
    };
    editor("vscode", "VS Code", installed("code")
        .or_else(|| existing(apps.iter().chain(&programs).map(|p| p.join("Microsoft VS Code").join("Code.exe")).collect())));
    editor("cursor", "Cursor", installed("cursor")
        .or_else(|| existing(apps.iter().map(|p| p.join("cursor").join("Cursor.exe")).collect())));
    let mut studio = vec![];
    for base in &programs {
        // Visual Studio is optional.
        let mut versions: Vec<PathBuf> = std::fs::read_dir(base.join("Microsoft Visual Studio")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        versions.sort();
        for version in versions.iter().rev() {
            studio.extend(["Community", "Professional", "Enterprise", "Preview"]
                .map(|edition| version.join(edition).join("Common7").join("IDE").join("devenv.exe")));
        }
    }
    editor("visualstudio", "Visual Studio", installed("devenv").or_else(|| existing(studio)));
    editor("explorer", "File Explorer", None);
    found
}

pub struct DesktopOptions {
    /// For tools Tesseract starts itself.
    pub env: Env,
    /// For shells and editors, as the user has it.
    pub user_env: Env,
    pub data: PathBuf,
    pub detected: Detected,
    pub update: Update,
    /// None for real consoles.
    pub pty: Option<Rc<dyn Pty>>,
    /// Shows a folder in File Explorer. Answers with an error, or "".
    pub open_folder: Rc<dyn Fn(String) -> Later<String>>,
}
pub struct Desktop {
    env: Env,
    user_env: Env,
    data: PathBuf,
    open_folder: Rc<dyn Fn(String) -> Later<String>>,
    pub detected: Detected,
    pub terminals: Rc<Terminals>,
}

/// The command to run a tool in a console.
fn console_command(file: &Path, args: &[String], mut env: Env) -> Result<Command, String> {
    if !(cfg!(windows) && is_batch(file)) {
        return Ok(Command { file: file.into(), args: args.to_vec(), env: Some(env), ..Default::default() });
    }
    // The same line as base::proc::prepare, but portable-pty writes \" for a quote, which cmd.exe does not understand.
    // So the finished line travels in a variable. cmd.exe expands it once, before it looks at quotes and &.
    let mut line = format!("\"{}\"", file.display());
    for (i, arg) in args.iter().enumerate() {
        let dynamic = i > 0 && ["--model", "-m", "--effort", "--resume", "--user"].contains(&args[i - 1].as_str());
        if !dynamic && test(re!(r"^[A-Za-z0-9_.='-]+$"), arg) {
            line += &format!(" {arg}");
        } else if arg.contains(['"', '\r', '\n', '\0']) {
            return Err("Invalid command argument".into());
        } else {
            line += &format!(" \"{arg}\"");
        }
    }
    let file = system32(&env, "cmd.exe");
    env.set("MC_LINE", line);
    Ok(Command { file, args: ["/d", "/v:off", "/s", "/c", "%MC_LINE%"].map(String::from).into(), env: Some(env), ..Default::default() })
}

impl Desktop {
    pub fn new(options: DesktopOptions) -> Rc<Self> {
        let DesktopOptions { env, user_env, data, detected, update, pty, open_folder } = options;
        let terminals = Terminals::new(user_env.clone(), update, pty);
        Rc::new(Desktop { env, user_env, data, open_folder, detected, terminals })
    }

    /// Runs an update or a sign-in in a terminal tab. `extra` is added to the environment.
    pub fn interactive(&self, file: Option<&Path>, args: &[String], extra: &Env, title: &str, on_exit: Rc<dyn Fn(i64)>) -> Value {
        let Some(file) = file.filter(|f| f.is_absolute()) else { return fail("That tool is not installed.") };
        match console_command(file, args, self.env.with(extra).clean()) {
            Ok(command) => self.terminals.term_open(&json!({ "project": self.data.to_string_lossy(), "cols": 100, "rows": 28 }),
                &Command { name: title.into(), on_exit: Some(on_exit), ..command }),
            Err(e) => fail(e),
        }
    }

    pub async fn open_in(&self, project: &str, target: &str) -> Value {
        let Some(editor) = self.detected.editors.iter().find(|e| e.id == target) else { return fail("Choose an installed application.") };
        let Some(file) = &editor.file else {
            let error = (self.open_folder)(project.into()).await;
            return if error.is_empty() { json!({ "ok": true }) } else { fail(error) };
        };
        let Ok(mut running) = launch(file, &[".".into()], Path::new(project), &self.user_env) else {
            return fail("Could not open this application.");
        };
        running.stdin.end();
        tokio::task::spawn_local(async move {
            let (mut out, mut err) = (tokio::io::sink(), tokio::io::sink());
            let _ = tokio::join!(tokio::io::copy(&mut running.stdout, &mut out), tokio::io::copy(&mut running.stderr, &mut err));
            let _ = running.child.wait().await;
        });
        json!({ "ok": true })
    }

    /// `{project, cols, rows, shell?, run?}` with the user's settings.
    pub fn term_open(&self, input: &Value, settings: &Value) -> Value {
        let requested = if input["shell"].is_null() { &settings["shell"] } else { &input["shell"] };
        let run = input["run"] == true;
        let command = text(&settings["projects"][text(input, "project")], "runCommand");
        if run && command.is_empty() {
            return fail("Set a run command for this project first.");
        }
        let shells = &self.detected.shells;
        let Some(shell) = shells.iter().find(|s| requested == s.id) else { return fail("Choose an installed shell.") };
        let powershell = shells.iter().find(|s| s.id == "powershell" || s.id == "pwsh");
        let typed = match (shell.id, powershell) {
            ("cmd", None) if run => return fail("A PowerShell installation is needed to run saved commands from Command Prompt."),
            ("cmd", Some(powershell)) => {
                let bytes: Vec<u8> = command.encode_utf16().flat_map(u16::to_le_bytes).collect();
                format!("\"{}\" -NoProfile -EncodedCommand {}", powershell.file.display(), BASE64_STANDARD.encode(bytes))
            }
            _ => command.into(),
        };
        let result = self.terminals.term_open(input,
            &Command { file: shell.file.clone(), args: shell.args.clone(), name: shell.name.into(), ..Default::default() });
        if is_ok(&result) && run {
            self.terminals.term_input(&json!({ "id": result["id"], "data": typed + "\r" }));
        }
        result
    }

    pub fn working(&self) -> usize {
        self.terminals.working()
    }
    pub fn close(&self) {
        self.terminals.close();
    }
}
