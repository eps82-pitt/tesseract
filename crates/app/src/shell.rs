//! Everything around the window runs on the engine's own thread, in the order it happened.
//! The main thread only passes events on; Tauri carries out window calls from here.
use crate::{phone::{self, Phone}, preview, system};
use base::{Env, Value, agents::Agents, fail, js::{test, text, truthy}, json, re};
use engine::{Engine, Hooks, Options};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tauri::{AppHandle, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent}, webview::{Color, NewWindowResponse}};
use tokio::sync::{mpsc, oneshot};

type Reply = oneshot::Sender<Result<Value, String>>;
pub type Sender = mpsc::UnboundedSender<Msg>;
pub enum Msg {
    Call { method: String, args: Vec<Value>, reply: Reply },
    Attach { name: String, data: Vec<u8>, reply: Reply },
    Close,
    PageAnswered(bool),
    Show,
    Focus,
    Quit,
}
#[derive(Clone, Copy, PartialEq)]
enum Action { None, Tray, Stop, Restart }

struct Shell {
    app: AppHandle,
    to: Sender,
    engine: OnceCell<Rc<Engine>>,
    phone: OnceCell<Rc<Phone>>,
    data: PathBuf,
    action: Cell<Action>,
    /// The page refused to close and may still allow it with `closeNow`.
    blocked: Cell<bool>,
    asking: Cell<bool>,
    exiting: Cell<bool>,
    page: RefCell<Option<oneshot::Sender<bool>>>,
    theme: RefCell<String>,
    preview_project: RefCell<String>,
    preview_opening: Cell<bool>,
    pick_generation: Cell<u64>,
}

const BACKGROUND: Color = Color(0x16, 0x15, 0x14, 0xff);

fn is_settings_file(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    test(re!(r"(?i)\.json$"), &name) && !test(re!(r"(?i)^(?:\.env|\.?credentials|auth\.|accounts\.|tokens?\.)"), &name)
}

/// Ends all tasks before the app goes. Looks again afterwards, because one can start while the rest ends.
async fn ended_all(working: impl Fn() -> usize, stop: impl AsyncFn() -> bool) -> bool {
    for _ in 0..3 {
        if working() == 0 || !stop().await {
            break;
        }
    }
    working() == 0
}

pub fn start(app: AppHandle, to: Sender, mut receive: mpsc::UnboundedReceiver<Msg>) {
    std::thread::Builder::new().name("engine".into()).stack_size(8 * 1024 * 1024).spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        tokio::task::LocalSet::new().block_on(&rt, async move {
            let handle = app.clone();
            match Shell::new(app, to).await {
                Ok(shell) => while let Some(message) = receive.recv().await {
                    // Each message is its own task: a dialog must not hold up the others.
                    let shell = shell.clone();
                    tokio::task::spawn_local(async move { shell.handle(message).await });
                },
                Err(err) => {
                    rfd::AsyncMessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Tesseract")
                        .set_description(format!("Tesseract could not start.\n\n{err}")).show().await;
                    handle.exit(1);
                }
            }
        });
    }).expect("the engine thread");
}

