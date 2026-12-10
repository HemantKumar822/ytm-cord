//! Environment and `.env` configuration for `ytm-cord`.

use std::num::NonZeroU64;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serenity::model::id::GuildId;

pub const PLACEHOLDER_TOKEN: &str = "your_discord_bot_token_here";
const DEFAULT_VOLUME_PERCENT: u16 = 100;
const MAX_VOLUME_PERCENT: u16 = 150;
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

/// Runtime configuration loaded from environment variables / `.env`.
#[derive(Clone, Debug, PartialEq)]
pub struct BotConfig {
    pub discord_token: String,
    pub guild_id: Option<GuildId>,
    pub default_volume: f32,
    pub idle_timeout_secs: u64,
    pub sponsorblock_enabled: bool,
    pub ytm_data_dir: Option<PathBuf>,
}

impl BotConfig {
    /// Load and validate configuration from `.env` (exe-adjacent first, then cwd) and environment variables.
    pub fn from_env() -> anyhow::Result<Self> {
        let _ = load_dotenv();
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Load and validate configuration from an arbitrary key-lookup closure.
    pub fn from_lookup<F>(mut lookup: F) -> anyhow::Result<Self>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let discord_token = lookup("DISCORD_TOKEN")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "DISCORD_TOKEN is missing or empty; set it in your environment or .env file"
                )
            })?;

        anyhow::ensure!(
            discord_token != PLACEHOLDER_TOKEN,
            "DISCORD_TOKEN is still set to the placeholder value from .env.example; replace it with your real Discord bot token"
        );

        let guild_id = match non_empty(lookup("DISCORD_GUILD_ID")) {
            Some(raw) => {
                let parsed: u64 = raw.parse().with_context(|| {
                    format!("invalid DISCORD_GUILD_ID '{raw}': expected integer")
                })?;
                let nz = NonZeroU64::new(parsed).ok_or_else(|| {
                    anyhow::anyhow!("invalid DISCORD_GUILD_ID '0': expected non-zero guild ID")
                })?;
                Some(GuildId::new(nz.get()))
            }
            None => None,
        };

        let volume_percent = match non_empty(lookup("DEFAULT_VOLUME")) {
            Some(raw) => {
                let pct: u16 = raw.parse().with_context(|| {
                    format!(
                        "invalid DEFAULT_VOLUME '{raw}': expected integer 0..={MAX_VOLUME_PERCENT}"
                    )
                })?;
                anyhow::ensure!(
                    pct <= MAX_VOLUME_PERCENT,
                    "DEFAULT_VOLUME must be between 0 and {MAX_VOLUME_PERCENT} (got {pct})"
                );
                pct
            }
            None => DEFAULT_VOLUME_PERCENT,
        };

        let idle_timeout_secs = match non_empty(lookup("IDLE_TIMEOUT_SECS")) {
            Some(raw) => raw.parse::<u64>().with_context(|| {
                format!("invalid IDLE_TIMEOUT_SECS '{raw}': expected non-negative integer")
            })?,
            None => DEFAULT_IDLE_TIMEOUT_SECS,
        };

        let sponsorblock_enabled = match non_empty(lookup("SPONSORBLOCK_ENABLED")) {
            Some(raw) => parse_bool(&raw).with_context(|| {
                format!("invalid SPONSORBLOCK_ENABLED '{raw}': expected true/false")
            })?,
            None => true,
        };

        let ytm_data_dir = non_empty(lookup("YTM_DATA_DIR")).map(PathBuf::from);

        Ok(Self {
            discord_token,
            guild_id,
            default_volume: f32::from(volume_percent) / 100.0,
            idle_timeout_secs,
            sponsorblock_enabled,
            ytm_data_dir,
        })
    }
}

fn non_empty(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn parse_bool(raw: &str) -> anyhow::Result<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => bail!("unrecognized boolean value '{raw}'"),
    }
}

/// Returns `true` when `DISCORD_TOKEN` is absent, blank, or still set to the example placeholder.
pub fn is_token_missing_or_placeholder(raw: Option<&str>) -> bool {
    match raw.map(str::trim) {
        None | Some("") => true,
        Some(val) => val == PLACEHOLDER_TOKEN,
    }
}

/// Resolve the `.env` path, checking next to `exe_path` first, then `cwd`.
pub fn resolve_env_file_in(exe_path: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    if let Some(exe_env) = exe_path
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(|dir| dir.join(".env"))
        && exe_env.is_file()
    {
        return Some(exe_env);
    }

    if let Some(cwd_env) = cwd.map(|dir| dir.join(".env"))
        && cwd_env.is_file()
    {
        return Some(cwd_env);
    }

    None
}

