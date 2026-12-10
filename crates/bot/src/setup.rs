//! First-run local HTTP browser setup wizard.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use crate::{autostart, config};

pub const DISCORD_API_BASE: &str = "https://discord.com/api/v10";
pub const SETUP_HTML: &str = include_str!("setup.html");
const MAX_HTTP_HEADER_BYTES: usize = 32 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedApp {
    pub id: String,
    pub bot_name: String,
}

#[derive(Debug, Deserialize)]
pub struct VerifyRequest {
    pub token: String,
    #[serde(default)]
    pub guild_id: Option<String>,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default = "default_true")]
    pub sponsorblock: bool,
}

#[derive(Debug, Deserialize)]
pub struct SaveSettingsRequest {
    pub token: String,
    #[serde(default)]
    pub guild_id: Option<String>,
    #[serde(default = "default_volume")]
    pub default_volume_percent: u16,
    #[serde(default = "default_idle_secs")]
    pub idle_timeout_secs: u64,
    #[serde(default = "default_true")]
    pub sponsorblock: bool,
    #[serde(default)]
    pub ytm_data_dir: Option<String>,
    #[serde(default)]
    pub rust_log: Option<String>,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default = "default_true")]
    pub include_embeds: bool,
}

fn default_true() -> bool {
    true
}

fn default_volume() -> u16 {
    100
}

fn default_idle_secs() -> u64 {
    300
}

#[derive(Debug, Serialize)]
pub struct VerifyResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autostart_warning: Option<String>,
}

#[derive(Debug, Serialize)]
struct StatusResponse {
    autostart_supported: bool,
    autostart_enabled: bool,
}

#[derive(Debug, Serialize)]
struct DoneResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DiscordApplicationMe {
    id: String,
    name: String,
    #[serde(default)]
    bot: Option<DiscordBotUser>,
}

#[derive(Debug, Deserialize)]
struct DiscordBotUser {
    #[serde(default)]
    username: Option<String>,
}

#[derive(Debug)]
struct ParsedRequest {
    method: String,
    path: String,
    body: Vec<u8>,
}

/// Build the Discord OAuth2 bot + slash-commands invite URL for `app_id`.
pub fn build_invite_url(app_id: &str) -> String {
    build_invite_url_with_perms(app_id, false)
}

/// Build the Discord OAuth2 invite URL with base (`3147776`) or rich-embed (`3165184`) permissions.
pub fn build_invite_url_with_perms(app_id: &str, include_embeds: bool) -> String {
    let perms = if include_embeds { 3_165_184 } else { 3_147_776 };
    format!(
        "https://discord.com/oauth2/authorize?client_id={}&permissions={perms}&integration_type=0&scope=bot+applications.commands",
        app_id.trim()
    )
}

/// Open an external URL or local file path in the system default handler.
pub fn open_external_url(url_or_path: &str) -> anyhow::Result<()> {
    open_browser(url_or_path)
}

/// Validate a Discord bot token against Discord REST, write full `.env` settings, and update auto-start.
pub async fn verify_and_save_settings(
    client: &reqwest::Client,
    api_base: &str,
    req: &SaveSettingsRequest,
) -> VerifyResponse {
    let env_contents = match config::format_full_env_file(&config::FullEnvInput {
        token: &req.token,
        guild_id: req.guild_id.as_deref(),
        default_volume_percent: req.default_volume_percent,
        idle_timeout_secs: req.idle_timeout_secs,
        sponsorblock_enabled: req.sponsorblock,
        ytm_data_dir: req.ytm_data_dir.as_deref(),
        rust_log: req.rust_log.as_deref(),
    }) {
        Ok(contents) => contents,
        Err(err) => {
            return VerifyResponse {
                ok: false,
                bot_name: None,
                invite_url: None,
                error: Some(err.to_string()),
                env_path: None,
                autostart_warning: None,
            };
        }
    };

    let verified = match verify_discord_token_with_base(client, api_base, &req.token).await {
        Ok(app) => app,
        Err(err) => {
            return VerifyResponse {
                ok: false,
                bot_name: None,
                invite_url: None,
                error: Some(err.to_string()),
                env_path: None,
                autostart_warning: None,
            };
        }
    };

    let written_path = match config::write_env_file(&env_contents) {
        Ok(path) => path,
        Err(err) => {
            return VerifyResponse {
                ok: false,
                bot_name: None,
                invite_url: None,
                error: Some(err.to_string()),
                env_path: None,
                autostart_warning: None,
            };
        }
    };

    let _ = config::load_dotenv_override();

    let autostart_warning = if req.autostart {
        autostart::enable().err().map(|e| e.to_string())
    } else {
        autostart::disable().err().map(|e| e.to_string())
    };

    let invite_url = build_invite_url_with_perms(&verified.id, req.include_embeds);
    VerifyResponse {
        ok: true,
        bot_name: Some(verified.bot_name),
        invite_url: Some(invite_url),
        error: None,
        env_path: Some(written_path.display().to_string()),
        autostart_warning,
    }
}

