use auragram::types;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut size = bytes as f64;
    let mut idx = 0;
    while size >= 1024.0 && idx < UNITS.len() - 1 {
        size /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.2} {}", UNITS[idx])
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut size = bytes as f64;
    let mut idx = 0;
    while size >= 1024.0 && idx < UNITS.len() - 1 {
        size /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.2} {}", UNITS[idx])
    }
}

pub fn media_type_label(mime: &str) -> &'static str {
    let m = mime.to_ascii_lowercase();
    if m.starts_with("video/") {
        "Video"
    } else if m.starts_with("audio/") {
        "Audio"
    } else if m.starts_with("image/") {
        "Image"
    } else {
        "Document"
    }
}

pub fn format_validity(secs: u64) -> String {
    if secs == 0 {
        return "Persistent (no expiry)".to_string();
    }
    if secs == 3_600 {
        return "1 hour".to_string();
    }
    if secs % 86_400 == 0 {
        let days = secs / 86_400;
        return if days == 1 {
            "24 hours".to_string()
        } else {
            format!("{days} days")
        };
    }
    if secs % 3_600 == 0 {
        let hours = secs / 3_600;
        return format!("{hours} hours");
    }
    readable_time(secs)
}

pub fn readable_time(mut secs: u64) -> String {
    let days = secs / 86_400;
    secs %= 86_400;
    let hours = secs / 3_600;
    secs %= 3_600;
    let mins = secs / 60;
    secs %= 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days}d"));
    }
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if mins > 0 {
        parts.push(format!("{mins}m"));
    }
    parts.push(format!("{secs}s"));
    parts.join(" ")
}

/// Deterministic 6-char hex hash for short `/{hash}{msg_id}` links.
pub fn compute_hash6(secret: &str, doc_id: i64, msg_id: i32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hasher.update(b":");
    hasher.update(doc_id.to_le_bytes());
    hasher.update(b":");
    hasher.update(msg_id.to_le_bytes());
    hex::encode(hasher.finalize())[..6].to_string()
}

pub fn random_file_id() -> String {
    let bytes: [u8; 6] = rand::random();
    hex::encode(bytes)
}

pub fn guess_mime(file_name: &str, fallback: &str) -> String {
    let trimmed = fallback.trim();
    if !trimmed.is_empty() && trimmed != "application/octet-stream" {
        return trimmed.to_string();
    }
    let ext = file_name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" | "log" | "md" => "text/plain; charset=utf-8",
        "json" => "application/json",
        _ => {
            if !trimmed.is_empty() {
                trimmed
            } else {
                "application/octet-stream"
            }
        }
    }
    .to_string()
}

pub fn is_streamable_media(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    m.starts_with("video/") || m.starts_with("audio/")
}

pub fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn sanitize_filename_header(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '"' | '\\' | '\r' | '\n' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
}

pub fn read_proc_mem_mib() -> (f64, f64) {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return (0.0, 0.0);
    };
    let mut rss_kib = 0.0;
    let mut hwm_kib = 0.0;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            if let Some(v) = rest.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                rss_kib = v;
            }
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            if let Some(v) = rest.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                hwm_kib = v;
            }
        }
    }
    (rss_kib / 1024.0, hwm_kib / 1024.0)
}

pub fn parse_bot_user_id(token: &str) -> Option<u64> {
    token.trim().split(':').next()?.parse::<u64>().ok()
}

pub fn parse_hash_and_msg_id(segment: &str) -> Option<(String, i32)> {
    if segment.len() <= 6 {
        return None;
    }
    let (hash, id_part) = segment.split_at(6);
    if !hash.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let msg_id: i32 = id_part.parse().ok()?;
    if msg_id <= 0 {
        return None;
    }
    Some((hash.to_string(), msg_id))
}

pub fn url_btn(text: impl Into<String>, url: impl Into<String>) -> types::KeyboardInlineButton {
    types::KeyboardInlineButton::KeyboardInlineButton(types::ctor::KeyboardInlineButton {
        style: None,
        text: text.into(),
        r#type: Box::new(types::InlineButtonType::InlineButtonTypeUrl(
            types::ctor::InlineButtonTypeUrl { url: url.into() },
        )),
    })
}

pub fn webview_btn(text: impl Into<String>, url: impl Into<String>) -> types::KeyboardInlineButton {
    types::KeyboardInlineButton::KeyboardInlineButton(types::ctor::KeyboardInlineButton {
        style: None,
        text: text.into(),
        r#type: Box::new(types::InlineButtonType::InlineButtonTypeWebView(
            types::ctor::InlineButtonTypeWebView { url: url.into() },
        )),
    })
}

pub fn callback_btn(
    text: impl Into<String>,
    data: impl AsRef<[u8]>,
) -> types::KeyboardInlineButton {
    types::KeyboardInlineButton::KeyboardInlineButton(types::ctor::KeyboardInlineButton {
        style: None,
        text: text.into(),
        r#type: Box::new(types::InlineButtonType::InlineButtonTypeCallback(
            types::ctor::InlineButtonTypeCallback {
                requires_password: false,
                data: auragram::tl::primitives::TlBytes(data.as_ref().to_vec()),
            },
        )),
    })
}

pub fn inline_markup(rows: Vec<Vec<types::KeyboardInlineButton>>) -> types::ReplyMarkup {
    types::ReplyMarkup::ReplyInlineMarkup(types::ctor::ReplyInlineMarkup {
        force_reply: false,
        rows: rows
            .into_iter()
            .map(|buttons| {
                types::KeyboardInlineButtonRow::KeyboardInlineButtonRow(
                    types::ctor::KeyboardInlineButtonRow { buttons },
                )
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash6_and_parser_roundtrip() {
        let h = compute_hash6("secret", 123456789, 42);
        assert_eq!(h.len(), 6);
        assert_eq!(h, compute_hash6("secret", 123456789, 42));
        assert_ne!(h, compute_hash6("other", 123456789, 42));
        let path = format!("{h}42");
        assert_eq!(parse_hash_and_msg_id(&path), Some((h, 42)));
        assert_eq!(parse_hash_and_msg_id("short"), None);
        assert_eq!(parse_hash_and_msg_id("abcdef-5"), None);
    }

    #[test]
    fn formatting_helpers_behave() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1024), "1.00 KiB");
        assert_eq!(human_size(1024 * 1024), "1.00 MB");
        assert_eq!(media_type_label("video/x-matroska"), "Video");
        assert_eq!(media_type_label("audio/mpeg"), "Audio");
        assert_eq!(media_type_label("image/png"), "Image");
        assert_eq!(media_type_label("application/pdf"), "Document");
        assert_eq!(format_validity(0), "Persistent (no expiry)");
        assert_eq!(format_validity(86_400), "24 hours");
        assert_eq!(format_validity(21_600), "6 hours");
        assert_eq!(readable_time(3661), "1h 1m 1s");
        assert_eq!(guess_mime("movie.mkv", ""), "video/x-matroska");
        assert_eq!(guess_mime("file.bin", "application/octet-stream"), "application/octet-stream");
        assert!(is_streamable_media("video/mp4"));
        assert!(!is_streamable_media("application/pdf"));
        assert_eq!(parse_bot_user_id("9175808462:ABCdef"), Some(9175808462));
    }
}
