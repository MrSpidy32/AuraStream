use std::collections::HashSet;
use std::env;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMode {
    Primary,
    Secondary,
}

#[derive(Clone, Debug)]
pub struct MultiToken {
    pub name: String,
    pub value: String,
}

impl MultiToken {
    /// Values with >= 100 chars are treated as MTProto session strings.
    pub fn is_session_string(&self) -> bool {
        self.value.trim().len() >= 100
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub api_id: i32,
    pub api_hash: String,
    pub bot_token: String,
    pub multi_tokens: Vec<MultiToken>,
    pub flog_channel: i64,
    pub ulog_channel: Option<i64>,
    pub owner_ids: HashSet<i64>,
    pub auth_users: HashSet<i64>,
    pub premium_users: HashSet<i64>,
    pub banned_channels: HashSet<i64>,
    pub force_sub: bool,
    pub force_sub_id: Option<String>,
    pub updates_channel: Option<String>,
    pub bind_address: String,
    pub port: u16,
    pub public_base_url: String,
    pub mode: RunMode,
    pub data_dir: PathBuf,
    pub file_ttl_secs: u64,
    pub chunk_size: usize,
    pub stream_workers: usize,
    pub premium_stream_workers: usize,
    pub pool_size: usize,
    pub chunk_timeout_secs: u64,
    pub gate_shared_chunks: usize,
    pub gate_premium_chunks: usize,
    pub max_streams: usize,
    pub max_inflight_bytes: usize,
    pub link_hash_secret: String,
    pub shortlink_enabled: bool,
    pub shortlink_url: Option<String>,
    pub shortlink_api: Option<String>,
    pub dc_id: u8,
    pub use_webapp_button: bool,
    pub ban_alert: String,
    pub delete_private_source: bool,
    pub support_contact: Option<String>,
    pub free_daily_links: u64,
    pub free_downloads_per_link: u64,
    pub free_speed_mb_s: u64,
    pub premium_speed_mb_s: u64,
    pub keepalive_url: Option<String>,
    pub keepalive_interval_secs: u64,
}

pub fn parse_bool(raw: &str, default: bool) -> bool {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "y" | "t" | "on" | "enable" | "enabled" => true,
        "0" | "false" | "no" | "n" | "f" | "off" | "disable" | "disabled" => false,
        "" => default,
        _ => default,
    }
}

