//! The Windows program around `bp-core`: one window, two calls, and events for the screen.

use std::sync::Arc;

use bp_core::{lyrics, App, Options};
use serde_json::Value;
use tauri::{Emitter, Manager, State, WindowEvent};

/// Every command and question from the interface.
#[tauri::command(async)]
fn call(app: State<'_, Arc<App>>, c: Value) -> Result<Value, String> {
    app.call(c)
}

/// The waveform picture of a track, as raw bytes.
#[tauri::command(async)]
fn wave(app: State<'_, Arc<App>>, path: String) -> tauri::ipc::Response {
    tauri::ipc::Response::new(app.wave(&path))
}

pub fn run() {
    let r = tauri::Builder::default()
        // Two copies would fight over the sound card; the second start shows the first window.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![call, wave])
        .setup(|t| {
            let handle = t.handle().clone();
            let data = t.path().app_local_data_dir()?;
            let (app, engine) = App::new(
                Options { data: Some(data), hardware: true, lyrics_server: lyrics::LRCLIB.into() },
                Arc::new(move |name, json| {
                    if let Ok(v) = serde_json::from_str::<Value>(&json) {
                        let _ = handle.emit(name, v);
                    }
                }),
            )?;
            if let Some(e) = engine {
                app.run(e);
            }
            t.manage(app);
            Ok(())
        })
        .on_window_event(|w, e| {
            if let WindowEvent::Destroyed = e {
                if let Some(a) = w.try_state::<Arc<App>>() {
                    a.close();
                }
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = r {
        eprintln!("BongPlayer could not start: {e}");
        std::process::exit(1);
    }
}
