//! `rag-studio.exe` (L10, ADR 0012): one window and a tray icon around
//! `rag-desktop-core`.
//!
//! The window loads only the files built into this program. It never shows a
//! Hub page: the person's browser does that, where they are signed in. The
//! page may call the commands below and nothing else of Tauri
//! (`capabilities/main.json`). Leaving the app ends this process alone: the
//! Hub is another machine's service, and each `rag-mcp.exe` belongs to the
//! AI that started it.

#![windows_subsystem = "windows"]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rag_bridge::store::Home;
use rag_desktop_core::pairing::PairState;
use rag_desktop_core::settings::SettingsStore;
use rag_desktop_core::sources::Agreed;
use rag_desktop_core::verify::Verified;
use rag_desktop_core::{ChatGptState, Desktop, HubHealth, HubReport, Overview, Problem, Tools};
use rag_sync::engine::UplinkView;
use rag_sync::graph::Relations;
use rag_sync::plan::Choice;
use rag_sync::{Preview, SourceKind};
use serde_json::Value;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const MAIN: &str = "main";
const TRAY: &str = "tray";

struct App {
    desktop: Arc<Desktop>,
    /// Without a tray icon a hidden window could not be found again.
    has_tray: AtomicBool,
}

type Reply<T> = Result<T, Problem>;

/// Runs work that waits for files, programs or the Hub away from the
/// window's threads.
async fn work<T: Send + 'static>(
    app: &State<'_, App>,
    job: impl FnOnce(&Desktop) -> Reply<T> + Send + 'static,
) -> Reply<T> {
    let desktop = Arc::clone(&app.desktop);
    tauri::async_runtime::spawn_blocking(move || job(&desktop))
        .await
        .map_err(|_| Problem::local("the work stopped unexpectedly"))?
}

// ------------------------------------------------------------- commands ----

#[tauri::command]
async fn overview(app: State<'_, App>) -> Reply<Overview> {
    work(&app, Desktop::overview).await
}

#[tauri::command]
async fn check_hub(
    app: State<'_, App>,
    address: String,
    ca_file: Option<String>,
) -> Reply<HubReport> {
    work(&app, move |d| d.check_hub(&address, ca_file.as_deref())).await
}

#[tauri::command]
async fn trust_hub(
    app: State<'_, App>,
    address: String,
    ca_file: Option<String>,
) -> Reply<HubReport> {
    work(&app, move |d| d.trust_hub(&address, ca_file.as_deref())).await
}

#[tauri::command]
async fn forget_hub(app: State<'_, App>, hub: String) -> Reply<()> {
    work(&app, move |d| d.forget_hub(&hub)).await
}

#[tauri::command]
async fn hub_health(app: State<'_, App>, hub: String) -> Reply<HubHealth> {
    work(&app, move |d| d.hub_health(&hub)).await
}

#[tauri::command]
async fn open_web(app: State<'_, App>, hub: String) -> Reply<()> {
    work(&app, move |d| d.open_web(&hub)).await
}

#[tauri::command]
async fn project_status(app: State<'_, App>, binding_id: String) -> Reply<Value> {
    work(&app, move |d| d.project_status(&binding_id)).await
}

#[tauri::command]
async fn start_pairing(
    app: State<'_, App>,
    hub: String,
    project_id: String,
    device_name: String,
    code: String,
) -> Reply<()> {
    work(&app, move |d| {
        d.start_pairing(&hub, &project_id, &device_name, &code)
    })
    .await
}

#[tauri::command]
fn pair_state(app: State<'_, App>) -> PairState {
    app.desktop.pair_state()
}

#[tauri::command]
fn cancel_pairing(app: State<'_, App>) {
    app.desktop.cancel_pairing();
}

#[tauri::command]
async fn preview_folder(
    app: State<'_, App>,
    binding_id: String,
    dir: String,
    name: String,
) -> Reply<Value> {
    work(&app, move |d| d.preview(&binding_id, &dir, &name)).await
}

#[tauri::command]
async fn connect_folder(
    app: State<'_, App>,
    binding_id: String,
    dir: String,
    name: String,
) -> Reply<Value> {
    work(&app, move |d| d.connect(&binding_id, &dir, &name)).await
}

