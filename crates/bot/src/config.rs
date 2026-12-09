//! Environment and `.env` configuration for `ytm-cord`.

use std::num::NonZeroU64;
use std::path::PathBuf;

use anyhow::{Context, bail};
use serenity::model::id::GuildId;

const PLACEHOLDER_TOKEN: &str = "your_discord_bot_token_here";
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
    /// Load and validate configuration from `.env` (if present) and process environment variables.
    pub fn from_env() -> anyhow::Result<Self> {
        let _ = dotenvy::dotenv();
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
}