impl Shell {
    async fn new(app: AppHandle, to: Sender) -> Result<Rc<Shell>, String> {
        let var = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|p| p.is_absolute());
        let checks = |key: &str| if cfg!(feature = "checks") { Some(var(key).expect("the checks need their own folders")) } else { None };
        let home = checks("TESS_TEST_HOME").or_else(|| app.path().home_dir().ok()).ok_or("Your home folder was not found.")?;
        // The folder of the Electron version, so tasks and settings stay.
        let data = checks("TESS_TEST_DATA").or_else(|| app.path().data_dir().ok().map(|d| d.join("Tesseract"))).ok_or("The app data folder was not found.")?;
        std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let packaged = !cfg!(debug_assertions) && !cfg!(feature = "checks");
        let installed = packaged && program.with_file_name("uninstall.exe").exists();
        let shell = Rc::new(Shell { app, to, engine: OnceCell::new(), phone: OnceCell::new(), data: data.clone(), action: Cell::new(Action::None), blocked: Cell::new(false),
            asking: Cell::new(false), exiting: Cell::new(false), page: RefCell::new(None), theme: RefCell::new(String::new()),
            preview_project: RefCell::new(String::new()), preview_opening: Cell::new(false), pick_generation: Cell::new(0) });
        let engine = Engine::new(Options {
            data, home, env: Env::current(), app_version: env!("CARGO_PKG_VERSION").into(), packaged, installed,
            exec_path: program.to_string_lossy().into_owned(), agents: None::<Agents>, hooks: shell.hooks(program.clone()),
        })?;
        let _ = shell.engine.set(engine.clone());
        engine.start().await;
        let settings = engine.settings();
        if packaged {
            system::open_at_login(truthy(&settings["openAtLogin"]), &program);
        }
        let (caller, looker, speaker) = (engine.clone(), engine.clone(), shell.app.clone());
        // The checks run beside the installed app, so they bring their own port and never go online.
        let port = if cfg!(feature = "checks") { std::env::var("TESS_TEST_PHONE").ok().and_then(|p| p.parse().ok()).unwrap_or(0) } else { phone::PORT };
        let _ = shell.phone.set(Phone::new(phone::Options {
            file: shell.data.join("phone.json"), port, add_on: (!cfg!(feature = "checks")).then(|| phone::AddOn::new(&shell.data)),
            call: Rc::new(move |method, args| { let engine = caller.clone(); Box::pin(async move { engine.call(&method, &args).await }) }),
            peek: Rc::new(move |id| looker.peek(id)),
            hear: Rc::new(move |pcm| {
                let app = speaker.clone();
                Box::pin(async move { tokio::task::spawn_blocking(move || crate::voice::hear(&app, &pcm)).await.unwrap_or_else(|e| Err(e.to_string())) })
            }),
        }));
        shell.tray().map_err(|e| e.to_string())?;
        if !truthy(&settings["startHidden"]) {
            shell.show().await;
        }
        Ok(shell)
    }
    fn engine(&self) -> &Rc<Engine> {
        self.engine.get().expect("set before anything can call")
    }
    fn window(&self) -> Option<WebviewWindow> {
        self.app.get_webview_window("main")
    }

    fn hooks(self: &Rc<Self>, program: PathBuf) -> Hooks {
        let weak = Rc::downgrade(self);
        macro_rules! hook {
            (|$this:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = weak.clone();
                Rc::new(move |$($arg),*| { let $this = weak.upgrade(); $body })
            }};
        }
        Hooks {
            update: hook!(|this, event| if let Some(this) = this { this.update(event) }),
            notify: hook!(|this, job| if let Some(this) = this { this.notify(job) }),
            window_open: hook!(|this| this.is_some_and(|t| t.window().is_some())),
            pick_folder: hook!(|this| Box::pin(async move {
                let picked = this?.dialog().pick_folder().await;
                picked.map(|f| f.path().to_path_buf())
            })),
            pick_files: hook!(|this| Box::pin(async move {
                let Some(this) = this else { return vec![] };
                this.dialog().pick_files().await.unwrap_or_default().iter().map(|f| f.path().to_path_buf()).collect()
            })),
            save_export: hook!(|this, body| Box::pin(async move {
                let Some(this) = this else { return Ok(false) };
                let picked = this.dialog().add_filter("Tesseract settings", &["json"]).set_file_name("Tesseract.json").save_file().await;
                let Some(file) = picked.map(|f| f.path().to_path_buf()).filter(|f| is_settings_file(f)) else { return Ok(false) };
                std::fs::write(file, body as String).map(|_| true).map_err(|e| e.to_string())
            })),
            read_import: hook!(|this| Box::pin(async move {
                let Some(this) = this else { return Ok(None) };
                let picked = this.dialog().add_filter("Tesseract settings", &["json"]).pick_file().await;
                let Some(file) = picked.map(|f| f.path().to_path_buf()).filter(|f| is_settings_file(f)) else { return Ok(None) };
                if !base::files::is_real_file(&file) || std::fs::metadata(&file).map_or(true, |m| m.len() > 4 * 1024 * 1024) {
                    return Err("Invalid settings file".to_string());
                }
                std::fs::read_to_string(file).map(Some).map_err(|e| e.to_string())
            })),
            open_folder: Rc::new(|folder: &str| system::open(folder)),
            login_item: Rc::new(move |on| system::open_at_login(on, &program)),
            close_now: hook!(|this| this.map_or_else(|| fail("The window cannot be closed."), |t| t.close_now())),
            restart: hook!(|this| if let Some(this) = this {
                this.action.set(Action::Restart);
                let _ = this.to.send(Msg::Close);
            }),
        }
    }
    fn dialog(&self) -> rfd::AsyncFileDialog {
        match self.window() {
            Some(window) => rfd::AsyncFileDialog::new().set_parent(&window),
            None => rfd::AsyncFileDialog::new(),
        }
    }

    async fn handle(self: Rc<Self>, message: Msg) {
        match message {
            Msg::Call { method, args, reply } => {
                let result = self.engine().call(&method, &args).await;
                let result = match result {
                    Ok(valid) if valid["ok"] == true && method == "preview" => Ok(self.preview(&args[0], valid).await),
                    Ok(valid) if valid["ok"] == true && method == "previewPick" => Ok(self.preview_pick(args[0] == true)),
                    Ok(valid) if valid["ok"] == true && method == "phone" => match self.phone.get() {
                        Some(phone) => Ok(phone.action(&args[0]).await),
                        None => Ok(fail("Tesseract is still starting. Try again.")),
                    },
                    other => other,
                };
                let _ = reply.send(result);
            }
            Msg::Attach { name, data, reply } => {
                let _ = reply.send(Ok(self.engine().attach(&name, &data)));
            }
            Msg::Close => self.close().await,
            Msg::PageAnswered(blocked) => {
                let waiting = self.page.borrow_mut().take();
                if let Some(waiting) = waiting {
                    let _ = waiting.send(blocked);
                }
            }
            Msg::Show => self.show().await,
            Msg::Focus => self.engine().recheck().await,
            Msg::Quit => self.quit().await,
        }
    }

    async fn preview(&self, input: &Value, valid: Value) -> Value {
        let project = text(input, "project");
        let raw = text(input, "url");
        if raw.is_empty() {
            let suggested = preview::terminal_link(&valid["terminals"], project);
            let open = self.app.get_webview_window(preview::LABEL).is_some() && *self.preview_project.borrow() == project;
            return json!({ "ok": true, "suggested": suggested.map(|url| url.to_string()), "open": open });
        }
        let Some(url) = preview::address(raw) else { return preview::invalid_address() };
        if self.window().is_none() || self.exiting.get() || self.preview_opening.replace(true) {
            return fail("The preview cannot open right now.");
        }
        let generation = self.next_pick();
        let address = url.to_string();
        let result = preview::open(&self.app, &self.data, url).await;
        self.preview_opening.set(false);
        if self.pick_generation.get() != generation || self.window().is_none() || self.exiting.get() {
            preview::close(&self.app);
            return fail("The preview was closed.");
        }
        if result.is_err() {
            return fail("Could not open the preview.");
        }
        self.preview_project.replace(project.to_string());
        json!({ "ok": true, "url": address })
    }

    fn next_pick(&self) -> u64 {
        let next = self.pick_generation.get().wrapping_add(1);
        self.pick_generation.set(next);
        next
    }

    fn preview_pick(self: &Rc<Self>, on: bool) -> Value {
        if self.preview_opening.get() {
            return fail("Wait for the preview to open.");
        }
        let Some(window) = self.app.get_webview_window(preview::LABEL) else {
            return fail("Open the preview first.");
        };
        let generation = self.next_pick();
        if !on {
            preview::cancel_pick(&window);
            return json!({ "ok": true });
        }
        let this = self.clone();
        let project = self.preview_project.borrow().clone();
        let _ = window.set_focus();
        tokio::task::spawn_local(async move {
            let armed = || this.pick_generation.get() == generation;
            let picked = preview::wait_for_pick(&window, &project, armed).await;
            if armed() {
                this.next_pick();
                preview::cancel_pick(&window);
                if let Some(main) = this.window() {
                    if picked.is_some() { let _ = main.set_focus(); }
                    this.update(picked.unwrap_or_else(|| json!({ "type": "pick-cancelled" })));
                }
            }
        });
        json!({ "ok": true })
    }

    fn close_preview(&self) {
        self.next_pick();
        preview::close(&self.app);
    }

    fn update(&self, event: Value) {
        if text(&event, "type") == "state" {
            self.apply_theme();
        }
        if let Some(phone) = self.phone.get() {
            phone.update(&event);
        }
        if let Some(window) = self.window() {
            let _ = window.eval(format!("window.__mcUpdate?.({event})"));
        }
    }
    fn wanted_theme(&self) -> Option<Theme> {
        match text(&self.engine.get()?.settings(), "theme") {
            "dark" => Some(Theme::Dark),
            "light" => Some(Theme::Light),
            _ => None,
        }
    }
    fn apply_theme(&self) {
        let theme = self.wanted_theme();
        let name = format!("{theme:?}");
        if self.theme.replace(name.clone()) != name {
            if let Some(window) = self.window() {
                let _ = window.set_theme(theme);
            }
        }
    }
    fn notify(&self, job: Value) {
        let title = match text(&job, "status") {
            "done" => "Task finished",
            "failed" => "Task failed",
            "needs-you" => "Your input is needed",
            "warning" => "Usage limit warning",
            _ => return,
        };
        let looking = self.window().is_some_and(|w| w.is_focused().unwrap_or(false));
        // An open window nobody sits at has not told anyone.
        if let Some(phone) = self.phone.get().filter(|_| !looking || system::idle_seconds() >= 60) {
            phone.notify(title, &job);
        }
        if looking {
            return;
        }
        let to = self.to.clone();
        system::notify(&format!("Tesseract · {title}"), text(&job, "title"), truthy(&job["silent"]), move || { let _ = to.send(Msg::Show); });
    }

    fn tray(&self) -> tauri::Result<()> {
        let menu = Menu::with_items(&self.app, &[&MenuItem::with_id(&self.app, "show", "Show Tesseract", true, None::<&str>)?,
            &MenuItem::with_id(&self.app, "quit", "Quit", true, None::<&str>)?])?;
        let (clicked, chosen) = (self.to.clone(), self.to.clone());
        let mut tray = TrayIconBuilder::with_id("main").tooltip("Tesseract").menu(&menu).show_menu_on_left_click(false)
            .on_tray_icon_event(move |_, event| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    let _ = clicked.send(Msg::Show);
                }
            })
            .on_menu_event(move |_, event| {
                let _ = chosen.send(if event.id() == "quit" { Msg::Quit } else { Msg::Show });
            });
        if let Some(icon) = self.app.default_window_icon() {
            tray = tray.icon(icon.clone());
        }
        tray.build(&self.app)?;
        Ok(())
    }

    async fn show(&self) {
        if self.exiting.get() {
            return;
        }
        if let Some(window) = self.window() {
            if window.is_minimized().unwrap_or(false) {
                let _ = window.unminimize();
            }
            let _ = window.show();
            let _ = window.set_focus();
        } else if let Err(err) = self.create_window() {
            rfd::AsyncMessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Tesseract")
                .set_description(format!("The window could not open.\n\n{err}")).show().await;
        }
    }
    fn create_window(&self) -> tauri::Result<()> {
        let methods = serde_json::to_string(engine::METHODS)?;
        // Memory: a small page heap, and plain drawing, which this quiet interface does not need the graphics card for.
        let mut args = String::from("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion \
            --disable-gpu --js-flags=\"--optimize-for-size --max-semi-space-size=1\"");
        if let (true, Ok(port)) = (cfg!(feature = "checks"), std::env::var("TESS_TEST_PORT")) {
            args += &format!(" --remote-debugging-port={port}");
        }
        let window = WebviewWindowBuilder::new(&self.app, "main", WebviewUrl::App("index.html".into()))
            .title("Tesseract").inner_size(1360.0, 860.0).min_inner_size(760.0, 560.0).center()
            // The page draws the title bar, see ui/window.js.
            .decorations(false).shadow(true).background_color(BACKGROUND).theme(self.wanted_theme())
            .data_directory(self.data.join("webview")).additional_browser_args(&args)
            // The page handles dropped files itself.
            .disable_drag_drop_handler()
            .initialization_script(include_str!("bridge.js").replace("__METHODS__", &methods))
            .on_navigation(|url| {
                let own = url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost");
                if !own {
                    system::open_link(url);
                }
                own
            })
            .on_new_window(|url, _| {
                system::open_link(&url);
                NewWindowResponse::Deny
            })
            .build()?;
        system::quiet_browser(&window);
        window.set_focus()
    }

    /// Asks the page, which may hold unsaved text. A page that does not answer cannot keep the window open.
    async fn page_allows(&self) -> bool {
        let Some(window) = self.window() else { return true };
        let (send, receive) = oneshot::channel();
        *self.page.borrow_mut() = Some(send);
        if window.eval("window.__mcClosing()").is_err() {
            return true;
        }
        match tokio::time::timeout(Duration::from_secs(5), receive).await {
            Ok(Ok(blocked)) => !blocked,
            // A second click on Close replaced this question.
            Ok(Err(_)) => false,
            Err(_) => true,
        }
    }
    async fn close(&self) {
        if self.window().is_none() || self.exiting.get() {
            return;
        }
        if self.action.get() == Action::None || self.blocked.get() {
            self.blocked.set(false);
            self.action.set(Action::None);
            if self.engine().running() > 0 {
                match text(&self.engine().settings(), "closeAction") {
                    "tray" => self.action.set(Action::Tray),
                    "quit" => self.action.set(Action::Stop),
                    _ => if !self.choose_action().await { return },
                }
            }
        }
        if self.page_allows().await {
            self.finish_close().await;
        } else {
            self.blocked.set(true);
        }
    }
    /// False when the user cancelled, or is still deciding in an earlier question.
    async fn choose_action(&self) -> bool {
        const BUTTONS: [&str; 3] = ["Keep running in tray", "Stop them and quit", "Cancel"];
        if self.asking.replace(true) {
            return false;
        }
        let mut dialog = rfd::AsyncMessageDialog::new().set_level(rfd::MessageLevel::Warning).set_title("Tasks or updates are still running")
            .set_description("Keep Tesseract in the tray to let them finish, or stop them and quit.")
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom(BUTTONS[0].into(), BUTTONS[1].into(), BUTTONS[2].into()));
        if let Some(window) = self.window() {
            dialog = dialog.set_parent(&window);
        }
        let answer = dialog.show().await;
        self.asking.set(false);
        self.action.set(match answer {
            rfd::MessageDialogResult::Custom(b) if b == BUTTONS[0] => Action::Tray,
            rfd::MessageDialogResult::Custom(b) if b == BUTTONS[1] => Action::Stop,
            rfd::MessageDialogResult::Yes => Action::Tray,
            rfd::MessageDialogResult::No => Action::Stop,
            _ => return false,
        });
        true
    }
    fn close_now(self: &Rc<Self>) -> Value {
        if self.window().is_none() || !self.blocked.replace(false) {
            return fail("There is no pending close request.");
        }
        let this = self.clone();
        tokio::task::spawn_local(async move {
            // A waiting task can start while the page asks about unsaved text.
            if this.engine().running() > 0 && this.action.get() == Action::None {
                match text(&this.engine().settings(), "closeAction") {
                    "tray" => this.action.set(Action::Tray),
                    "quit" => this.action.set(Action::Stop),
                    _ => if !this.choose_action().await { return },
                }
            }
            this.finish_close().await;
        });
        json!({ "ok": true })
    }
    /// The window goes; the app follows unless it should stay in the tray.
    async fn finish_close(&self) {
        self.close_preview();
        if let Some(window) = self.window() {
            let _ = window.destroy();
        }
        let choice = self.action.replace(Action::None);
        self.blocked.set(false);
        if choice == Action::Tray {
            return;
        }
        // Only stop tasks after the page allowed closing, including any unsaved edits. One can also have started since the user chose.
        if !ended_all(|| self.engine().working(), async || self.engine().stop_all().await).await {
            rfd::AsyncMessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("Tasks still running")
                .set_description("Could not stop all tasks. Try again before quitting.").show().await;
            return self.show().await;
        }
        self.exit(choice == Action::Restart).await;
    }
    async fn quit(&self) {
        if self.exiting.get() {
            return;
        }
        let (running, open) = (self.engine().running() > 0, self.window().is_some());
        let choice = text(&self.engine().settings(), "closeAction").to_string();
        if !open && !running {
            return self.exit(false).await;
        }
        if !open && ["tray", "quit"].contains(&choice.as_str()) {
            self.action.set(Action::Stop);
            return self.finish_close().await;
        }
        if !open {
            self.show().await;
        } else if running && choice == "tray" {
            self.action.set(Action::Stop);
        }
        self.close().await;
    }
    async fn exit(&self, relaunch: bool) {
        if self.exiting.replace(true) {
            return;
        }
        self.close_preview();
        if let Some(phone) = self.phone.get() {
            phone.close().await;
        }
        let update = self.engine().update_file();
        self.engine().close();
        // Windows does not send this while shutting down, so an install is never cut off by that.
        if let Some(installer) = update {
            let mut command = std::process::Command::new(installer);
            command.args(["/S", "/UPDATE"]);
            if relaunch {
                command.arg("/R");
            }
            if let Err(err) = command.spawn() {
                eprintln!("Could not start the update: {err}");
            }
        }
        self.app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_ends_before_the_app_does() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        // How many run at first and after each stop, whether stopping works, whether the app may go, and how often it stopped.
        for (left, works, may_go, stops) in [(vec![0], true, true, 0), (vec![2, 0], true, true, 1), (vec![1, 1, 0], true, true, 2),
            (vec![1, 1], false, false, 1), (vec![1, 0], false, true, 1), (vec![1, 1, 1, 1], true, false, 3)] {
            let count = Cell::new(0);
            let result = rt.block_on(ended_all(|| left[count.get()], async || { count.set(count.get() + 1); works }));
            assert_eq!((result, count.get()), (may_go, stops), "{left:?}");
        }
    }
}