/// Validate a Discord bot token against `{api_base}/applications/@me`.
pub async fn verify_discord_token_with_base(
    client: &reqwest::Client,
    api_base: &str,
    token: &str,
) -> anyhow::Result<VerifiedApp> {
    let trimmed = token.trim();
    anyhow::ensure!(
        !config::is_token_missing_or_placeholder(Some(trimmed)),
        "Please enter a valid Discord Bot Token."
    );

    let url = format!("{}/applications/@me", api_base.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .header(reqwest::header::AUTHORIZATION, format!("Bot {trimmed}"))
        .header(reqwest::header::USER_AGENT, "ytm-cord-setup/0.1")
        .send()
        .await
        .context("failed to contact Discord REST API")?;

    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        anyhow::bail!(
            "Discord rejected this token (HTTP {}). Make sure you copied the Bot Token from the Bot tab, not the OAuth2 Client Secret.",
            status.as_u16()
        );
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!(
            "Discord API error (HTTP {}): {}",
            status.as_u16(),
            body.trim()
        );
    }

    let app: DiscordApplicationMe = resp
        .json()
        .await
        .context("failed to parse Discord /applications/@me JSON response")?;

    let bot_name = app
        .bot
        .and_then(|b| b.username)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| app.name.trim().to_owned());

    anyhow::ensure!(
        !app.id.trim().is_empty(),
        "Discord returned empty application ID"
    );

    Ok(VerifiedApp {
        id: app.id.trim().to_owned(),
        bot_name,
    })
}

/// Format an HTTP/1.1 response with `Content-Length` and `Connection: close`.
pub fn format_http_response(
    status: u16,
    status_text: &str,
    content_type: &str,
    body: &[u8],
) -> Vec<u8> {
    let header = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(body);
    out
}

/// Launch the interactive setup wizard HTTP server and wait for `/api/done`.
pub async fn run_setup_wizard() -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("failed to bind local setup HTTP server on 127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let url = format!("http://{addr}/");

    println!();
    println!("============================================================");
    println!("  ytm-cord first-run setup wizard");
    println!("  Open this URL in your browser: {url}");
    println!("============================================================");
    println!();
    tracing::info!(%url, "setup wizard listening");

    if let Err(err) = open_browser(&url) {
        tracing::warn!("could not launch default browser automatically: {err}");
    }

    serve_wizard(listener, DISCORD_API_BASE.to_owned(), None).await
}

async fn serve_wizard(
    listener: TcpListener,
    discord_api_base: String,
    custom_env_path: Option<PathBuf>,
) -> anyhow::Result<()> {
    let client = reqwest::Client::new();
    let saved = Arc::new(AtomicBool::new(false));
    let done_notify = Arc::new(Notify::new());
    let ctx = Arc::new(WizardContext {
        client,
        discord_api_base,
        custom_env_path,
        saved,
        done_notify: done_notify.clone(),
    });

    loop {
        tokio::select! {
            _ = done_notify.notified() => {
                tracing::info!("setup completed; shutting down setup server");
                break;
            }
            accept_res = listener.accept() => {
                let (stream, _) = accept_res.context("setup HTTP accept failed")?;
                let ctx = ctx.clone();
                tokio::spawn(async move {
                    if let Err(err) = handle_connection(stream, ctx).await {
                        tracing::debug!("setup HTTP connection error: {err:#}");
                    }
                });
            }
        }
    }

    Ok(())
}

struct WizardContext {
    client: reqwest::Client,
    discord_api_base: String,
    custom_env_path: Option<PathBuf>,
    saved: Arc<AtomicBool>,
    done_notify: Arc<Notify>,
}