/// Resolve the active `.env` path for the running process (exe dir first, then cwd).
pub fn resolve_env_file() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    resolve_env_file_in(exe.as_deref(), cwd.as_deref())
}

/// Compute the default destination path when writing `.env` (exe dir first, else cwd).
pub fn default_env_write_path(exe_path: Option<&Path>, cwd: Option<&Path>) -> PathBuf {
    if let Some(dir) = exe_path
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
    {
        return dir.join(".env");
    }

    cwd.unwrap_or_else(|| Path::new(".")).join(".env")
}

/// Load `.env` from exe directory first, falling back to current working directory.
pub fn load_dotenv() -> Option<PathBuf> {
    if let Some(path) = resolve_env_file() {
        let _ = dotenvy::from_path(&path);
        return Some(path);
    }
    None
}

/// Reload `.env` and overwrite existing process env vars (used after interactive setup).
pub fn load_dotenv_override() -> Option<PathBuf> {
    if let Some(path) = resolve_env_file() {
        let _ = dotenvy::from_path_override(&path);
        return Some(path);
    }
    None
}

/// Check whether first-run setup is needed because `DISCORD_TOKEN` is missing or placeholder.
pub fn needs_setup() -> bool {
    let _ = load_dotenv();
    let token = std::env::var("DISCORD_TOKEN").ok();
    is_token_missing_or_placeholder(token.as_deref())
}

/// Format a `.env` file with validated token, optional guild ID, SponsorBlock toggle, and data dir.
pub fn format_env_file(
    token: &str,
    guild_id: Option<&str>,
    sponsorblock_enabled: bool,
    ytm_data_dir: Option<&str>,
) -> anyhow::Result<String> {
    let trimmed_token = token.trim();
    if trimmed_token.is_empty() {
        bail!("DISCORD_TOKEN cannot be empty");
    }
    if trimmed_token == PLACEHOLDER_TOKEN {
        bail!("DISCORD_TOKEN cannot be the example placeholder value");
    }
    ensure_no_newlines("DISCORD_TOKEN", trimmed_token)?;

    let mut lines = vec![
        "# Generated by ytm-cord setup wizard".to_owned(),
        format!("DISCORD_TOKEN={}", format_env_value(trimmed_token)),
    ];

    if let Some(guild) = guild_id.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_no_newlines("DISCORD_GUILD_ID", guild)?;
        let parsed: u64 = guild
            .parse()
            .with_context(|| format!("invalid DISCORD_GUILD_ID '{guild}': expected integer"))?;
        anyhow::ensure!(
            parsed != 0,
            "invalid DISCORD_GUILD_ID '0': expected non-zero guild ID"
        );
        lines.push(format!("DISCORD_GUILD_ID={guild}"));
    }

    lines.push(format!("SPONSORBLOCK_ENABLED={sponsorblock_enabled}"));

    if let Some(dir) = ytm_data_dir.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_no_newlines("YTM_DATA_DIR", dir)?;
        lines.push(format!("YTM_DATA_DIR={}", format_env_value(dir)));
    }

    lines.push(String::new());
    Ok(lines.join("\n"))
}

/// Write `.env` next to the executable (falling back to cwd if the exe directory is not writable).
pub fn write_env_file(contents: &str) -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    let primary = default_env_write_path(exe.as_deref(), cwd.as_deref());

    match std::fs::write(&primary, contents) {
        Ok(()) => Ok(primary),
        Err(primary_err) => {
            if let Some(cwd_dir) = cwd {
                let fallback = cwd_dir.join(".env");
                if fallback != primary {
                    std::fs::write(&fallback, contents).with_context(|| {
                        format!(
                            "failed to write .env to '{}' ({primary_err}) or fallback '{}'",
                            primary.display(),
                            fallback.display()
                        )
                    })?;
                    return Ok(fallback);
                }
            }
            Err(primary_err)
                .with_context(|| format!("failed to write .env to '{}'", primary.display()))
        }
    }
}

/// Snapshot of current `.env`/environment values for pre-filling the settings window.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SetupSnapshot {
    pub token: String,
    pub guild_id: String,
    pub default_volume_percent: u16,
    pub idle_timeout_secs: u64,
    pub sponsorblock_enabled: bool,
    pub ytm_data_dir: String,
    pub rust_log: String,
}

