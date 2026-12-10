//! Native Windows desktop control window (`tao` + `wry`) and system tray (`tray-icon`).

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::{Icon as WindowIcon, Window, WindowBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use wry::{WebContext, WebView, WebViewBuilder};

use crate::{RuntimeStatus, autostart, config, log_feed, setup};

const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon/icon.png");

#[derive(Debug)]
enum UserEvent {
    ShowWindow(Option<&'static str>),
    Menu(String),
    Ipc(String),
    IpcReply { id: u64, json: String },
    SyncAutostart(bool),
    Status(RuntimeStatusPayload),
    Log(log_feed::LogEntry),
}

#[derive(Clone, Debug, Serialize)]
struct RuntimeStatusPayload {
    state: String,
    bot_name: Option<String>,
    app_id: Option<String>,
    guild_count: usize,
    guilds: Vec<String>,
    detail: Option<String>,
    env_path: Option<String>,
    log_path: String,
}

impl RuntimeStatusPayload {
    fn from_status(status: RuntimeStatus) -> Self {
        let env_path = config::resolve_env_file().map(|p| p.display().to_string());
        let log_path = config::resolve_log_path().display().to_string();
        match status {
            RuntimeStatus::NeedsSetup => Self {
                state: "needs_setup".to_owned(),
                bot_name: None,
                app_id: None,
                guild_count: 0,
                guilds: Vec::new(),
                detail: None,
                env_path,
                log_path,
            },
            RuntimeStatus::Connecting => Self {
                state: "connecting".to_owned(),
                bot_name: None,
                app_id: None,
                guild_count: 0,
                guilds: Vec::new(),
                detail: None,
                env_path,
                log_path,
            },
            RuntimeStatus::Online {
                bot_name,
                app_id,
                guild_count,
                guilds,
            } => Self {
                state: "online".to_owned(),
                bot_name: Some(bot_name),
                app_id: Some(app_id),
                guild_count,
                guilds,
                detail: None,
                env_path,
                log_path,
            },
            RuntimeStatus::Error(err) => Self {
                state: "error".to_owned(),
                bot_name: None,
                app_id: None,
                guild_count: 0,
                guilds: Vec::new(),
                detail: Some(err),
                env_path,
                log_path,
            },
        }
    }

    fn tray_label(&self) -> String {
        match self.state.as_str() {
            "online" => format!(
                "Online: {} ({} servers)",
                self.bot_name.as_deref().unwrap_or("ytm-cord"),
                self.guild_count
            ),
            "connecting" => "Connecting to Discord...".to_owned(),
            "error" => {
                let detail = self.detail.as_deref().unwrap_or("Error");
                let short: String = detail.chars().take(48).collect();
                format!("Error: {short}")
            }
            _ => "Setup required — open Setup".to_owned(),
        }
    }

    fn tooltip(&self) -> String {
        let line = self.tray_label();
        let full = format!("ytm-cord — {line}");
        if full.encode_utf16().count() <= 127 {
            full
        } else {
            let mut out = String::new();
            for ch in full.chars() {
                if out.encode_utf16().count() + ch.len_utf16() >= 126 {
                    out.push('…');
                    break;
                }
                out.push(ch);
            }
            out
        }
    }
}

#[derive(Debug)]
enum BotCtrl {
    Restart,
    Shutdown,
}

#[derive(Debug, Deserialize)]
struct IpcEnvelope {
    id: u64,
    action: String,
    #[serde(default)]
    payload: serde_json::Value,
}

pub fn run_desktop_tray(force_setup: bool, background: bool) -> anyhow::Result<()> {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let (rgba, icon_w, icon_h) = decode_icon_rgba()?;
    let tray_icon_img = tray_icon::Icon::from_rgba(rgba.clone(), icon_w, icon_h)?;
    let window_icon = WindowIcon::from_rgba(rgba, icon_w, icon_h)?;

    let status_item = MenuItem::with_id("status", "Status: Starting...", false, None);
    let open_item = MenuItem::with_id("open_setup", "Open Setup & Settings...", true, None);
    let invite_item = MenuItem::with_id("invite", "Invite Bot to Server", true, None);
    let autostart_item = CheckMenuItem::with_id(
        "autostart",
        "Start with Windows",
        true,
        autostart::is_enabled().unwrap_or(false),
        None,
    );
    let log_item = MenuItem::with_id("open_log", "Open Log File", true, None);
    let restart_item = MenuItem::with_id("restart", "Restart Bot", true, None);
    let quit_item = MenuItem::with_id("quit", "Quit ytm-cord", true, None);

    let menu = Menu::new();
    menu.append_items(&[
        &status_item,
        &PredefinedMenuItem::separator(),
        &open_item,
        &invite_item,
        &autostart_item,
        &log_item,
        &restart_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("ytm-cord")
        .with_icon(tray_icon_img)
        .build()?;

    let click_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = click_proxy.send_event(UserEvent::ShowWindow(None));
        } else if let TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } = event
        {
            let _ = click_proxy.send_event(UserEvent::ShowWindow(None));
        }
    }));

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = menu_proxy.send_event(UserEvent::Menu(event.id.0));
    }));

    let log_proxy = proxy.clone();
    log_feed::set_listener(move |entry| {
        let _ = log_proxy.send_event(UserEvent::Log(entry.clone()));
    });

    let (ctrl_tx, worker_handle) = spawn_bot_supervisor(proxy.clone());
    let http_client = reqwest::Client::new();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let latest_status = Arc::new(Mutex::new(RuntimeStatusPayload::from_status(
        if config::needs_setup() {
            RuntimeStatus::NeedsSetup
        } else {
            RuntimeStatus::Connecting
        },
    )));

    let webview_dir = config::resolve_data_dir().join("webview");
    let _ = std::fs::create_dir_all(&webview_dir);
    let mut web_context = WebContext::new(Some(webview_dir));

    let mut ui_window: Option<(Window, WebView)> = None;
    let initial_needs_setup = force_setup || (config::needs_setup() && !background);
    if initial_needs_setup {
        let pair = create_control_window(
            &event_loop,
            &mut web_context,
            window_icon.clone(),
            proxy.clone(),
        )?;
        ui_window = Some(pair);
    }

    let mut worker_handle = Some(worker_handle);

    let exit_code = event_loop.run_return(move |event, elwt, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some((ref win, _)) = ui_window {
                    win.set_visible(false);
                }
            }
            Event::UserEvent(user_event) => match user_event {
                UserEvent::ShowWindow(tab) => {
                    show_or_create_window(
                        &mut ui_window,
                        elwt,
                        &mut web_context,
                        window_icon.clone(),
                        proxy.clone(),
                        tab,
                    );
                }
                UserEvent::Status(st) => {
                    status_item.set_text(st.tray_label());
                    let _ = tray.set_tooltip(Some(st.tooltip()));
                    *latest_status.lock().unwrap() = st.clone();
                    if let Some((_, ref wv)) = ui_window
                        && let Ok(json) = serde_json::to_string(&st)
                    {
                        let _ = wv.evaluate_script(&format!(
                            "window.__ytmPushStatus && window.__ytmPushStatus({json});"
                        ));
                    }
                }
                UserEvent::Log(entry) => {
                    if let Some((_, ref wv)) = ui_window
                        && let Ok(json) = serde_json::to_string(&entry)
                    {
                        let _ = wv.evaluate_script(&format!(
                            "window.__ytmPushLog && window.__ytmPushLog({json});"
                        ));
                    }
                }
                UserEvent::Menu(id) => match id.as_str() {
                    "open_setup" => {
                        show_or_create_window(
                            &mut ui_window,
                            elwt,
                            &mut web_context,
                            window_icon.clone(),
                            proxy.clone(),
                            None,
                        );
                    }
                    "invite" => {
                        let app_id = latest_status.lock().unwrap().app_id.clone();
                        if let Some(id) = app_id {
                            let url = setup::build_invite_url_with_perms(&id, true);
                            let _ = setup::open_external_url(&url);
                        } else {
                            show_or_create_window(
                                &mut ui_window,
                                elwt,
                                &mut web_context,
                                window_icon.clone(),
                                proxy.clone(),
                                Some("walkthrough"),
                            );
                        }
                    }
                    "autostart" => {
                        let currently_on = autostart::is_enabled().unwrap_or(false);
                        let res = if currently_on {
                            autostart::disable()
                        } else {
                            autostart::enable()
                        };
                        if let Err(err) = res {
                            tracing::warn!("autostart toggle failed: {err:#}");
                        }
                        autostart_item.set_checked(autostart::is_enabled().unwrap_or(false));
                    }
                    "open_log" => {
                        let log_path = config::resolve_log_path();
                        if let Some(parent) = log_path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if !log_path.exists() {
                            let _ = std::fs::write(&log_path, "");
                        }
                        let _ = setup::open_external_url(&log_path.display().to_string());
                    }
                    "restart" => {
                        let _ = ctrl_tx.send(BotCtrl::Restart);
                    }
                    "quit" => {
                        let _ = ctrl_tx.send(BotCtrl::Shutdown);
                        if let Some(handle) = worker_handle.take() {
                            let _ = handle.join();
                        }
                        *control_flow = ControlFlow::Exit;
                    }
                    _ => {}
                },
                UserEvent::Ipc(raw) => {
                    let Ok(msg) = serde_json::from_str::<IpcEnvelope>(&raw) else {
                        return;
                    };
                    match msg.action.as_str() {
                        "get_state" => {
                            let runtime = latest_status.lock().unwrap().clone();
                            let payload = serde_json::json!({
                                "autostart_supported": cfg!(windows),
                                "autostart_enabled": autostart::is_enabled().unwrap_or(false),
                                "needs_setup": config::needs_setup(),
                                "snapshot": config::read_setup_snapshot(),
                                "runtime": runtime,
                                "logs": log_feed::recent_entries(),
                            });
                            if let Ok(json) = serde_json::to_string(&payload) {
                                let _ = proxy.send_event(UserEvent::IpcReply { id: msg.id, json });
                            }
                        }
                        "clear_logs" => {
                            log_feed::clear();
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "open_url" => {
                            if let Some(url) = msg.payload.get("url").and_then(|v| v.as_str()) {
                                let _ = setup::open_external_url(url);
                            }
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "open_log" => {
                            let log_path = config::resolve_log_path();
                            if !log_path.exists() {
                                if let Some(parent) = log_path.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                let _ = std::fs::write(&log_path, "");
                            }
                            let _ = setup::open_external_url(&log_path.display().to_string());
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "hide_window" => {
                            if let Some((ref win, _)) = ui_window {
                                win.set_visible(false);
                            }
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "restart_bot" => {
                            let _ = ctrl_tx.send(BotCtrl::Restart);
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "done" => {
                            let _ = ctrl_tx.send(BotCtrl::Restart);
                            let _ = proxy.send_event(UserEvent::IpcReply {
                                id: msg.id,
                                json: "{\"ok\":true}".to_owned(),
                            });
                        }
                        "verify_save" => {
                            let client = http_client.clone();
                            let reply_proxy = proxy.clone();
                            let raw_payload = msg.payload;
                            let id = msg.id;
                            rt.spawn(async move {
                                    let resp =
                                        match serde_json::from_value::<setup::SaveSettingsRequest>(
                                            raw_payload,
                                        ) {
                                            Ok(req) => {
                                                let r = setup::verify_and_save_settings(
                                                    &client,
                                                    setup::DISCORD_API_BASE,
                                                    &req,
                                                )
                                                .await;
                                                let auto_enabled =
                                                    autostart::is_enabled().unwrap_or(false);
                                                let _ = reply_proxy.send_event(
                                                    UserEvent::SyncAutostart(auto_enabled),
                                                );
                                                r
                                            }
                                            Err(err) => setup::VerifyResponse {
                                                ok: false,
                                                bot_name: None,
                                                invite_url: None,
                                                error: Some(format!("Invalid input: {err}")),
                                                env_path: None,
                                                autostart_warning: None,
                                            },
                                        };
                                    if let Ok(json) = serde_json::to_string(&resp) {
                                        let _ = reply_proxy
                                            .send_event(UserEvent::IpcReply { id, json });
                                    }
                                });
                        }
                        _ => {}
                    }
                }
                UserEvent::SyncAutostart(enabled) => {
                    autostart_item.set_checked(enabled);
                }
                UserEvent::IpcReply { id, json } => {
                    if let Some((_, ref wv)) = ui_window {
                        let _ = wv.evaluate_script(&format!(
                            "window.__ytmIpcResolve && window.__ytmIpcResolve({id}, {json});"
                        ));
                    }
                }
            },
            _ => {}
        }
    });

    if exit_code != 0 {
        anyhow::bail!("desktop event loop exited with status {exit_code}");
    }
    Ok(())
}

fn show_or_create_window(
    ui_window: &mut Option<(Window, WebView)>,
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    web_context: &mut WebContext,
    icon: WindowIcon,
    proxy: EventLoopProxy<UserEvent>,
    tab: Option<&'static str>,
) {
    if let Some((win, wv)) = ui_window {
        win.set_visible(true);
        win.set_focus();
        if let Some(tab_name) = tab {
            let _ = wv.evaluate_script(&format!(
                "window.__ytmSelectTab && window.__ytmSelectTab('{tab_name}');"
            ));
        }
        return;
    }

    match create_control_window(target, web_context, icon, proxy) {
        Ok((win, wv)) => {
            if let Some(tab_name) = tab {
                let _ = wv.evaluate_script(&format!(
                    "window.__ytmSelectTab && window.__ytmSelectTab('{tab_name}');"
                ));
            }
            *ui_window = Some((win, wv));
        }
        Err(err) => tracing::error!("failed to create desktop setup window: {err:#}"),
    }
}

fn create_control_window(
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    web_context: &mut WebContext,
    icon: WindowIcon,
    proxy: EventLoopProxy<UserEvent>,
) -> anyhow::Result<(Window, WebView)> {
    let window = WindowBuilder::new()
        .with_title("ytm-cord — Control & Setup")
        .with_inner_size(LogicalSize::new(840.0, 680.0))
        .with_min_inner_size(LogicalSize::new(660.0, 540.0))
        .with_window_icon(Some(icon))
        .build(target)?;

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(web_context)
        .with_html(setup::SETUP_HTML)
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().to_owned()));
        })
        .build(&window)?;

    Ok((window, webview))
}