async fn handle_connection(mut stream: TcpStream, ctx: Arc<WizardContext>) -> anyhow::Result<()> {
    let req = read_http_request(&mut stream).await?;
    let path = req.path.split('?').next().unwrap_or(&req.path);

    let (response, trigger_done) = match (req.method.as_str(), path) {
        ("GET", "/") | ("GET", "/index.html") => (
            format_http_response(200, "OK", "text/html; charset=utf-8", SETUP_HTML.as_bytes()),
            false,
        ),
        ("GET", "/api/status") => {
            let status = StatusResponse {
                autostart_supported: cfg!(windows),
                autostart_enabled: autostart::is_enabled().unwrap_or(false),
            };
            let body = serde_json::to_vec(&status)?;
            (
                format_http_response(200, "OK", "application/json", &body),
                false,
            )
        }
        ("POST", "/api/verify") => (handle_verify(&req.body, &ctx).await, false),
        ("POST", "/api/done") => handle_done(&ctx),
        _ => (
            format_http_response(404, "Not Found", "text/plain; charset=utf-8", b"Not Found"),
            false,
        ),
    };

    stream.write_all(&response).await?;
    stream.shutdown().await?;

    if trigger_done {
        ctx.done_notify.notify_waiters();
    }
    Ok(())
}

async fn handle_verify(body: &[u8], ctx: &WizardContext) -> Vec<u8> {
    let req: VerifyRequest = match serde_json::from_slice(body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return json_error(400, "Bad Request", format!("Invalid JSON payload: {err}"));
        }
    };

    let env_contents = match config::format_env_file(
        &req.token,
        req.guild_id.as_deref(),
        req.sponsorblock,
        None,
    ) {
        Ok(contents) => contents,
        Err(err) => return json_error(400, "Bad Request", err.to_string()),
    };

    let verified = match verify_discord_token_with_base(
        &ctx.client,
        &ctx.discord_api_base,
        &req.token,
    )
    .await
    {
        Ok(app) => app,
        Err(err) => return json_error(401, "Unauthorized", err.to_string()),
    };

    let written_path = match &ctx.custom_env_path {
        Some(path) => match std::fs::write(path, &env_contents) {
            Ok(()) => path.clone(),
            Err(err) => {
                return json_error(
                    500,
                    "Internal Server Error",
                    format!("Failed to write {}: {err}", path.display()),
                );
            }
        },
        None => match config::write_env_file(&env_contents) {
            Ok(path) => path,
            Err(err) => return json_error(500, "Internal Server Error", err.to_string()),
        },
    };

    if ctx.custom_env_path.is_none() {
        let _ = config::load_dotenv_override();
    }

    let autostart_warning = if req.autostart {
        match autostart::enable() {
            Ok(()) => None,
            Err(err) => Some(err.to_string()),
        }
    } else {
        None
    };

    ctx.saved.store(true, Ordering::SeqCst);

    let invite_url = build_invite_url(&verified.id);
    let payload = VerifyResponse {
        ok: true,
        bot_name: Some(verified.bot_name),
        invite_url: Some(invite_url),
        error: None,
        env_path: Some(written_path.display().to_string()),
        autostart_warning,
    };

    match serde_json::to_vec(&payload) {
        Ok(json) => format_http_response(200, "OK", "application/json", &json),
        Err(err) => json_error(500, "Internal Server Error", err.to_string()),
    }
}

fn handle_done(ctx: &WizardContext) -> (Vec<u8>, bool) {
    if !ctx.saved.load(Ordering::SeqCst) {
        let body = serde_json::to_vec(&DoneResponse {
            ok: false,
            error: Some("Verify and save your Discord Bot Token before starting.".to_owned()),
        })
        .unwrap_or_default();
        return (
            format_http_response(400, "Bad Request", "application/json", &body),
            false,
        );
    }

    let body = serde_json::to_vec(&DoneResponse {
        ok: true,
        error: None,
    })
    .unwrap_or_default();
    (
        format_http_response(200, "OK", "application/json", &body),
        true,
    )
}

fn json_error(status: u16, status_text: &str, message: String) -> Vec<u8> {
    let payload = VerifyResponse {
        ok: false,
        bot_name: None,
        invite_url: None,
        error: Some(message),
        env_path: None,
        autostart_warning: None,
    };
    let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    format_http_response(status, status_text, "application/json", &body)
}

