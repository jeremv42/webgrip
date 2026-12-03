// WebGrip desktop shell. The API server (the webgrip-server crate) runs inside this process, on Tauri's tokio runtime,
// on a free port of 127.0.0.1; the window shows the same SPA as the web version, served by that server. The window has
// no access to Tauri's IPC: it is a plain web page.
//
// No password: each launch makes a random token, which the window trades for the session cookie through
// /api/desktop-login (see webgrip_server::desktop).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::OnceLock;
use tauri::webview::DownloadEvent;
use tauri::{Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

// Shows an error on the start page
fn show_error(window: &WebviewWindow, message: &str) {
    let text = serde_json::to_string(message).unwrap_or_default();
    let _ = window.eval(format!(
        "(() => {{ const s = document.getElementById('status'); \
         if (s) {{ s.className = 'error'; s.textContent = {text} }} else alert({text}) }})()"
    ));
}

// Where a download is saved: the Downloads folder, under a name not taken yet ("name (2).sql")
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap()
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            // Origin of the server once known: the window may only show it (or the start page).
            let origin: Arc<OnceLock<String>> = Arc::default();
            let allowed = origin.clone();
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("WebGrip")
                .inner_size(1400.0, 900.0)
                .min_inner_size(800.0, 500.0)
                .on_navigation(move |url: &Url| {
                    url.scheme() == "tauri"
                        || url.host_str() == Some("tauri.localhost")
                        || allowed.get().is_some_and(|o| url.origin().ascii_serialization() == *o)
                })
                // database exports (GET /api/exports/…) go to the Downloads folder
                .on_download(|webview, event| {
                    if let DownloadEvent::Requested { destination, .. } = event {
                        let name = destination.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "export.sql".into());
                        match webview.path().download_dir() {
                            Ok(dir) => *destination = free_path(&dir, &name),
                            Err(_) => return false,
                        }
                    }
                    true
                })
                .build()?;

            let data_dir = app.path().app_data_dir()?;
            let dist = app.path().resource_dir()?.join("dist");
            tauri::async_runtime::spawn(async move {
                match webgrip_server::desktop::start(&data_dir, &dist).await {
                    Ok(server) => {
                        let _ = origin.set(format!("http://127.0.0.1:{}", server.port));
                        match Url::parse(&server.login_url) {
                            Ok(url) => {
                                let _ = window.navigate(url);
                            }
                            Err(e) => show_error(&window, &format!("Bad server address: {e}")),
                        }
                    }
                    Err(e) => show_error(&window, &format!("The WebGrip server could not start.\n\n{e}")),
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while starting WebGrip");
}