#[tauri::command]
async fn verify_folder(app: State<'_, App>, binding_id: String, dir: String) -> Reply<Verified> {
    work(&app, move |d| d.verify(&binding_id, &dir)).await
}

#[tauri::command]
async fn disconnect_folder(app: State<'_, App>, binding_id: String, dir: String) -> Reply<Value> {
    work(&app, move |d| d.disconnect(&binding_id, &dir)).await
}

#[tauri::command]
async fn revoke(app: State<'_, App>, binding_id: String) -> Reply<Value> {
    work(&app, move |d| d.revoke(&binding_id)).await
}

#[tauri::command]
async fn chatgpt_state(
    app: State<'_, App>,
    hub: String,
    project_id: String,
) -> Reply<ChatGptState> {
    work(&app, move |d| d.chatgpt_state(&hub, &project_id)).await
}

#[tauri::command]
async fn set_close_to_tray(app: State<'_, App>, on: bool) -> Reply<()> {
    work(&app, move |d| d.set_close_to_tray(on)).await
}

// Folders that send drafts (L11).

#[tauri::command]
async fn sources(app: State<'_, App>) -> Reply<Vec<UplinkView>> {
    work(&app, Desktop::sources).await
}

#[tauri::command]
async fn start_source_pairing(
    app: State<'_, App>,
    hub: String,
    project_id: String,
    device_name: String,
    code: String,
) -> Reply<()> {
    work(&app, move |d| {
        d.start_source_pairing(&hub, &project_id, &device_name, &code)
    })
    .await
}

#[tauri::command]
async fn preview_source(
    app: State<'_, App>,
    kind: SourceKind,
    dir: String,
    prefix: Option<String>,
) -> Reply<Preview> {
    work(&app, move |d| {
        d.preview_source(kind, &dir, prefix.as_deref())
    })
    .await
}

#[tauri::command]
async fn related_files(
    app: State<'_, App>,
    root: String,
    folder: String,
    files: Vec<String>,
) -> Reply<Relations> {
    work(&app, move |d| d.related_files(&root, &folder, &files)).await
}

#[tauri::command]
async fn add_source(
    app: State<'_, App>,
    binding_id: String,
    kind: SourceKind,
    dir: String,
    prefix: Option<String>,
    agreed: Agreed,
) -> Reply<String> {
    work(&app, move |d| {
        d.add_source(&binding_id, kind, &dir, prefix.as_deref(), agreed)
    })
    .await
}

#[tauri::command]
async fn review_source(app: State<'_, App>, source_id: String) -> Reply<Preview> {
    work(&app, move |d| d.review_source(&source_id)).await
}

#[tauri::command]
async fn agree_source(app: State<'_, App>, source_id: String, agreed: Agreed) -> Reply<()> {
    work(&app, move |d| d.agree_source(&source_id, agreed)).await
}

#[tauri::command]
async fn decide_source_file(
    app: State<'_, App>,
    source_id: String,
    rel: String,
    choice: Choice,
) -> Reply<()> {
    work(&app, move |d| {
        d.decide_source_file(&source_id, &rel, choice)
    })
    .await
}

#[tauri::command]
async fn pause_source(app: State<'_, App>, source_id: String, paused: bool) -> Reply<()> {
    work(&app, move |d| d.pause_source(&source_id, paused)).await
}

#[tauri::command]
async fn check_source(app: State<'_, App>, source_id: String) -> Reply<()> {
    work(&app, move |d| d.check_source(&source_id)).await
}

#[tauri::command]
async fn remove_source(app: State<'_, App>, source_id: String) -> Reply<()> {
    work(&app, move |d| d.remove_source(&source_id)).await
}

#[tauri::command]
async fn disconnect_source(app: State<'_, App>, binding_id: String) -> Reply<bool> {
    work(&app, move |d| d.disconnect_source(&binding_id)).await
}

#[tauri::command]
async fn abandon_source(app: State<'_, App>, binding_id: String) -> Reply<()> {
    work(&app, move |d| d.abandon_source(&binding_id)).await
}

