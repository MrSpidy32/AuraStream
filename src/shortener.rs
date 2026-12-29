use crate::config::Config;
use crate::utils::random_file_id;
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone)]
pub struct Shortener {
    enabled: bool,
    domain: Option<String>,
    api_key: Option<String>,
    http: Client,
}

impl Shortener {
    pub fn from_config(cfg: &Config) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            enabled: cfg.shortlink_enabled && cfg.shortlink_url.is_some() && cfg.shortlink_api.is_some(),
            domain: cfg.shortlink_url.clone(),
            api_key: cfg.shortlink_api.clone(),
            http,
        }
    }

    pub async fn shorten(&self, url: &str) -> String {
        if !self.enabled {
            return url.to_string();
        }
        let (Some(domain), Some(api_key)) = (&self.domain, &self.api_key) else {
            return url.to_string();
        };
        let host = domain
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/');
        let alias = &random_file_id()[..8];
        let resp = self
            .http
            .get(format!("https://{host}/api"))
            .query(&[("api", api_key.as_str()), ("url", url), ("alias", alias)])
            .send()
            .await;
        let Ok(resp) = resp else {
            return url.to_string();
        };
        let status_ok = resp.status().is_success();
        let Ok(json) = resp.json::<Value>().await else {
            return url.to_string();
        };
        if json.get("status").and_then(Value::as_str) == Some("success") || status_ok {
            if let Some(short) = json.get("shortenedUrl").and_then(Value::as_str) {
                if !short.is_empty() {
                    return short.to_string();
                }
            }
        }
        url.to_string()
    }
}
