#![windows_subsystem = "windows"]
//! The window, tray, dialogs and notifications around the engine.
mod phone;
mod preview;
mod shell;
mod system;

use base::{Value, agents::SUBAGENT_ARG, json};
use shell::{Msg, Sender};
use tauri::{Manager, RunEvent, State, WindowEvent, ipc::{InvokeBody, Request}};
use tokio::sync::oneshot;

async fn ask(to: &Sender, message: impl FnOnce(oneshot::Sender<Result<Value, String>>) -> Msg) -> Result<Value, String> {
    let (reply, answer) = oneshot::channel();
    to.send(message(reply)).map_err(|_| "Tesseract is closing.")?;
    answer.await.map_err(|_| "Invalid request".to_string())?
}
#[tauri::command]
async fn call(to: State<'_, Sender>, method: String, args: Vec<Value>) -> Result<Value, String> {
    ask(&to, |reply| Msg::Call { method, args, reply }).await
}
/// A header only holds plain letters, so `bridge.js` sends the name through `encodeURIComponent`.
fn file_name(header: &[u8]) -> Option<String> {
    percent_encoding::percent_decode(header).decode_utf8().ok().map(String::from)
}
#[tauri::command]
async fn attach(to: State<'_, Sender>, request: Request<'_>) -> Result<Value, String> {
    let name = request.headers().get("x-name").and_then(|n| file_name(n.as_bytes())).ok_or("Invalid request")?;
    let InvokeBody::Raw(data) = request.body() else { return Err("Invalid request".into()) };
    let data = data.clone();
    ask(&to, |reply| Msg::Attach { name, data, reply }).await
}
#[tauri::command]
fn closing(to: State<'_, Sender>, blocked: bool) {
    let _ = to.send(Msg::PageAnswered(blocked));
}
/// Opens Windows' own voice typing, which writes where the cursor is.
#[tauri::command]
fn dictate() -> Value {
    if system::voice_typing() { json!({ "ok": true }) } else { json!({ "ok": false, "error": "Could not open voice typing. Press Win+H." }) }
}
#[tauri::command]
fn window(window: tauri::WebviewWindow, action: String) -> Result<(), String> {
    match action.as_str() {
        "minimize" => window.minimize(),
        "maximize" if window.is_maximized().unwrap_or(false) => window.unmaximize(),
        "maximize" => window.maximize(),
        "close" => window.close(),
        _ => return Err("Invalid request".into()),
    }.map_err(|e| e.to_string())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A running task uses this program as its tool for starting other agents.
    if args.first().is_some_and(|a| a == SUBAGENT_ARG) {
        std::process::exit(engine::subagents::main(&args[1..]));
    }
    let (send, receive) = tokio::sync::mpsc::unbounded_channel();
    let mut builder = tauri::Builder::default();
    if !cfg!(feature = "checks") {
        let show = send.clone();
        builder = builder.plugin(tauri_plugin_single_instance::init(move |_, _, _| { let _ = show.send(Msg::Show); }));
    }
    let invoke: Box<tauri::ipc::InvokeHandler<tauri::Wry>> = Box::new(tauri::generate_handler![call, attach, closing, window, dictate]);
    let app = builder
        .manage::<Sender>(send.clone())
        .invoke_handler(move |request: tauri::ipc::Invoke<tauri::Wry>| {
            if request.message.webview_ref().label() != "main" {
                request.resolver.reject("This window has no app bridge.");
                return true;
            }
            invoke(request)
        })
        .setup(move |app| {
            shell::start(app.handle().clone(), app.state::<Sender>().inner().clone(), receive);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Tesseract could not start");
    app.run(move |_, event| match event {
        // The engine and tray outlive the window.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { api, .. }, .. } if label == "main" => {
            api.prevent_close();
            let _ = send.send(Msg::Close);
        }
        RunEvent::WindowEvent { label, event: WindowEvent::Focused(true), .. } if label == "main" => {
            let _ = send.send(Msg::Focus);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_attached_file_keeps_its_name() {
        assert_eq!(super::file_name(b"caf%C3%A9%20100%25%20(1).png").as_deref(), Some("caf\u{e9} 100% (1).png"));
        assert_eq!(super::file_name(b"%FF.png"), None);
    }
}