/// The person names one folder; its content is not read.
#[tauri::command]
async fn pick_folder(window: WebviewWindow) -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Chọn thư mục")
        .pick_folder()
        .await
        .map(|folder| folder.path().to_string_lossy().into_owned())
}

#[tauri::command]
async fn pick_ca_file(window: WebviewWindow) -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Chọn file CA của Hub")
        .add_filter("Chứng chỉ PEM", &["pem", "crt", "cer"])
        .pick_file()
        .await
        .map(|file| file.path().to_string_lossy().into_owned())
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

// --------------------------------------------------------------- window ----

/// The origin of the files built into this program (WebView2).
fn is_own_page(scheme: &str, host: Option<&str>) -> bool {
    (scheme == "http" && host == Some("tauri.localhost"))
        || (scheme == "tauri" && host == Some("localhost"))
}

/// The web view has no network. Its page and commands are answered inside
/// this program before the network; everything else goes to a proxy that is
/// not there. `on_navigation` alone is not enough: WebView2 sends the
/// request before it hears "no", and its own certificate warning may then
/// take the place of the page. The first switch is wry's default, which a
/// list of our own replaces.
const WEB_VIEW_SWITCHES: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
     --proxy-server=http://127.0.0.1:1 --proxy-bypass-list=<-loopback>";

/// Debug builds only: an automatic check does not take the keyboard away
/// from what the person at this computer is doing.
fn in_background() -> bool {
    cfg!(debug_assertions) && std::env::var_os("RAG_DESKTOP_TEST_BACKGROUND").is_some()
}

fn build_window(app: &AppHandle, desktop: &Desktop) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("RAG Studio")
        .inner_size(960.0, 720.0)
        .min_inner_size(480.0, 400.0)
        .focused(!in_background())
        // The page keeps nothing: no cache, cookie or storage outlives it.
        .incognito(true)
        .data_directory(desktop.dir().join("webview"))
        .additional_browser_args(WEB_VIEW_SWITCHES)
        .on_navigation(|url| is_own_page(url.scheme(), url.host_str()))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map(drop)
}

fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        if !in_background() {
            let _ = window.set_focus();
        }
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "show", "Mở RAG Studio", true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?,
        ],
    )?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .tooltip("RAG Studio")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app).map(drop)
}

fn open_desktop() -> Result<Desktop, Problem> {
    Ok(Desktop::new(
        SettingsStore::locate()?,
        Home::locate().map_err(Problem::local)?,
        Tools::system()?,
    ))
}

fn run() -> Result<(), String> {
    let desktop = Arc::new(open_desktop().map_err(|problem| problem.message)?);
    tauri::Builder::default()
        // First: a second start shows the window of the first and ends.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .manage(App {
            desktop: Arc::clone(&desktop),
            has_tray: AtomicBool::new(false),
        })
        .setup(move |app| {
            let handle = app.handle();
            let has_tray = build_tray(handle).is_ok();
            app.state::<App>()
                .has_tray
                .store(has_tray, Ordering::SeqCst);
            build_window(handle, &desktop)?;
            // Only here is it known that no other window of this app runs.
            let desktop = Arc::clone(&desktop);
            std::thread::spawn(move || desktop.start_sync());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.state::<App>();
                if app.has_tray.load(Ordering::SeqCst) && app.desktop.close_to_tray() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            overview,
            check_hub,
            trust_hub,
            forget_hub,
            hub_health,
            open_web,
            project_status,
            start_pairing,
            pair_state,
            cancel_pairing,
            preview_folder,
            connect_folder,
            verify_folder,
            disconnect_folder,
            revoke,
            chatgpt_state,
            set_close_to_tray,
            sources,
            start_source_pairing,
            preview_source,
            related_files,
            add_source,
            review_source,
            agree_source,
            decide_source_file,
            pause_source,
            check_source,
            remove_source,
            disconnect_source,
            abandon_source,
            pick_folder,
            pick_ca_file,
            quit,
        ])
        .run(tauri::generate_context!())
        .map_err(|error| error.to_string())
}

fn main() {
    if let Err(message) = run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("RAG Studio")
            .set_description(format!("Không mở được RAG Studio.\n\n{message}"))
            .show();
        std::process::exit(1);
    }
}
