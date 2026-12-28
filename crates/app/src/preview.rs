//! A separate browser profile for the project's untrusted page.
use crate::system;
use base::{Value, fail, json, re};
use std::{path::Path, time::Duration};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::oneshot;
use webview2_com::{DownloadStartingEventHandler, LaunchingExternalUriSchemeEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, WebResourceRequestedEventHandler, Microsoft::Web::WebView2::Win32::*, take_pwstr};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, w};

pub const LABEL: &str = "project-preview";

fn local(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") &&
        matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) &&
        url.username().is_empty() && url.password().is_none()
}

pub fn address(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if raw.len() > 2048 || raw.chars().any(char::is_control) {
        return None;
    }
    Url::parse(raw).ok().filter(local).filter(|url| url.as_str().len() <= 2048)
}

pub fn terminal_link(terminals: &Value, project: &str) -> Option<Url> {
    terminals.as_array()?.iter().rev().filter(|t| t["project"] == project).find_map(|t| {
        let clean = re!(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))")
            .replace_all(t["buffer"].as_str()?, "");
        let matches = re!(r#"https?://[^\s<>"'\x00-\x1f]+"#).find_iter(&clean);
        matches.filter_map(Result::ok).filter_map(|m| address(m.as_str().trim_end_matches(['.', ',', ')', ';']))).last()
    })
}

fn pick(raw: &str, url: &Url, project: &str) -> Option<Value> {
    if raw.len() > 16_384 || !local(url) || url.as_str().len() > 2048 {
        return None;
    }
    let value: Value = serde_json::from_str(raw).ok()?;
    let selector = value["selector"].as_str()?;
    let text = value["text"].as_str()?;
    let width = value["width"].as_u64()?;
    let height = value["height"].as_u64()?;
    if selector.is_empty() || selector.chars().count() > 240 || selector.chars().any(char::is_control) ||
        text.chars().count() > 1000 || width > 1_000_000 || height > 1_000_000 {
        return None;
    }
    Some(json!({ "type": "pick", "project": project, "url": url.as_str(), "selector": selector,
        "text": text, "width": width, "height": height }))
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

pub async fn open(app: &AppHandle, data: &Path, url: Url) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        cancel_pick(&window);
        return window.navigate(url).and_then(|_| window.unminimize()).and_then(|_| window.set_focus()).map_err(|e| e.to_string());
    }
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External("about:blank".parse().unwrap()))
        .title("Project preview").inner_size(920.0, 720.0).visible(false)
        .data_directory(data.join("preview-webview")).incognito(true)
        .initialization_script_for_all_frames(include_str!("preview-page.js"))
        // The asset protocol is registered by Tauri even for an external webview.
        .on_web_resource_request(|_, response| {
            *response.status_mut() = tauri::http::StatusCode::FORBIDDEN;
            response.headers_mut().clear();
            *response.body_mut() = std::borrow::Cow::Borrowed(&[]);
        })
        .build().map_err(|e| e.to_string())?;
    if let Err(err) = configure(&window).await {
        let _ = window.destroy();
        return Err(err);
    }
    window.navigate(url).and_then(|_| window.show()).and_then(|_| window.set_focus())
        .inspect_err(|_| { let _ = window.destroy(); }).map_err(|e| e.to_string())
}

fn external(url: &Url) {
    if matches!(url.scheme(), "http" | "https") && url.username().is_empty() && url.password().is_none() {
        if url.scheme() == "https" { system::open_link(url); } else { system::open(url.as_str()); }
    }
}

async fn configure(window: &WebviewWindow) -> Result<(), String> {
    let (send, receive) = oneshot::channel();
    window.with_webview(move |view| {
        // SAFETY: with_webview runs on WebView2's owning UI thread. No remote document
        // is loaded until all the handlers are registered.
        let configured = || -> windows::core::Result<()> { unsafe {
            let controller = view.controller();
            controller.cast::<ICoreWebView2Controller4>()?.SetAllowExternalDrop(false)?;
            let core = controller.CoreWebView2()?;
            let settings = core.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
            let mut token = 0;
            core.add_NavigationStarting(&navigation(), &mut token)?;
            core.add_FrameNavigationStarting(&navigation(), &mut token)?;
            core.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args { args.SetCancel(true)?; }
                    Ok(())
                })), &mut token)?;
            core.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|core, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let mut clicked = BOOL(0);
                args.IsUserInitiated(&mut clicked)?;
                if clicked.as_bool() {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    if let Ok(url) = Url::parse(&uri) {
                        if local(&url) {
                            if let Some(core) = core { core.Navigate(&HSTRING::from(uri))?; }
                        } else {
                            external(&url);
                        }
                    }
                }
                Ok(())
            })), &mut token)?;
            core.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?; }
                Ok(())
            })), &mut token)?;
            core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetHandled(true)?; args.SetCancel(true)?; }
                Ok(())
            })), &mut token)?;
            let environment = core.cast::<ICoreWebView2_2>()?.Environment()?;
            let denied = environment.CreateWebResourceResponse(None, 403, w!("Forbidden"), w!(""))?;
            core.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)?;
            core.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                let url = Url::parse(&take_pwstr(uri));
                if !url.is_ok_and(|url| allowed_resource(&url)) {
                    args.SetResponse(&denied)?;
                }
                Ok(())
            })), &mut token)
        }};
        let _ = send.send(configured().map_err(|e| e.to_string()));
    }).map_err(|e| e.to_string())?;
    receive.await.map_err(|_| "Could not configure the preview.".to_string())?
}