async fn read_http_request(stream: &mut TcpStream) -> anyhow::Result<ParsedRequest> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        anyhow::ensure!(
            buf.len() < MAX_HTTP_HEADER_BYTES,
            "HTTP request headers exceeded limit"
        );
        let n = stream.read(&mut chunk).await?;
        anyhow::ensure!(n > 0, "unexpected EOF reading HTTP request headers");
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_str = std::str::from_utf8(&buf[..header_end])
        .context("HTTP request headers were not valid UTF-8")?;
    let mut lines = header_str.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing HTTP request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing HTTP method"))?
        .to_ascii_uppercase();
    let path = parts
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing HTTP path"))?
        .to_owned();

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value
                .trim()
                .parse()
                .context("invalid Content-Length header")?;
            anyhow::ensure!(
                content_length <= MAX_HTTP_BODY_BYTES,
                "HTTP body exceeded limit"
            );
        }
    }

    let body_start = header_end + 4;
    while buf.len().saturating_sub(body_start) < content_length {
        let n = stream.read(&mut chunk).await?;
        anyhow::ensure!(n > 0, "unexpected EOF reading HTTP request body");
        buf.extend_from_slice(&chunk[..n]);
    }

    let body = buf[body_start..body_start + content_length].to_vec();
    Ok(ParsedRequest { method, path, body })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn open_browser(url: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *const std::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        fn to_wide_z(s: &str) -> Vec<u16> {
            OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        let op = to_wide_z("open");
        let target = to_wide_z(url);
        // Invoke ShellExecuteW directly so `&` in OAuth2 query strings is never split by cmd.exe.
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        anyhow::ensure!(
            rc > 32,
            "ShellExecuteW failed to open URL or path (code {rc})"
        );
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .context("failed to spawn open")?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .context("failed to spawn xdg-open")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn builds_exact_oauth2_invite_url() {
        let url = build_invite_url(" 123456789012345678 ");
        assert_eq!(
            url,
            "https://discord.com/oauth2/authorize?client_id=123456789012345678&permissions=3147776&integration_type=0&scope=bot+applications.commands"
        );
    }

    #[test]
    fn formats_http_response_with_content_length_and_connection_close() {
        let resp = format_http_response(200, "OK", "application/json", br#"{"ok":true}"#);
        let text = String::from_utf8(resp).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(text.contains("Content-Length: 11\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.ends_with("\r\n\r\n{\"ok\":true}"));
    }

    #[tokio::test]
    async fn verifies_token_against_discord_applications_me_endpoint() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.starts_with("GET /applications/@me HTTP/1.1\r\n"),
                "{req}"
            );
            assert!(
                req.to_ascii_lowercase()
                    .contains("authorization: bot test-secret-token\r\n"),
                "{req}"
            );

            let body = br#"{"id":"998877665544332211","name":"ytm-cord-app","bot":{"id":"998877665544332211","username":"ytm-cord-bot"}}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
        });

        let client = reqwest::Client::new();
        let verified =
            verify_discord_token_with_base(&client, &format!("http://{addr}"), "test-secret-token")
                .await
                .unwrap();

        assert_eq!(verified.id, "998877665544332211");
        assert_eq!(verified.bot_name, "ytm-cord-bot");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn setup_server_serves_html_verifies_saves_env_and_exits_on_done() {
        let mock_discord = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = mock_discord.local_addr().unwrap();
        let mock_task = tokio::spawn(async move {
            let (mut socket, _) = mock_discord.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await.unwrap();
            let body =
                br#"{"id":"555444333222111","name":"ytm-cord","bot":{"username":"ytm-cord#1234"}}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
        });

        let temp_env = std::env::temp_dir().join(format!("ytm-setup-{}.env", uuid::Uuid::new_v4()));
        let wizard_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let wizard_addr = wizard_listener.local_addr().unwrap();

        let wizard_task = tokio::spawn(serve_wizard(
            wizard_listener,
            format!("http://{mock_addr}"),
            Some(temp_env.clone()),
        ));

        let client = reqwest::Client::new();
        let html = client
            .get(format!("http://{wizard_addr}/"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(html.contains("ytm-cord — Control &amp; Setup"));

        let verify_res: serde_json::Value = client
            .post(format!("http://{wizard_addr}/api/verify"))
            .json(&serde_json::json!({
                "token": "valid-bot-token",
                "guild_id": "987654321",
                "autostart": false,
                "sponsorblock": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        assert_eq!(verify_res["ok"], true);
        assert_eq!(verify_res["bot_name"], "ytm-cord#1234");
        assert_eq!(
            verify_res["invite_url"],
            "https://discord.com/oauth2/authorize?client_id=555444333222111&permissions=3147776&integration_type=0&scope=bot+applications.commands"
        );

        let saved_env = std::fs::read_to_string(&temp_env).unwrap();
        assert!(saved_env.contains("DISCORD_TOKEN=valid-bot-token"));
        assert!(saved_env.contains("DISCORD_GUILD_ID=987654321"));
        assert!(saved_env.contains("SPONSORBLOCK_ENABLED=false"));

        let done_res: serde_json::Value = client
            .post(format!("http://{wizard_addr}/api/done"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(done_res["ok"], true);

        wizard_task.await.unwrap().unwrap();
        mock_task.await.unwrap();
        let _ = std::fs::remove_file(&temp_env);
    }
}