/// Input values for formatting a complete `.env` file from the settings window.
#[derive(Clone, Debug)]
pub struct FullEnvInput<'a> {
    pub token: &'a str,
    pub guild_id: Option<&'a str>,
    pub default_volume_percent: u16,
    pub idle_timeout_secs: u64,
    pub sponsorblock_enabled: bool,
    pub ytm_data_dir: Option<&'a str>,
    pub rust_log: Option<&'a str>,
}

/// Read current `.env` / environment values into a pre-fillable settings snapshot.
pub fn read_setup_snapshot() -> SetupSnapshot {
    let _ = load_dotenv();
    let get = |k: &str| std::env::var(k).ok();
    let raw_token = get("DISCORD_TOKEN")
        .map(|s| s.trim().to_owned())
        .filter(|s| !is_token_missing_or_placeholder(Some(s.as_str())))
        .unwrap_or_default();
    let guild_id = non_empty(get("DISCORD_GUILD_ID")).unwrap_or_default();
    let default_volume_percent = non_empty(get("DEFAULT_VOLUME"))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|&v| v <= MAX_VOLUME_PERCENT)
        .unwrap_or(DEFAULT_VOLUME_PERCENT);
    let idle_timeout_secs = non_empty(get("IDLE_TIMEOUT_SECS"))
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS);
    let sponsorblock_enabled = non_empty(get("SPONSORBLOCK_ENABLED"))
        .and_then(|s| parse_bool(&s).ok())
        .unwrap_or(true);
    let ytm_data_dir = non_empty(get("YTM_DATA_DIR")).unwrap_or_default();
    let rust_log = non_empty(get("RUST_LOG")).unwrap_or_else(|| "info,ytm_cord=debug".to_owned());

    SetupSnapshot {
        token: raw_token,
        guild_id,
        default_volume_percent,
        idle_timeout_secs,
        sponsorblock_enabled,
        ytm_data_dir,
        rust_log,
    }
}

/// Format a complete `.env` file including volume, idle timeout, SponsorBlock, data dir, and log filter.
pub fn format_full_env_file(input: &FullEnvInput<'_>) -> anyhow::Result<String> {
    let trimmed_token = input.token.trim();
    if trimmed_token.is_empty() {
        bail!("DISCORD_TOKEN cannot be empty");
    }
    if trimmed_token == PLACEHOLDER_TOKEN {
        bail!("DISCORD_TOKEN cannot be the example placeholder value");
    }
    ensure_no_newlines("DISCORD_TOKEN", trimmed_token)?;

    anyhow::ensure!(
        input.default_volume_percent <= MAX_VOLUME_PERCENT,
        "DEFAULT_VOLUME must be between 0 and {MAX_VOLUME_PERCENT} (got {})",
        input.default_volume_percent
    );

    let mut lines = vec![
        "# Generated by ytm-cord control center".to_owned(),
        format!("DISCORD_TOKEN={}", format_env_value(trimmed_token)),
    ];

    if let Some(guild) = input.guild_id.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_no_newlines("DISCORD_GUILD_ID", guild)?;
        let parsed: u64 = guild
            .parse()
            .with_context(|| format!("invalid DISCORD_GUILD_ID '{guild}': expected integer"))?;
        anyhow::ensure!(
            parsed != 0,
            "invalid DISCORD_GUILD_ID '0': expected non-zero guild ID"
        );
        lines.push(format!("DISCORD_GUILD_ID={guild}"));
    }

    lines.push(format!("DEFAULT_VOLUME={}", input.default_volume_percent));
    lines.push(format!("IDLE_TIMEOUT_SECS={}", input.idle_timeout_secs));
    lines.push(format!(
        "SPONSORBLOCK_ENABLED={}",
        input.sponsorblock_enabled
    ));

    if let Some(dir) = input.ytm_data_dir.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_no_newlines("YTM_DATA_DIR", dir)?;
        lines.push(format!("YTM_DATA_DIR={}", format_env_value(dir)));
    }

    if let Some(log) = input.rust_log.map(str::trim).filter(|s| !s.is_empty()) {
        ensure_no_newlines("RUST_LOG", log)?;
        lines.push(format!("RUST_LOG={}", format_env_value(log)));
    }

    lines.push(String::new());
    Ok(lines.join("\n"))
}