fn first_nonempty(keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

fn parse_i64_set(keys: &[&str]) -> HashSet<i64> {
    let mut set = HashSet::new();
    for key in keys {
        if let Ok(raw) = env::var(key) {
            for token in raw.split(|c: char| c.is_whitespace() || c == ',') {
                if let Ok(id) = token.trim().parse::<i64>() {
                    set.insert(id);
                }
            }
        }
    }
    set
}

fn parse_multi_tokens() -> Vec<MultiToken> {
    let mut entries: Vec<(String, String)> = env::vars()
        .filter(|(k, v)| k.starts_with("MULTI_TOKEN") && !v.trim().is_empty())
        .map(|(k, v)| (k, v.trim().to_string()))
        .collect();
    entries.sort_by(|a, b| {
        let num_a = a.0.strip_prefix("MULTI_TOKEN").and_then(|s| s.parse::<u32>().ok());
        let num_b = b.0.strip_prefix("MULTI_TOKEN").and_then(|s| s.parse::<u32>().ok());
        match (num_a, num_b) {
            (Some(na), Some(nb)) => na.cmp(&nb),
            _ => a.0.cmp(&b.0),
        }
    });
    entries
        .into_iter()
        .map(|(name, value)| MultiToken { name, value })
        .collect()
}

pub fn build_base_url(fqdn: &str, port: u16, has_ssl: bool, no_port: bool) -> String {
    let scheme = if has_ssl { "https" } else { "http" };
    let host = fqdn.trim().trim_end_matches('/');
    let host = host
        .strip_prefix("https://")
        .or_else(|| host.strip_prefix("http://"))
        .unwrap_or(host);
    if no_port || (has_ssl && port == 443) || (!has_ssl && port == 80) {
        format!("{scheme}://{host}/")
    } else {
        format!("{scheme}://{host}:{port}/")
    }
}

pub fn build_keepalive_url(
    explicit_url: Option<&str>,
    base_override: Option<&str>,
    public_base_url: &str,
    enabled: Option<bool>,
) -> Option<String> {
    if enabled == Some(false) {
        return None;
    }
    if let Some(u) = explicit_url.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(u.to_string());
    }
    if let Some(base) = base_override.map(str::trim).filter(|s| !s.is_empty()) {
        let trimmed = base.trim_end_matches('/');
        return Some(if trimmed.ends_with("/health") {
            trimmed.to_string()
        } else {
            format!("{trimmed}/health")
        });
    }
    let pb = public_base_url.trim().trim_end_matches('/');
    let is_local = pb.contains("://127.0.0.1")
        || pb.contains("://localhost")
        || pb.contains("://0.0.0.0");
    if enabled == Some(true) || (!is_local && (pb.starts_with("https://") || pb.starts_with("http://"))) {
        return Some(format!("{pb}/health"));
    }
    None
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let _ = dotenvy::dotenv();

        let api_id: i32 = first_nonempty(&["API_ID", "TELEGRAM_API_ID", "TELEGRAM_API"])
            .ok_or_else(|| "missing API_ID (or TELEGRAM_API_ID)".to_string())?
            .parse()
            .map_err(|e| format!("invalid API_ID: {e}"))?;
        let api_hash = first_nonempty(&["API_HASH", "TELEGRAM_API_HASH", "TELEGRAM_HASH"])
            .ok_or_else(|| "missing API_HASH (or TELEGRAM_API_HASH)".to_string())?;
        let bot_token = first_nonempty(&["BOT_TOKEN", "TELEGRAM_BOT_TOKEN", "MARC_BOT"])
            .ok_or_else(|| "missing BOT_TOKEN (or TELEGRAM_BOT_TOKEN / MARC_BOT)".to_string())?;
        let flog_channel: i64 = first_nonempty(&["FLOG_CHANNEL", "BIN_CHANNEL"])
            .ok_or_else(|| "missing FLOG_CHANNEL (or BIN_CHANNEL)".to_string())?
            .parse()
            .map_err(|e| format!("invalid FLOG_CHANNEL/BIN_CHANNEL: {e}"))?;
        let ulog_channel = first_nonempty(&["ULOG_CHANNEL", "NEW_USER_LOG"])
            .and_then(|v| v.parse::<i64>().ok());

        let mut owner_ids = parse_i64_set(&["OWNER_ID", "OWNER_IDS"]);
        let auth_users = parse_i64_set(&["AUTH_USERS"]);
        let mut premium_users = parse_i64_set(&["PREMIUM_USERS"]);
        for owner in &owner_ids {
            premium_users.insert(*owner);
        }
        if owner_ids.is_empty() && flog_channel > 0 {
            owner_ids.insert(flog_channel);
            premium_users.insert(flog_channel);
        }
        let banned_channels = parse_i64_set(&["BANNED_CHANNELS", "BAN_CHNL"]);

        let force_sub = first_nonempty(&["FORCE_SUB", "FORCE_UPDATES_CHANNEL"])
            .map(|v| parse_bool(&v, false))
            .unwrap_or(false);
        let force_sub_id = first_nonempty(&["FORCE_SUB_ID"]);
        let updates_channel = first_nonempty(&["UPDATES_CHANNEL"])
            .filter(|v| !v.eq_ignore_ascii_case("none"));

        let bind_address =
            first_nonempty(&["BIND_ADDRESS", "WEB_SERVER_BIND_ADDRESS"]).unwrap_or_else(|| "0.0.0.0".into());
        let port: u16 = first_nonempty(&["PORT"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(8080);
        let fqdn = first_nonempty(&["FQDN"]).unwrap_or_else(|| {
            if bind_address == "0.0.0.0" {
                "127.0.0.1".into()
            } else {
                bind_address.clone()
            }
        });
        let has_ssl = first_nonempty(&["HAS_SSL"])
            .map(|v| parse_bool(&v, false))
            .unwrap_or(false);
        let no_port = first_nonempty(&["NO_PORT"])
            .map(|v| parse_bool(&v, false))
            .unwrap_or(false);
        let public_base_url = first_nonempty(&["PUBLIC_BASE_URL", "RENDER_EXTERNAL_URL"])
            .map(|u| if u.ends_with('/') { u } else { format!("{u}/") })
            .unwrap_or_else(|| build_base_url(&fqdn, port, has_ssl, no_port));

        let mode = match first_nonempty(&["MODE"])
            .unwrap_or_else(|| "primary".into())
            .to_ascii_lowercase()
            .as_str()
        {
            "secondary" => RunMode::Secondary,
            _ => RunMode::Primary,
        };

        let data_dir = first_nonempty(&["DATA_DIR"])
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data"));
        let file_ttl_secs: u64 = first_nonempty(&["FILE_TTL_SECS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);

        let chunk_size: usize = first_nonempty(&["CHUNK_SIZE"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(1024 * 1024);
        let stream_workers: usize = first_nonempty(&["STREAM_WORKERS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(8)
            .max(1);
        let premium_stream_workers: usize = first_nonempty(&["PREMIUM_STREAM_WORKERS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(12)
            .max(stream_workers);
        let pool_size: usize = first_nonempty(&["POOL_SIZE"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(6)
            .max(1);
        let chunk_timeout_secs: u64 = first_nonempty(&["CHUNK_TIMEOUT_SECS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(12)
            .max(3);
        let gate_shared_chunks: usize = first_nonempty(&["GATE_SHARED_CHUNKS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(12)
            .max(1);
        let gate_premium_chunks: usize = first_nonempty(&["GATE_PREMIUM_CHUNKS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(12)
            .max(1);
        let max_streams: usize = first_nonempty(&["MAX_STREAMS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(64)
            .max(1);
        let max_inflight_bytes: usize = first_nonempty(&["MAX_INFLIGHT_BYTES"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(128 * 1024 * 1024)
            .max(chunk_size * 2);

        let link_hash_secret = first_nonempty(&["LINK_HASH_SECRET"])
            .unwrap_or_else(|| api_hash.clone());

        let shortlink_enabled = first_nonempty(&["SHORTLINK"])
            .map(|v| parse_bool(&v, false))
            .unwrap_or(false);
        let shortlink_url = first_nonempty(&["SHORTLINK_URL"]);
        let shortlink_api = first_nonempty(&["SHORTLINK_API"]);
        let dc_id: u8 = first_nonempty(&["TG_DC_ID"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        let use_webapp_button = has_ssl
            || public_base_url.starts_with("https://")
            || first_nonempty(&["USE_WEBAPP_BUTTON"])
                .map(|v| parse_bool(&v, false))
                .unwrap_or(false);
        let ban_alert = first_nonempty(&["BAN_ALERT"])
            .unwrap_or_else(|| "Sorry, you are banned from using this bot.".into());
        let delete_private_source = first_nonempty(&["DELETE_PRIVATE_SOURCE"])
            .map(|v| parse_bool(&v, false))
            .unwrap_or(false);
        let support_contact = first_nonempty(&["SUPPORT_CONTACT", "BRAND_HANDLE"]);
        let free_daily_links: u64 = first_nonempty(&["FREE_DAILY_LINKS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(12);
        let free_downloads_per_link: u64 = first_nonempty(&["FREE_DOWNLOADS_PER_LINK"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(3);
        let free_speed_mb_s: u64 = first_nonempty(&["FREE_SPEED_MB_S"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let premium_speed_mb_s: u64 = first_nonempty(&["PREMIUM_SPEED_MB_S"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(60);
        let keepalive_enabled = first_nonempty(&["KEEPALIVE_ENABLED", "SELF_PING"])
            .map(|v| parse_bool(&v, true));
        let keepalive_url = build_keepalive_url(
            first_nonempty(&["KEEPALIVE_URL", "SELF_PING_URL", "PING_URL"]).as_deref(),
            first_nonempty(&["KEEPALIVE_BASE_URL", "RENDER_EXTERNAL_URL"]).as_deref(),
            &public_base_url,
            keepalive_enabled,
        );
        let keepalive_interval_secs: u64 = first_nonempty(&["KEEPALIVE_INTERVAL_SECS", "PING_INTERVAL_SECS"])
            .and_then(|v| v.parse().ok())
            .unwrap_or(300)
            .max(30);

        Ok(Self {
            api_id,
            api_hash,
            bot_token,
            multi_tokens: parse_multi_tokens(),
            flog_channel,
            ulog_channel,
            owner_ids,
            auth_users,
            premium_users,
            banned_channels,
            force_sub,
            force_sub_id,
            updates_channel,
            bind_address,
            port,
            public_base_url,
            mode,
            data_dir,
            file_ttl_secs,
            chunk_size,
            stream_workers,
            premium_stream_workers,
            pool_size,
            chunk_timeout_secs,
            gate_shared_chunks,
            gate_premium_chunks,
            max_streams,
            max_inflight_bytes,
            link_hash_secret,
            shortlink_enabled,
            shortlink_url,
            shortlink_api,
            dc_id,
            use_webapp_button,
            ban_alert,
            delete_private_source,
            support_contact,
            free_daily_links,
            free_downloads_per_link,
            free_speed_mb_s,
            premium_speed_mb_s,
            keepalive_url,
            keepalive_interval_secs,
        })
    }

    pub fn is_owner(&self, user_id: i64) -> bool {
        self.owner_ids.contains(&user_id)
    }

    pub fn is_authorized(&self, user_id: i64) -> bool {
        self.auth_users.is_empty()
            || self.auth_users.contains(&user_id)
            || self.owner_ids.contains(&user_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bool_handles_false_strings_properly() {
        assert!(!parse_bool("false", true));
        assert!(!parse_bool("False", true));
        assert!(!parse_bool("0", true));
        assert!(!parse_bool("no", true));
        assert!(!parse_bool("disable", true));
        assert!(parse_bool("true", false));
        assert!(parse_bool("YES", false));
        assert!(parse_bool("1", false));
        assert!(parse_bool("", true));
        assert!(!parse_bool("", false));
    }

    #[test]
    fn build_base_url_handles_ssl_and_ports() {
        assert_eq!(build_base_url("example.com", 443, true, false), "https://example.com/");
        assert_eq!(build_base_url("example.com", 8080, true, true), "https://example.com/");
        assert_eq!(build_base_url("127.0.0.1", 8080, false, false), "http://127.0.0.1:8080/");
        assert_eq!(build_base_url("https://my.host/", 8080, true, true), "https://my.host/");
    }

    #[test]
    fn build_keepalive_url_respects_overrides_and_localhost() {
        assert_eq!(
            build_keepalive_url(None, None, "https://app.onrender.com/", None),
            Some("https://app.onrender.com/health".to_string())
        );
        assert_eq!(
            build_keepalive_url(None, None, "http://127.0.0.1:8080/", None),
            None
        );
        assert_eq!(
            build_keepalive_url(None, Some("https://my.app/"), "http://127.0.0.1:8080/", None),
            Some("https://my.app/health".to_string())
        );
        assert_eq!(
            build_keepalive_url(Some("https://custom.host/ping"), None, "https://app.onrender.com/", None),
            Some("https://custom.host/ping".to_string())
        );
        assert_eq!(
            build_keepalive_url(None, Some("https://my.app/"), "https://app.onrender.com/", Some(false)),
            None
        );
    }
}
