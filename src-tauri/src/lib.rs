mod auth;
mod config;
mod models;
mod providers;

use crate::models::{AppConfig, BuiltinProviderSettings, MiniBarPosition, UsageDashboardPayload};
use reqwest::Client;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Listener, LogicalSize, Manager, PhysicalPosition, State, WindowEvent,
};
use tokio::sync::RwLock;

struct AppState {
    config: Arc<RwLock<AppConfig>>,
    cache: Arc<RwLock<Option<UsageDashboardPayload>>>,
    refreshing: Arc<AtomicBool>,
    client: Client,
}

fn position_popover_bottom_right(app: &AppHandle) {
    let Some(win) = app.get_webview_window("popover") else {
        return;
    };
    if let Ok(Some(monitor)) = win.current_monitor().or_else(|_| win.primary_monitor()) {
        let work = monitor.work_area();
        let size = win.outer_size().unwrap_or(tauri::PhysicalSize {
            width: 420,
            height: 620,
        });
        let margin = 12i32;
        let x = work.position.x + work.size.width as i32 - size.width as i32 - margin;
        let y = work.position.y + work.size.height as i32 - size.height as i32 - margin - 46;
        let _ = win.set_position(PhysicalPosition::new(
            x.max(work.position.x),
            y.max(work.position.y),
        ));
    }
}

fn position_minibar_default(app: &AppHandle, saved: Option<&MiniBarPosition>) {
    let Some(win) = app.get_webview_window("minibar") else {
        return;
    };
    if let Some(pos) = saved {
        let _ = win.set_position(PhysicalPosition::new(pos.x, pos.y));
        return;
    }
    if let Ok(Some(monitor)) = win.current_monitor().or_else(|_| win.primary_monitor()) {
        let work = monitor.work_area();
        let size = win.outer_size().unwrap_or(tauri::PhysicalSize {
            width: 380,
            height: 42,
        });
        let margin = 12i32;
        let x = work.position.x + work.size.width as i32 - size.width as i32 - margin;
        let y = work.position.y + work.size.height as i32 - size.height as i32 - 4;
        let _ = win.set_position(PhysicalPosition::new(
            x.max(work.position.x),
            y.max(work.position.y),
        ));
    }
}

fn toggle_popover_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("popover") {
        let visible = win.is_visible().unwrap_or(false);
        if visible {
            let _ = win.hide();
        } else {
            position_popover_bottom_right(app);
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

fn format_tray_tooltip(payload: &UsageDashboardPayload) -> String {
    let mut lines = vec!["TokenBar — AI Agent Quotas".to_string()];
    for p in payload.providers.iter().filter(|p| p.pinned_in_minibar).take(5) {
        let h5 = p
            .five_hour
            .as_ref()
            .and_then(|w| w.used_percent)
            .map(|v| format!("5h:{:.0}%", v))
            .unwrap_or_else(|| "5h:--".to_string());
        let w7 = p
            .weekly
            .as_ref()
            .and_then(|w| w.used_percent)
            .map(|v| format!("7d:{:.0}%", v))
            .unwrap_or_else(|| "7d:--".to_string());
        lines.push(format!("{} {} | {}", p.short_name, h5, w7));
    }
    lines.join("\n")
}

fn update_tray_tooltip(app: &AppHandle, payload: &UsageDashboardPayload) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(format_tray_tooltip(payload)));
    }
}

fn sync_pin_flags_in_payload(payload: &mut UsageDashboardPayload, cfg: &AppConfig) {
    for p in &mut payload.providers {
        if let Some(b) = cfg.builtins.get(&p.id) {
            p.pinned_in_minibar = b.pinned_in_minibar;
        } else if let Some(c) = cfg.custom_providers.iter().find(|c| c.id == p.id) {
            p.pinned_in_minibar = c.pinned_in_minibar;
        }
    }
}

async fn perform_refresh(app: &AppHandle, state: &AppState) -> UsageDashboardPayload {
    if state
        .refreshing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        if let Some(cached) = state.cache.read().await.clone() {
            return cached;
        }
    }

    let cfg = state.config.read().await.clone();
    let mut payload = providers::fetch_all_providers(&state.client, &cfg).await;

    // Re-read latest config so any pin toggles clicked during network fetch are never overwritten!
    let latest_cfg = state.config.read().await.clone();
    sync_pin_flags_in_payload(&mut payload, &latest_cfg);

    {
        let mut cache = state.cache.write().await;
        *cache = Some(payload.clone());
    }
    state.refreshing.store(false, Ordering::SeqCst);

    update_tray_tooltip(app, &payload);
    let _ = app.emit("usage-updated", &payload);
    payload
}