/// What the page may load: never the app's own `*.localhost` protocols.
fn allowed_resource(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https" | "data" | "blob") &&
        !url.host_str().is_some_and(|host| host.trim_end_matches('.').ends_with(".localhost"))
}

fn navigation() -> ICoreWebView2NavigationStartingEventHandler {
    NavigationStartingEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: the event arguments are valid on this WebView2 callback thread.
        unsafe {
            args.SetCancel(true)?;
            let mut uri = PWSTR::null();
            args.Uri(&mut uri)?;
            let Ok(url) = Url::parse(&take_pwstr(uri)) else { return Ok(()) };
            if local(&url) {
                return args.SetCancel(false);
            }
            let (mut clicked, mut redirect) = (BOOL(0), BOOL(0));
            args.IsUserInitiated(&mut clicked)?;
            args.IsRedirected(&mut redirect)?;
            if clicked.as_bool() && !redirect.as_bool() {
                external(&url);
            }
        }
        Ok(())
    }))
}

async fn evaluate(window: &WebviewWindow, js: &'static str) -> Option<String> {
    let (send, receive) = oneshot::channel();
    let send = std::sync::Mutex::new(Some(send));
    window.eval_with_callback(js, move |raw| {
        if let Ok(mut send) = send.lock() && let Some(send) = send.take() {
            let _ = send.send((raw.len() <= 16_384).then_some(raw));
        }
    }).ok()?;
    tokio::time::timeout(Duration::from_secs(2), receive).await.ok()?.ok()?
}

pub fn cancel_pick(window: &WebviewWindow) {
    let _ = window.eval("window.__tessPreview?.('cancel')");
}

pub async fn wait_for_pick(window: &WebviewWindow, project: &str, armed: impl Fn() -> bool) -> Option<Value> {
    let source = window.url().ok().filter(local)?;
    evaluate(window, "window.__tessPreview?.('start')").await?;
    while armed() {
        tokio::time::sleep(Duration::from_millis(80)).await;
        if !armed() || window.url().ok().as_ref() != Some(&source) { return None; }
        let raw = evaluate(window, "window.__tessPreview?.('read')").await?;
        if raw == "\"waiting\"" { continue; }
        if armed() && window.url().ok().as_ref() == Some(&source) {
            return pick(&raw, &source, project);
        }
        return None;
    }
    None
}

pub fn invalid_address() -> Value {
    fail("Enter an http or https address on localhost, 127.0.0.1 or [::1].")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_parsed_loopback_addresses() {
        for good in ["http://localhost:5173", "https://127.0.0.1/ui", "http://[::1]:8000/"] {
            assert!(address(good).is_some(), "{good}");
        }
        for bad in ["http://localhost.example.com", "http://localhost@outside.test", "http://user@localhost",
            "http://tauri.localhost", "http://127.0.0.2", "file:///etc/passwd", "data:text/html,hi", "http://[::2]"] {
            assert!(address(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_apps_own_protocols_are_never_loaded() {
        for url in ["http://tauri.localhost/app.js", "http://ipc.localhost./call", "file:///c:/x", "tauri://localhost/"] {
            assert!(!allowed_resource(&Url::parse(url).unwrap()), "{url}");
        }
        for url in ["http://localhost:5173/a.js", "https://fonts.example.com/a.woff2", "data:image/png;base64,AA"] {
            assert!(allowed_resource(&Url::parse(url).unwrap()), "{url}");
        }
    }

    #[test]
    fn finds_a_printed_address_only_for_the_requested_project() {
        let terminals = json!([
            {"project":"one","buffer":"\u{1b}[32mLocal: http://localhost:5173/\u{1b}[0m\r\nhttp://localhost.evil/"},
            {"project":"two","buffer":"Local: (https://[::1]:8000/)\n"}
        ]);
        assert_eq!(terminal_link(&terminals, "one").unwrap().as_str(), "http://localhost:5173/");
        assert_eq!(terminal_link(&terminals, "two").unwrap().as_str(), "https://[::1]:8000/");
        assert!(terminal_link(&terminals, "other").is_none());
    }

    #[test]
    fn picks_have_bounded_typed_fields_and_a_native_address() {
        let url = address("http://localhost:8000").unwrap();
        let good = json!({"selector":"button","text":"a".repeat(1000),"width":0,"height":42,"url":"https://other.test"});
        assert_eq!(pick(&good.to_string(), &url, "demo").unwrap()["url"], url.as_str());
        for (field, bad) in [("text", json!("a".repeat(1001))), ("text", json!([])),
            ("selector", json!("a".repeat(241))), ("width", json!(-1)), ("height", json!("42")),
            ("height", json!(1_000_001))] {
            let mut value = good.clone();
            value[field] = bad;
            assert!(pick(&value.to_string(), &url, "demo").is_none(), "{field}");
        }
        assert!(pick(&" ".repeat(16_385), &url, "demo").is_none());
    }
}