/// Resolve an application data directory for logs and WebView2 state.
pub fn resolve_data_dir() -> PathBuf {
    let _ = load_dotenv();
    if let Some(dir) = non_empty(std::env::var("YTM_DATA_DIR").ok()) {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    if let Some(local) = non_empty(std::env::var("LOCALAPPDATA").ok()) {
        return PathBuf::from(local).join("ytm-cord");
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent().filter(|p| !p.as_os_str().is_empty())
    {
        return parent.to_path_buf();
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Resolve the log file path (`ytm-cord.log`) inside `YTM_DATA_DIR`, exe directory, or cwd.
pub fn resolve_log_path() -> PathBuf {
    let _ = load_dotenv();
    if let Some(dir) = non_empty(std::env::var("YTM_DATA_DIR").ok()) {
        return PathBuf::from(dir).join("ytm-cord.log");
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent().filter(|p| !p.as_os_str().is_empty())
    {
        return parent.join("ytm-cord.log");
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("ytm-cord.log")
}

fn ensure_no_newlines(key: &str, value: &str) -> anyhow::Result<()> {
    if value.contains('\n') || value.contains('\r') {
        bail!("{key} cannot contain newline characters");
    }
    Ok(())
}

fn format_env_value(value: &str) -> String {
    let needs_quotes = value
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '#' | '"' | '\'' | '=' | '$' | '\\'));
    if !needs_quotes {
        return value.to_owned();
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup_from<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> impl FnMut(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn missing_or_empty_token_fails_with_clear_error() {
        let err = BotConfig::from_lookup(lookup_from([])).unwrap_err();
        assert!(err.to_string().contains("DISCORD_TOKEN"), "{err:#}");

        let err = BotConfig::from_lookup(lookup_from([("DISCORD_TOKEN", "   ")])).unwrap_err();
        assert!(err.to_string().contains("DISCORD_TOKEN"), "{err:#}");

        let err = BotConfig::from_lookup(lookup_from([(
            "DISCORD_TOKEN",
            "your_discord_bot_token_here",
        )]))
        .unwrap_err();
        assert!(err.to_string().contains("placeholder"), "{err:#}");
    }

    #[test]
    fn defaults_are_applied_when_optional_vars_absent() {
        let cfg = BotConfig::from_lookup(lookup_from([("DISCORD_TOKEN", "real-token")])).unwrap();
        assert_eq!(cfg.discord_token, "real-token");
        assert_eq!(cfg.guild_id, None);
        assert!((cfg.default_volume - 1.0).abs() < f32::EPSILON);
        assert_eq!(cfg.idle_timeout_secs, 300);
        assert!(cfg.sponsorblock_enabled);
        assert_eq!(cfg.ytm_data_dir, None);
    }

    #[test]
    fn parses_all_optional_fields_and_validates_ranges() {
        let cfg = BotConfig::from_lookup(lookup_from([
            ("DISCORD_TOKEN", "  secret-token  "),
            ("DISCORD_GUILD_ID", "123456789012345678"),
            ("DEFAULT_VOLUME", "150"),
            ("IDLE_TIMEOUT_SECS", "0"),
            ("SPONSORBLOCK_ENABLED", "false"),
            ("YTM_DATA_DIR", "/tmp/ytm-cache"),
        ]))
        .unwrap();

        assert_eq!(cfg.discord_token, "secret-token");
        assert_eq!(cfg.guild_id, Some(GuildId::new(123456789012345678)));
        assert!((cfg.default_volume - 1.5).abs() < f32::EPSILON);
        assert_eq!(cfg.idle_timeout_secs, 0);
        assert!(!cfg.sponsorblock_enabled);
        assert_eq!(cfg.ytm_data_dir, Some(PathBuf::from("/tmp/ytm-cache")));

        let err = BotConfig::from_lookup(lookup_from([
            ("DISCORD_TOKEN", "ok"),
            ("DEFAULT_VOLUME", "151"),
        ]))
        .unwrap_err();
        assert!(err.to_string().contains("DEFAULT_VOLUME"), "{err:#}");

        let err = BotConfig::from_lookup(lookup_from([
            ("DISCORD_TOKEN", "ok"),
            ("DISCORD_GUILD_ID", "0"),
        ]))
        .unwrap_err();
        assert!(err.to_string().contains("DISCORD_GUILD_ID"), "{err:#}");

        let err = BotConfig::from_lookup(lookup_from([
            ("DISCORD_TOKEN", "ok"),
            ("SPONSORBLOCK_ENABLED", "maybe"),
        ]))
        .unwrap_err();
        assert!(err.to_string().contains("SPONSORBLOCK_ENABLED"), "{err:#}");
    }

    #[test]
    fn placeholder_or_empty_token_detection() {
        assert!(is_token_missing_or_placeholder(None));
        assert!(is_token_missing_or_placeholder(Some("")));
        assert!(is_token_missing_or_placeholder(Some("   ")));
        assert!(is_token_missing_or_placeholder(Some(
            "your_discord_bot_token_here"
        )));
        assert!(is_token_missing_or_placeholder(Some(
            "  your_discord_bot_token_here  "
        )));
        assert!(!is_token_missing_or_placeholder(Some("real-bot-token")));
    }

    #[test]
    fn format_env_file_rejects_empty_or_placeholder_token() {
        let err_empty = format_env_file("", None, true, None).unwrap_err();
        assert!(err_empty.to_string().contains("DISCORD_TOKEN"));

        let err_placeholder =
            format_env_file("your_discord_bot_token_here", None, true, None).unwrap_err();
        assert!(err_placeholder.to_string().contains("placeholder"));

        let err_newline = format_env_file("bad\ntoken", None, true, None).unwrap_err();
        assert!(err_newline.to_string().contains("newline"));
    }

    #[test]
    fn format_env_file_escapes_special_values_and_omits_empty_guild() {
        let content = format_env_file(
            "tok#with spaces",
            Some("  "),
            false,
            Some("/data/dir with spaces"),
        )
        .unwrap();

        assert!(content.contains("DISCORD_TOKEN=\"tok#with spaces\"\n"));
        assert!(!content.contains("DISCORD_GUILD_ID="));
        assert!(content.contains("SPONSORBLOCK_ENABLED=false\n"));
        assert!(content.contains("YTM_DATA_DIR=\"/data/dir with spaces\"\n"));

        let with_guild =
            format_env_file("simple-token", Some("123456789012345678"), true, None).unwrap();
        assert!(with_guild.contains("DISCORD_TOKEN=simple-token\n"));
        assert!(with_guild.contains("DISCORD_GUILD_ID=123456789012345678\n"));
        assert!(with_guild.contains("SPONSORBLOCK_ENABLED=true\n"));
    }

    #[test]
    fn resolves_exe_adjacent_env_before_cwd() {
        let temp = std::env::temp_dir().join(format!("ytm-cord-cfg-test-{}", uuid::Uuid::new_v4()));
        let exe_dir = temp.join("bin");
        let cwd_dir = temp.join("cwd");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&cwd_dir).unwrap();

        let exe_path = exe_dir.join("ytm-cord.exe");
        let exe_env = exe_dir.join(".env");
        let cwd_env = cwd_dir.join(".env");

        // Neither exists yet -> returns None for read, exe_dir/.env for write.
        assert_eq!(resolve_env_file_in(Some(&exe_path), Some(&cwd_dir)), None);
        assert_eq!(
            default_env_write_path(Some(&exe_path), Some(&cwd_dir)),
            exe_env
        );

        // Only cwd .env exists -> falls back to cwd .env.
        std::fs::write(&cwd_env, "DISCORD_TOKEN=cwd").unwrap();
        assert_eq!(
            resolve_env_file_in(Some(&exe_path), Some(&cwd_dir)),
            Some(cwd_env.clone())
        );

        // Both exist -> exe-adjacent .env wins.
        std::fs::write(&exe_env, "DISCORD_TOKEN=exe").unwrap();
        assert_eq!(
            resolve_env_file_in(Some(&exe_path), Some(&cwd_dir)),
            Some(exe_env)
        );

        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn formats_and_validates_full_env_file() {
        let formatted = format_full_env_file(&FullEnvInput {
            token: "real-bot-token",
            guild_id: Some("123456789012345678"),
            default_volume_percent: 85,
            idle_timeout_secs: 600,
            sponsorblock_enabled: false,
            ytm_data_dir: Some(r"C:\Audio Cache\ytm"),
            rust_log: Some("info,ytm_cord=debug"),
        })
        .unwrap();

        assert!(formatted.contains("DISCORD_TOKEN=real-bot-token"));
        assert!(formatted.contains("DISCORD_GUILD_ID=123456789012345678"));
        assert!(formatted.contains("DEFAULT_VOLUME=85"));
        assert!(formatted.contains("IDLE_TIMEOUT_SECS=600"));
        assert!(formatted.contains("SPONSORBLOCK_ENABLED=false"));
        assert!(formatted.contains("YTM_DATA_DIR=\"C:\\\\Audio Cache\\\\ytm\""));
        assert!(formatted.contains("RUST_LOG=\"info,ytm_cord=debug\""));

        let err = format_full_env_file(&FullEnvInput {
            token: "real-bot-token",
            guild_id: None,
            default_volume_percent: 200,
            idle_timeout_secs: 300,
            sponsorblock_enabled: true,
            ytm_data_dir: None,
            rust_log: None,
        })
        .unwrap_err();
        assert!(err.to_string().contains("DEFAULT_VOLUME"));
    }
}