#[tauri::command]
async fn get_usage_snapshot(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UsageDashboardPayload, String> {
    if let Some(cached) = state.cache.read().await.clone() {
        return Ok(cached);
    }
    Ok(perform_refresh(&app, &state).await)
}

#[tauri::command]
async fn refresh_usage(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UsageDashboardPayload, String> {
    Ok(perform_refresh(&app, &state).await)
}

#[tauri::command]
async fn get_config(state: State<'_, AppState>) -> Result<AppConfig, String> {
    Ok(state.config.read().await.clone())
}

/// Instant (sub-millisecond) pin toggle: updates config + in-memory cache + emits immediately
/// without triggering any slow network/CLI refresh.
#[tauri::command]
async fn toggle_provider_pin(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<bool, String> {
    let (new_pinned, updated_cfg) = {
        let mut cfg = state.config.write().await;
        let next = if let Some(custom) = cfg
            .custom_providers
            .iter_mut()
            .find(|c| c.id == provider_id)
        {
            custom.pinned_in_minibar = !custom.pinned_in_minibar;
            custom.pinned_in_minibar
        } else {
            let entry = cfg
                .builtins
                .entry(provider_id.clone())
                .or_insert_with(|| BuiltinProviderSettings {
                    enabled: true,
                    pinned_in_minibar: false,
                    ..Default::default()
                });
            entry.pinned_in_minibar = !entry.pinned_in_minibar;
            entry.pinned_in_minibar
        };
        config::save_config(&cfg)?;
        (next, cfg.clone())
    };

    let updated_payload = {
        let mut cache = state.cache.write().await;
        if let Some(ref mut payload) = *cache {
            sync_pin_flags_in_payload(payload, &updated_cfg);
            Some(payload.clone())
        } else {
            None
        }
    };

    let _ = app.emit("config-updated", &updated_cfg);
    if let Some(payload) = updated_payload {
        update_tray_tooltip(&app, &payload);
        let _ = app.emit("usage-updated", &payload);
    }

    Ok(new_pinned)
}

#[tauri::command]
async fn save_app_config(
    app: AppHandle,
    state: State<'_, AppState>,
    new_config: AppConfig,
) -> Result<Option<UsageDashboardPayload>, String> {
    config::save_config(&new_config)?;
    let show_mini = new_config.show_minibar;
    let demo_changed;
    {
        let mut cfg = state.config.write().await;
        demo_changed = cfg.demo_mode != new_config.demo_mode;
        *cfg = new_config.clone();
    }

    if let Some(mini) = app.get_webview_window("minibar") {
        if show_mini {
            let _ = mini.show();
        } else {
            let _ = mini.hide();
        }
    }

    // Immediately patch cached pin flags so UI updates instantaneously
    let immediate_payload = {
        let mut cache = state.cache.write().await;
        if let Some(ref mut payload) = *cache {
            if !demo_changed {
                sync_pin_flags_in_payload(payload, &new_config);
                Some(payload.clone())
            } else {
                None
            }
        } else {
            None
        }
    };

    let _ = app.emit("config-updated", &new_config);
    if let Some(ref payload) = immediate_payload {
        update_tray_tooltip(&app, payload);
        let _ = app.emit("usage-updated", payload);
    }

    // Refresh provider data asynchronously in background so Save button returns immediately
    let bg_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = bg_app.state::<AppState>();
        let _ = perform_refresh(&bg_app, &st).await;
    });

    Ok(immediate_payload)
}

#[tauri::command]
fn toggle_popover(app: AppHandle) {
    toggle_popover_window(&app);
}

#[tauri::command]
async fn toggle_minibar(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let (next_visible, cfg_snapshot) = {
        let mut cfg = state.config.write().await;
        cfg.show_minibar = !cfg.show_minibar;
        config::save_config(&cfg)?;
        (cfg.show_minibar, cfg.clone())
    };
    if let Some(mini) = app.get_webview_window("minibar") {
        if next_visible {
            let _ = mini.show();
        } else {
            let _ = mini.hide();
        }
    }
    let _ = app.emit("config-updated", &cfg_snapshot);
    Ok(next_visible)
}

#[tauri::command]
async fn save_minibar_position(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if let Some(mini) = app.get_webview_window("minibar") {
        if let Ok(pos) = mini.outer_position() {
            let mut cfg = state.config.write().await;
            cfg.minibar_position = Some(MiniBarPosition { x: pos.x, y: pos.y });
            config::save_config(&cfg)?;
        }
    }
    Ok(())
}

#[tauri::command]
fn resize_minibar(app: AppHandle, width: f64, height: f64) {
    if let Some(mini) = app.get_webview_window("minibar") {
        let clamped_w = width.clamp(140.0, 960.0);
        let clamped_h = height.clamp(34.0, 64.0);
        let _ = mini.set_size(LogicalSize::new(clamped_w, clamped_h));
    }
}

#[tauri::command]
fn get_config_file_path() -> String {
    config::config_path().display().to_string()
}

#[tauri::command]
async fn open_provider_login(app: AppHandle, provider_id: String) -> Result<String, String> {
    auth::open_webview_login(&app, &provider_id)
}

#[tauri::command]
async fn capture_provider_login(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<bool, String> {
    let captured = auth::capture_from_open_window(&app, &provider_id)?;
    if captured {
        let _ = perform_refresh(&app, &state).await;
    }
    Ok(captured)
}

#[tauri::command]
async fn launch_cli_login(app: AppHandle, provider_id: String) -> Result<String, String> {
    auth::launch_cli_login(&app, &provider_id)
}

#[tauri::command]
async fn logout_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<UsageDashboardPayload, String> {
    auth::remove_session(&provider_id)?;
    Ok(perform_refresh(&app, &state).await)
}

#[tauri::command]
fn get_logged_in_providers() -> Vec<String> {
    auth::list_logged_in_ids()
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial_config = config::load_config();
    let app_state = AppState {
        config: Arc::new(RwLock::new(initial_config.clone())),
        cache: Arc::new(RwLock::new(None)),
        refreshing: Arc::new(AtomicBool::new(false)),
        client: providers::build_http_client(),
    };

    tauri::Builder::default()
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            get_usage_snapshot,
            refresh_usage,
            get_config,
            toggle_provider_pin,
            save_app_config,
            toggle_popover,
            toggle_minibar,
            save_minibar_position,
            resize_minibar,
            get_config_file_path,
            open_provider_login,
            capture_provider_login,
            launch_cli_login,
            logout_provider,
            get_logged_in_providers,
            quit_app,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            position_minibar_default(&handle, initial_config.minibar_position.as_ref());
            position_popover_bottom_right(&handle);

            if let Some(mini) = handle.get_webview_window("minibar") {
                let _ = mini.set_always_on_top(true);
                let _ = mini.set_skip_taskbar(true);
                if initial_config.show_minibar {
                    let _ = mini.show();
                } else {
                    let _ = mini.hide();
                }
            }

            if let Some(pop) = handle.get_webview_window("popover") {
                let _ = pop.set_always_on_top(true);
                let _ = pop.set_skip_taskbar(true);
                let pop_handle = handle.clone();
                pop.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        let h = pop_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let auto_hide = {
                                let st = h.state::<AppState>();
                                let cfg = st.config.read().await;
                                cfg.auto_hide_popover
                            };
                            if auto_hide {
                                if let Some(w) = h.get_webview_window("popover") {
                                    let _ = w.hide();
                                }
                            }
                        });
                    }
                });
            }

            let open_item = MenuItem::with_id(
                app,
                "open_popover",
                "詳細パネルを表示 / 非表示",
                true,
                None::<&str>,
            )?;
            let mini_item = MenuItem::with_id(
                app,
                "toggle_minibar",
                "タスクバー ミニバー切替",
                true,
                None::<&str>,
            )?;
            let refresh_item =
                MenuItem::with_id(app, "refresh_now", "今すぐ更新", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "終了", true, None::<&str>)?;

            let tray_menu =
                Menu::with_items(app, &[&open_item, &mini_item, &refresh_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("TokenBar — AI Agent Quotas")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open_popover" => toggle_popover_window(app),
                    "toggle_minibar" => {
                        let h = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let st = h.state::<AppState>();
                            let (next, cfg_snap) = {
                                let mut cfg = st.config.write().await;
                                cfg.show_minibar = !cfg.show_minibar;
                                let _ = config::save_config(&cfg);
                                (cfg.show_minibar, cfg.clone())
                            };
                            if let Some(mini) = h.get_webview_window("minibar") {
                                if next {
                                    let _ = mini.show();
                                } else {
                                    let _ = mini.hide();
                                }
                            }
                            let _ = h.emit("config-updated", &cfg_snap);
                        });
                    }
                    "refresh_now" => {
                        let h = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let st = h.state::<AppState>();
                            let _ = perform_refresh(&h, &st).await;
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_popover_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            let auth_refresh_handle = handle.clone();
            app.listen("auth-completed", move |_| {
                let h = auth_refresh_handle.clone();
                tauri::async_runtime::spawn(async move {
                    let st = h.state::<AppState>();
                    let _ = perform_refresh(&h, &st).await;
                });
            });

            let poll_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let interval_secs = {
                        let st = poll_handle.state::<AppState>();
                        let _ = perform_refresh(&poll_handle, &st).await;
                        let cfg = st.config.read().await;
                        cfg.poll_interval_seconds.max(15)
                    };
                    tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running TokenBar application");
}