fn decode_icon_rgba() -> anyhow::Result<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(ICON_PNG)?.into_rgba8();
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

fn spawn_bot_supervisor(
    proxy: EventLoopProxy<UserEvent>,
) -> (
    tokio::sync::mpsc::UnboundedSender<BotCtrl>,
    std::thread::JoinHandle<()>,
) {
    let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::unbounded_channel::<BotCtrl>();

    let handle = std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                let _ = proxy.send_event(UserEvent::Status(RuntimeStatusPayload::from_status(
                    RuntimeStatus::Error(format!("Tokio runtime failed: {err}")),
                )));
                return;
            }
        };

        rt.block_on(async move {
            loop {
                let _ = config::load_dotenv_override();
                if config::needs_setup() {
                    let _ = proxy.send_event(UserEvent::Status(RuntimeStatusPayload::from_status(
                        RuntimeStatus::NeedsSetup,
                    )));
                    match ctrl_rx.recv().await {
                        Some(BotCtrl::Restart) => continue,
                        Some(BotCtrl::Shutdown) | None => break,
                    }
                }

                let cfg = match config::BotConfig::from_env() {
                    Ok(c) => c,
                    Err(err) => {
                        let _ =
                            proxy.send_event(UserEvent::Status(RuntimeStatusPayload::from_status(
                                RuntimeStatus::Error(err.to_string()),
                            )));
                        match ctrl_rx.recv().await {
                            Some(BotCtrl::Restart) => continue,
                            Some(BotCtrl::Shutdown) | None => break,
                        }
                    }
                };

                let _ = proxy.send_event(UserEvent::Status(RuntimeStatusPayload::from_status(
                    RuntimeStatus::Connecting,
                )));

                let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
                let status_proxy = proxy.clone();
                let mut bot_fut =
                    Box::pin(crate::run_with_control(cfg, shutdown_rx, move |status| {
                        let _ = status_proxy.send_event(UserEvent::Status(
                            RuntimeStatusPayload::from_status(status),
                        ));
                    }));

                enum NextAction {
                    Restart,
                    Shutdown,
                    BotExited(anyhow::Result<()>),
                }

                let action = tokio::select! {
                    res = &mut bot_fut => NextAction::BotExited(res),
                    ctrl = ctrl_rx.recv() => {
                        let _ = shutdown_tx.send(());
                        let _ = bot_fut.await;
                        match ctrl {
                            Some(BotCtrl::Restart) => NextAction::Restart,
                            Some(BotCtrl::Shutdown) | None => NextAction::Shutdown,
                        }
                    }
                };

                match action {
                    NextAction::Restart => continue,
                    NextAction::Shutdown => break,
                    NextAction::BotExited(Ok(())) => break,
                    NextAction::BotExited(Err(err)) => {
                        tracing::error!("bot exited with error: {err:#}");
                        let _ =
                            proxy.send_event(UserEvent::Status(RuntimeStatusPayload::from_status(
                                RuntimeStatus::Error(err.to_string()),
                            )));
                        match ctrl_rx.recv().await {
                            Some(BotCtrl::Restart) => continue,
                            Some(BotCtrl::Shutdown) | None => break,
                        }
                    }
                }
            }
        });
    });

    (ctrl_tx, handle)
}
