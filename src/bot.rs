use crate::config::Config;
use crate::db::{ClientDocRef, FileRecord, MetaDb};
use crate::fleet::Fleet;
use crate::shortener::Shortener;
use crate::streaming::StreamEngine;
use crate::utils::{
    callback_btn, compute_hash6, escape_html, format_validity, guess_mime, human_size,
    inline_markup, is_streamable_media, media_type_label, read_proc_mem_mib, readable_time,
    unix_now, url_btn,
};
use auragram::{
    Client, Dispatcher, UpdateContext, UpdateFilter, channels, document_from_media, messages,
    peer_numeric_id, types,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

const PAGE_SIZE: usize = 8;

#[derive(Clone)]
pub struct BotCtx {
    pub config: Arc<Config>,
    pub db: MetaDb,
    pub fleet: Arc<Fleet>,
    pub engine: Arc<StreamEngine>,
    pub shortener: Shortener,
    pub start_time: Instant,
}

pub fn register_handlers(dispatcher: &Arc<Dispatcher>, ctx: BotCtx) -> impl std::future::Future<Output = ()> + '_ {
    async move {
        let msg_ctx = ctx.clone();
        dispatcher
            .on(UpdateFilter::IncomingMessage, move |update_ctx: UpdateContext| {
                let ctx = msg_ctx.clone();
                async move {
                    if let Err(err) = handle_incoming_message(ctx, update_ctx).await {
                        warn!(error = %err, "message handler error");
                    }
                }
            })
            .await;

        let cb_ctx = ctx.clone();
        dispatcher
            .on(UpdateFilter::CallbackQuery, move |update_ctx: UpdateContext| {
                let ctx = cb_ctx.clone();
                async move {
                    if let Err(err) = handle_callback_query(ctx, update_ctx).await {
                        warn!(error = %err, "callback handler error");
                    }
                }
            })
            .await;
    }
}

fn sender_user_id(msg: &types::ctor::Message) -> Option<i64> {
    if let Some(from) = &msg.from_id {
        return Some(peer_numeric_id(from));
    }
    match msg.peer_id.as_ref() {
        types::Peer::PeerUser(u) => Some(u.user_id),
        _ => None,
    }
}

fn peer_id_signed(peer: &types::Peer) -> i64 {
    peer_numeric_id(peer)
}

async fn check_force_sub(ctx: &BotCtx, client: &Arc<Client>, user_id: i64, chat_peer: &types::InputPeer) -> bool {
    if !ctx.config.force_sub {
        return true;
    }
    let Some(target) = ctx
        .config
        .force_sub_id
        .as_deref()
        .or(ctx.config.updates_channel.as_deref())
    else {
        return true;
    };
    let Ok(peer) = client.resolve_peer_ref(target).await else {
        return true;
    };
    let types::InputPeer::InputPeerChannel(ch) = peer else {
        return true;
    };
    let channel = types::InputChannel::InputChannel(types::ctor::InputChannel {
        channel_id: ch.channel_id,
        access_hash: ch.access_hash,
    });
    let Ok(user_peer) = client.resolve_peer_ref(user_id).await else {
        return true;
    };
    match channels::get_participant(client.clone(), channel, user_peer).await {
        Ok(types::ChannelParticipant::ChannelParticipantBanned(_)) => {
            let _ = messages::send_html(
                client.clone(),
                chat_peer.clone(),
                &escape_html(&ctx.config.ban_alert),
            )
            .await;
            false
        }
        Ok(_) => true,
        Err(_) => {
            let join_url = ctx
                .config
                .updates_channel
                .as_deref()
                .map(|u| format!("https://t.me/{}", u.trim_start_matches('@')))
                .unwrap_or_else(|| "https://t.me/".into());
            let markup = inline_markup(vec![vec![url_btn("Join Updates Channel", join_url)]]);
            let _ = messages::send_html_with_markup(
                client.clone(),
                chat_peer.clone(),
                "<b>Join our updates channel to use this bot.</b>",
                markup,
            )
            .await;
            false
        }
    }
}

fn brand_handle(cfg: &Config, bot_username: &str) -> String {
    cfg.support_contact
        .as_deref()
        .or(cfg.updates_channel.as_deref())
        .unwrap_or(bot_username)
        .trim()
        .trim_start_matches('@')
        .to_string()
}

fn friendly_name(ctx: &BotCtx, client: &Client, user_id: i64) -> String {
    if let Some(name) = client.user_display_name(user_id).filter(|s| !s.trim().is_empty()) {
        return name;
    }
    if let Ok(Some(u)) = ctx.db.get_user(user_id) {
        if !u.first_name.trim().is_empty() && u.first_name != format!("user_{user_id}") {
            return u.first_name;
        }
    }
    "there".to_string()
}

fn start_text(bot_username: &str, first_name: &str, file_ttl_secs: u64) -> String {
    let validity_line = if file_ttl_secs == 0 {
        "Persistent links".to_string()
    } else if file_ttl_secs % 3_600 == 0 {
        format!("{}-hour link validity", file_ttl_secs / 3_600)
    } else {
        format!("{} link validity", readable_time(file_ttl_secs))
    };
    format!(
        "👋 Welcome to <b>@{}</b>!\n\n\
         Hey {},\n\n\
         📤 <b>How to use:</b>\n\
         ├ Send me any file or video\n\
         └ I'll provide you with download/stream links\n\n\
         💡 <b>Features:</b>\n\
         ├ Direct download links\n\
         ├ Online streaming\n\
         ├ Zero Ads\n\
         └ {validity_line}\n\n\
         ✨ Join our channel for updates and support!",
        escape_html(bot_username),
        escape_html(first_name),
    )
}

fn info_text(ctx: &BotCtx, user_id: i64) -> String {
    let is_owner = ctx.config.is_owner(user_id);
    let is_premium = is_owner
        || ctx.config.premium_users.contains(&user_id)
        || ctx.db.is_premium(user_id).unwrap_or(false);
    let daily = ctx.db.user_daily_links(user_id).unwrap_or(0);
    let support = brand_handle(&ctx.config, &ctx.fleet.primary.username);

    if is_premium {
        let plan_label = if is_owner {
            "PREMIUM (Fast Lane • Owner)"
        } else {
            "PREMIUM (Fast Lane)"
        };
        format!(
            "📊 <b>Your Statistics</b>\n\n\
             👤 <b>User Details</b>\n\
             ├ Plan: <b>{plan_label}</b>\n\
             ├ Links: <b>{daily}/Unlimited</b>\n\
             ├ Downloads: <b>Unlimited</b>\n\
             ├ Speed: <b>Up to {} MB/s</b>\n\
             └ Expiry: <b>Forever</b>\n\n\
             ⚡ Priority fast lane enabled",
            ctx.config.premium_speed_mb_s,
        )
    } else {
        format!(
            "📊 <b>Your Statistics</b>\n\n\
             👤 <b>User Details</b>\n\
             ├ Plan: <b>FREE</b>\n\
             ├ Links: <b>{daily}/{} per day</b>\n\
             ├ Downloads: <b>{} per link</b>\n\
             ├ Speed: <b>Up to {} MB/s</b>\n\
             └ Expiry: <b>Forever</b>\n\n\
             💬 Contact @{} to upgrade your plan",
            ctx.config.free_daily_links,
            ctx.config.free_downloads_per_link,
            ctx.config.free_speed_mb_s,
            escape_html(&support),
        )
    }
}

fn help_text(cfg: &Config) -> String {
    let ttl_note = if cfg.file_ttl_secs == 0 {
        "Links are persistent until deleted via <code>/files</code> or <b>Revoke</b>.".to_string()
    } else {
        format!(
            "Links automatically expire after <b>{}</b>.",
            format_validity(cfg.file_ttl_secs)
        )
    };
    format!(
        "<b>How to use AuraStream</b>\n\n\
         1. Send any document, video, audio, photo, voice, or animation.\n\
         2. Receive direct HTTP <code>Range</code>-capable download &amp; stream links.\n\
         3. Add me as admin in a channel to attach Download/Stream buttons to posts.\n\n\
         {ttl_note}\n\n\
         <b>User Commands</b>\n\
         • <code>/start</code> — Welcome &amp; deep-links\n\
         • <code>/info</code> — Your plan, limits &amp; statistics\n\
         • <code>/files</code> — Manage &amp; delete your files\n\
         • <code>/help</code> — Show this help\n\
         • <code>/about</code> — Engine &amp; version info\n\n\
         <b>Admin Commands</b>\n\
         • <code>/status</code>, <code>/users</code>, <code>/ban</code>, <code>/unban</code>, <code>/premium</code>, <code>/unpremium</code>, <code>/del</code>, <code>/broadcast</code>"
    )
}

fn about_text(bot_username: &str) -> String {
    let (rss, hwm) = read_proc_mem_mib();
    format!(
        "<b>AuraStream v{}</b>\n\
         • Bot: <b>@{}</b>\n\
         • Engine: <b>auragram v1.0.2</b> (Pure Rust MTProto)\n\
         • Storage: <b>redb</b> (zero external DB required)\n\
         • Scheduler: <b>Fair Worker Scaling + Least-Loaded Fleet</b>\n\
         • Memory: <code>{rss:.1} MiB</code> RSS (<code>{hwm:.1} MiB</code> peak)",
        env!("CARGO_PKG_VERSION"),
        escape_html(bot_username)
    )
}

fn nav_markup(cfg: &Config, active: &str) -> types::ReplyMarkup {
    let mut row = Vec::new();
    if active != "home" {
        row.push(callback_btn("Home", b"home"));
    }
    if active != "info" {
        row.push(callback_btn("Info", b"info"));
    }
    if active != "help" {
        row.push(callback_btn("Help", b"help"));
    }
    if active != "about" {
        row.push(callback_btn("About", b"about"));
    }
    row.push(callback_btn("Close", b"close"));
    let mut rows = vec![row];
    if let Some(ch) = &cfg.updates_channel {
        rows.push(vec![url_btn(
            "Updates Channel",
            format!("https://t.me/{}", ch.trim_start_matches('@')),
        )]);
    }
    inline_markup(rows)
}

fn format_file_details(
    file_name: &str,
    mime_type: &str,
    size: u64,
    dl_link: &str,
    watch_link: Option<&str>,
    validity_secs: Option<u64>,
    brand: &str,
) -> String {
    let type_label = media_type_label(mime_type);
    let size_label = human_size(size);
    let stream_block = match watch_link {
        Some(url) => format!(
            "\n\n▶️ Stream Link:\n<a href=\"{}\">Click Here</a>",
            escape_html(url)
        ),
        None => String::new(),
    };
    let validity_line = match validity_secs {
        Some(secs) if secs > 0 => format!("⚠️ Link valid for {}", format_validity(secs)),
        _ => "⚠️ Link does not expire".to_string(),
    };
    format!(
        "📁 File Details\n\n\
         • Name: {}\n\
         • Type: {type_label}\n\
         • Size: {size_label}\n\n\n\
         🔗 Download Link:\n\
         {}{stream_block}\n\n\
         {validity_line}\n\n\
         ✨ @{}",
        escape_html(file_name),
        escape_html(dl_link),
        escape_html(brand),
    )
}

async fn build_file_reply(
    ctx: &BotCtx,
    rec: &FileRecord,
    include_revoke: bool,
) -> (String, types::ReplyMarkup) {
    let base = &ctx.config.public_base_url;
    let dl_raw = format!("{base}dl/{}", rec.id);
    let watch_raw = format!("{base}watch/{}", rec.id);

    let dl_link = ctx.shortener.shorten(&dl_raw).await;
    let streamable = is_streamable_media(&rec.mime_type);
    let watch_link = if streamable {
        Some(ctx.shortener.shorten(&watch_raw).await)
    } else {
        None
    };
    let validity_secs = rec
        .expires_at
        .map(|exp| exp.saturating_sub(rec.created_at).max(1));
    let brand = brand_handle(&ctx.config, &ctx.fleet.primary.username);

    let text = format_file_details(
        &rec.file_name,
        &rec.mime_type,
        rec.size,
        &dl_link,
        watch_link.as_deref(),
        validity_secs,
        &brand,
    );

    let mut rows = Vec::new();
    if let Some(wlink) = watch_link {
        rows.push(vec![
            url_btn("▶️ Stream", wlink),
            url_btn("📥 Download", dl_link),
        ]);
    } else {
        rows.push(vec![url_btn("📥 Download", dl_link)]);
    }

    if include_revoke {
        rows.push(vec![callback_btn(
            "Revoke",
            format!("delpvt_{}", rec.id).as_bytes(),
        )]);
    }

    (text, inline_markup(rows))
}

async fn render_files_page(
    ctx: &BotCtx,
    user_id: i64,
    page: usize,
) -> Result<(String, types::ReplyMarkup), String> {
    let (items, total) = ctx.db.list_user_files(user_id, page, PAGE_SIZE)?;
    let total_pages = total.div_ceil(PAGE_SIZE).max(1);
    let page = page.clamp(1, total_pages);

    let mut rows = Vec::new();
    for item in &items {
        let label = format!("{} ({})", truncate(&item.file_name, 34), human_size(item.size));
        rows.push(vec![callback_btn(
            label,
            format!("file_{}_{}", item.id, page).as_bytes(),
        )]);
    }
    if items.is_empty() {
        rows.push(vec![callback_btn("No files stored yet", b"noop")]);
    }
    if total_pages > 1 {
        let prev = if page > 1 {
            callback_btn("◀", format!("files_{}", page - 1).as_bytes())
        } else {
            callback_btn("•", b"noop")
        };
        let next = if page < total_pages {
            callback_btn("▶", format!("files_{}", page + 1).as_bytes())
        } else {
            callback_btn("•", b"noop")
        };
        rows.push(vec![
            prev,
            callback_btn(format!("{page}/{total_pages}"), b"noop"),
            next,
        ]);
    }
    rows.push(vec![callback_btn("Close", b"close")]);

    let text = format!("<b>Your Stored Files</b> (total: <code>{total}</code>)");
    Ok((text, inline_markup(rows)))
}

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let prefix: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

async fn handle_incoming_message(ctx: BotCtx, uctx: UpdateContext) -> Result<(), String> {
    let Some(msg) = uctx.message() else {
        return Ok(());
    };
    let client = uctx.client.clone();
    let chat_id = peer_id_signed(&msg.peer_id);

    if msg.post {
        return handle_channel_post(ctx, client, msg, chat_id).await;
    }
    if chat_id <= 0 {
        return Ok(());
    }
    let Some(user_id) = sender_user_id(msg) else {
        return Ok(());
    };
    let chat_peer = client
        .resolve_peer_ref(chat_id)
        .await
        .map_err(|e| format!("resolve chat {chat_id}: {e}"))?;

    if !ctx.config.is_authorized(user_id) {
        return Ok(());
    }
    if ctx.db.is_banned(user_id).unwrap_or(false) {
        let _ = messages::send_html(client, chat_peer, &escape_html(&ctx.config.ban_alert)).await;
        return Ok(());
    }

    let display_name = client
        .user_display_name(user_id)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("user_{user_id}"));
    let is_new = ctx
        .db
        .upsert_user(user_id, display_name, None)
        .unwrap_or(false);
    if is_new {
        if let Some(ulog) = ctx.config.ulog_channel {
            if let Ok(upeer) = client.resolve_peer_ref(ulog).await {
                let _ = messages::send_html(
                    client.clone(),
                    upeer,
                    &format!("#NewUser\n<b>User ID:</b> <code>{user_id}</code>"),
                )
                .await;
            }
        }
    }

    let text = msg.message.trim();
    if text.starts_with('/') {
        let (cmd, arg) = match text.split_once(char::is_whitespace) {
            Some((c, rest)) => (c, rest.trim()),
            None => (text, ""),
        };
        let cmd = cmd.split('@').next().unwrap_or(cmd).to_ascii_lowercase();
        return handle_command(ctx, client, msg, user_id, chat_peer, &cmd, arg).await;
    }

    if msg.media.is_some() {
        if !check_force_sub(&ctx, &client, user_id, &chat_peer).await {
            return Ok(());
        }
        return handle_private_media(ctx, client, msg, user_id, chat_id, chat_peer).await;
    }

    Ok(())
}

async fn handle_command(
    ctx: BotCtx,
    client: Arc<Client>,
    msg: &types::ctor::Message,
    user_id: i64,
    chat_peer: types::InputPeer,
    cmd: &str,
    arg: &str,
) -> Result<(), String> {
    match cmd {
        "/start" => {
            if !check_force_sub(&ctx, &client, user_id, &chat_peer).await {
                return Ok(());
            }
            if let Some(file_id) = arg.strip_prefix("stream_") {
                if let Some(rec) = ctx.db.get_file(file_id)? {
                    let (text, markup) = build_file_reply(&ctx, &rec, false).await;
                    let _ = messages::send_html_with_markup(client, chat_peer, text, markup).await;
                } else {
                    let _ = messages::send_html(client, chat_peer, "<b>File not found or expired.</b>").await;
                }
                return Ok(());
            }
            if let Some(file_id) = arg.strip_prefix("file_") {
                if let Some(rec) = ctx.db.get_file(file_id)? {
                    let doc = rec.to_sent_document_for(ctx.fleet.primary.user_id);
                    if let Some(input_doc) = doc.input_document() {
                        let media = types::InputMedia::InputMediaDocument(
                            types::ctor::InputMediaDocument {
                                spoiler: false,
                                id: Box::new(input_doc),
                                video_cover: None,
                                video_timestamp: None,
                                ttl_seconds: None,
                                query: None,
                            },
                        );
                        let _ = messages::send_input_media(
                            client,
                            chat_peer,
                            media,
                            rec.file_name,
                            None,
                        )
                        .await;
                    } else {
                        let (text, markup) = build_file_reply(&ctx, &rec, false).await;
                        let _ = messages::send_html_with_markup(client, chat_peer, text, markup).await;
                    }
                } else {
                    let _ = messages::send_html(client, chat_peer, "<b>File not found or expired.</b>").await;
                }
                return Ok(());
            }
            let first_name = friendly_name(&ctx, &client, user_id);
            let _ = messages::send_html_with_markup(
                client,
                chat_peer,
                start_text(&ctx.fleet.primary.username, &first_name, ctx.config.file_ttl_secs),
                nav_markup(&ctx.config, "home"),
            )
            .await;
        }
        "/info" => {
            let _ = messages::send_html_with_markup(
                client,
                chat_peer,
                info_text(&ctx, user_id),
                nav_markup(&ctx.config, "info"),
            )
            .await;
        }
        "/help" => {
            let _ = messages::send_html_with_markup(
                client,
                chat_peer,
                help_text(&ctx.config),
                nav_markup(&ctx.config, "help"),
            )
            .await;
        }
        "/about" => {
            let _ = messages::send_html_with_markup(
                client,
                chat_peer,
                about_text(&ctx.fleet.primary.username),
                nav_markup(&ctx.config, "about"),
            )
            .await;
        }
        "/files" => {
            let (text, markup) = render_files_page(&ctx, user_id, 1).await?;
            let _ = messages::send_html_with_markup(client, chat_peer, text, markup).await;
        }
        "/status" if ctx.config.is_owner(user_id) => {
            let (rss, hwm) = read_proc_mem_mib();
            let uptime = readable_time(ctx.start_time.elapsed().as_secs());
            let loads = ctx
                .fleet
                .loads_snapshot()
                .into_iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join(", ");
            let text = format!(
                "<b>AuraStream Status</b>\n\n\
                 • Uptime: <code>{uptime}</code>\n\
                 • Fleet Clients: <code>{}</code> ({loads})\n\
                 • Active Streams: <code>{}</code> (free permits: <code>{}</code>)\n\
                 • MemoryGate: <code>{}</code> shared / <code>{}</code> premium chunks\n\
                 • Stored Files: <code>{}</code>\n\
                 • Users: <code>{}</code> (banned: <code>{}</code>)\n\
                 • RAM: <code>{rss:.1} MiB</code> RSS (<code>{hwm:.1} MiB</code> peak)",
                ctx.fleet.clients.len(),
                ctx.engine.admission.active_streams(),
                ctx.engine.admission.available_stream_permits(),
                ctx.engine.shared_chunks,
                ctx.engine.premium_chunks,
                ctx.db.total_files().unwrap_or(0),
                ctx.db.total_users().unwrap_or(0),
                ctx.db.total_banned().unwrap_or(0),
            );
            let _ = messages::send_html(client, chat_peer, text).await;
        }
        "/users" if ctx.config.is_owner(user_id) => {
            let total = ctx.db.total_users().unwrap_or(0);
            let banned = ctx.db.total_banned().unwrap_or(0);
            let _ = messages::send_html(
                client,
                chat_peer,
                format!("<b>Users:</b> <code>{total}</code>\n<b>Banned:</b> <code>{banned}</code>"),
            )
            .await;
        }
        "/ban" if ctx.config.is_owner(user_id) => {
            if let Ok(target) = arg.parse::<i64>() {
                ctx.db.ban_user(target)?;
                let _ = messages::send_html(
                    client,
                    chat_peer,
                    format!("Banned user <code>{target}</code>."),
                )
                .await;
            } else {
                let _ = messages::send_html(client, chat_peer, "Usage: <code>/ban &lt;user_id&gt;</code>").await;
            }
        }
        "/unban" if ctx.config.is_owner(user_id) => {
            if let Ok(target) = arg.parse::<i64>() {
                let removed = ctx.db.unban_user(target)?;
                let _ = messages::send_html(
                    client,
                    chat_peer,
                    if removed {
                        format!("Unbanned user <code>{target}</code>.")
                    } else {
                        format!("User <code>{target}</code> was not banned.")
                    },
                )
                .await;
            } else {
                let _ = messages::send_html(client, chat_peer, "Usage: <code>/unban &lt;user_id&gt;</code>").await;
            }
        }
        "/premium" if ctx.config.is_owner(user_id) => {
            if let Ok(target) = arg.parse::<i64>() {
                ctx.db.set_premium(target, true)?;
                let _ = messages::send_html(
                    client,
                    chat_peer,
                    format!("Granted premium priority lane to <code>{target}</code>."),
                )
                .await;
            } else {
                let _ = messages::send_html(client, chat_peer, "Usage: <code>/premium &lt;user_id&gt;</code>").await;
            }
        }
        "/unpremium" if ctx.config.is_owner(user_id) => {
            if let Ok(target) = arg.parse::<i64>() {
                ctx.db.set_premium(target, false)?;
                let _ = messages::send_html(
                    client,
                    chat_peer,
                    format!("Removed premium priority lane from <code>{target}</code>."),
                )
                .await;
            } else {
                let _ = messages::send_html(client, chat_peer, "Usage: <code>/unpremium &lt;user_id&gt;</code>").await;
            }
        }
        "/del" if ctx.config.is_owner(user_id) => {
            if arg.is_empty() {
                let _ = messages::send_html(client, chat_peer, "Usage: <code>/del &lt;file_id&gt;</code>").await;
            } else if let Some(removed) = ctx.db.delete_file(arg)? {
                delete_flog_message(&ctx, &removed).await;
                let _ = messages::send_html(
                    client,
                    chat_peer,
                    format!("Deleted <code>{}</code> (<code>{}</code>).", escape_html(&removed.file_name), removed.id),
                )
                .await;
            } else {
                let _ = messages::send_html(client, chat_peer, "File not found.").await;
            }
        }
        "/broadcast" if ctx.config.is_owner(user_id) => {
            let Some(reply) = &msg.reply_to else {
                let _ = messages::send_html(client, chat_peer, "Reply to a message with <code>/broadcast</code>.").await;
                return Ok(());
            };
            let reply_id = match reply.as_ref() {
                types::MessageReplyHeader::MessageReplyHeader(h) => h.reply_to_msg_id,
                _ => None,
            };
            let Some(reply_msg_id) = reply_id else {
                let _ = messages::send_html(client, chat_peer, "Reply to a message with <code>/broadcast</code>.").await;
                return Ok(());
            };
            let users = ctx.db.all_user_ids()?;
            let mut sent = 0u64;
            let mut failed = 0u64;
            for uid in users {
                if let Ok(upeer) = client.resolve_peer_ref(uid).await {
                    match messages::copy_messages(client.clone(), chat_peer.clone(), upeer, vec![reply_msg_id]).await {
                        Ok(_) => sent += 1,
                        Err(_) => failed += 1,
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                } else {
                    failed += 1;
                }
            }
            let _ = messages::send_html(
                client,
                chat_peer,
                format!("Broadcast done: <code>{sent}</code> sent, <code>{failed}</code> failed."),
            )
            .await;
        }
        _ => {}
    }
    Ok(())
}

async fn handle_private_media(
    ctx: BotCtx,
    client: Arc<Client>,
    msg: &types::ctor::Message,
    user_id: i64,
    chat_id: i64,
    chat_peer: types::InputPeer,
) -> Result<(), String> {
    let Some(media) = &msg.media else {
        return Ok(());
    };
    let Some(doc) = document_from_media(media, Some(msg.id)) else {
        return Ok(());
    };

    let flog_peer = client
        .resolve_peer_ref(ctx.config.flog_channel)
        .await
        .map_err(|e| format!("resolve FLOG_CHANNEL {}: {e}", ctx.config.flog_channel))?;
    let copied = messages::copy_messages(client.clone(), chat_peer.clone(), flog_peer, vec![msg.id])
        .await
        .map_err(|e| format!("copy_messages to FLOG_CHANNEL failed: {e}"))?;
    let flog_msg_id = copied
        .into_iter()
        .next()
        .ok_or_else(|| "FLOG_CHANNEL copy returned no message_id".to_string())?;

    let raw_name = doc
        .file_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if doc.photo_thumb_size.is_some() {
                format!("photo-{flog_msg_id}.jpg")
            } else {
                format!("file-{flog_msg_id}")
            }
        });
    let mime_type = guess_mime(&raw_name, &doc.mime_type);
    let now = unix_now();
    let expires_at = (ctx.config.file_ttl_secs > 0).then(|| now + ctx.config.file_ttl_secs);
    let hash6 = compute_hash6(&ctx.config.link_hash_secret, doc.id, flog_msg_id);

    let mut client_refs = BTreeMap::new();
    client_refs.insert(
        ctx.fleet.primary.user_id,
        ClientDocRef {
            doc_id: doc.id,
            access_hash: doc.access_hash,
            file_reference: doc.file_reference.clone(),
            dc_id: doc.dc_id,
            photo_thumb_size: doc.photo_thumb_size.clone(),
        },
    );

    let (rec, _) = ctx.db.add_file(FileRecord {
        id: String::new(),
        hash6,
        user_id,
        source_chat_id: chat_id,
        flog_chat_id: ctx.config.flog_channel,
        flog_message_id: flog_msg_id,
        doc_id: doc.id,
        access_hash: doc.access_hash,
        file_reference: doc.file_reference,
        dc_id: doc.dc_id,
        size: doc.size,
        mime_type,
        file_name: raw_name,
        supports_streaming: doc.supports_streaming,
        photo_thumb_size: doc.photo_thumb_size,
        created_at: now,
        expires_at,
        owner_bot_id: ctx.fleet.primary.user_id,
        client_refs,
    })?;

    let (text, markup) = build_file_reply(&ctx, &rec, true).await;
    let _ = messages::send_html_with_markup(client.clone(), chat_peer, text, markup).await;

    let warm_fleet = ctx.fleet.clone();
    let warm_db = ctx.db.clone();
    let warm_rec = rec.clone();
    tokio::spawn(async move {
        warm_fleet.prewarm_file_refs(&warm_db, &warm_rec).await;
    });

    if ctx.config.delete_private_source {
        let _ = messages::delete_messages(client, vec![msg.id], true).await;
    }
    Ok(())
}

async fn handle_channel_post(
    ctx: BotCtx,
    client: Arc<Client>,
    msg: &types::ctor::Message,
    chat_id: i64,
) -> Result<(), String> {
    if msg.fwd_from.is_some() || msg.grouped_id.is_some() {
        return Ok(());
    }
    if ctx.config.banned_channels.contains(&chat_id)
        || ctx.db.is_channel_banned(chat_id).unwrap_or(false)
    {
        if let Ok(types::InputPeer::InputPeerChannel(ch)) = client.resolve_peer_ref(chat_id).await {
            let _ = client
                .leave(types::InputChannel::InputChannel(types::ctor::InputChannel {
                    channel_id: ch.channel_id,
                    access_hash: ch.access_hash,
                }))
                .await;
        }
        return Ok(());
    }
    let Some(media) = &msg.media else {
        return Ok(());
    };
    let Some(doc) = document_from_media(media, Some(msg.id)) else {
        return Ok(());
    };
    let ch_peer = client
        .resolve_peer_ref(chat_id)
        .await
        .map_err(|e| format!("resolve channel {chat_id}: {e}"))?;
    let flog_peer = client
        .resolve_peer_ref(ctx.config.flog_channel)
        .await
        .map_err(|e| format!("resolve FLOG_CHANNEL: {e}"))?;
    let copied = messages::copy_messages(client.clone(), ch_peer.clone(), flog_peer, vec![msg.id])
        .await
        .map_err(|e| format!("channel copy_messages failed: {e}"))?;
    let Some(flog_msg_id) = copied.into_iter().next() else {
        return Ok(());
    };

    let raw_name = doc
        .file_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("file-{flog_msg_id}"));
    let mime_type = guess_mime(&raw_name, &doc.mime_type);
    let now = unix_now();
    let expires_at = (ctx.config.file_ttl_secs > 0).then(|| now + ctx.config.file_ttl_secs);
    let hash6 = compute_hash6(&ctx.config.link_hash_secret, doc.id, flog_msg_id);

    let mut client_refs = BTreeMap::new();
    client_refs.insert(
        ctx.fleet.primary.user_id,
        ClientDocRef {
            doc_id: doc.id,
            access_hash: doc.access_hash,
            file_reference: doc.file_reference.clone(),
            dc_id: doc.dc_id,
            photo_thumb_size: doc.photo_thumb_size.clone(),
        },
    );
    let (rec, _) = ctx.db.add_file(FileRecord {
        id: String::new(),
        hash6,
        user_id: chat_id,
        source_chat_id: chat_id,
        flog_chat_id: ctx.config.flog_channel,
        flog_message_id: flog_msg_id,
        doc_id: doc.id,
        access_hash: doc.access_hash,
        file_reference: doc.file_reference,
        dc_id: doc.dc_id,
        size: doc.size,
        mime_type,
        file_name: raw_name,
        supports_streaming: doc.supports_streaming,
        photo_thumb_size: doc.photo_thumb_size,
        created_at: now,
        expires_at,
        owner_bot_id: ctx.fleet.primary.user_id,
        client_refs,
    })?;

    let stream_url = ctx
        .shortener
        .shorten(&format!("{}watch/{}", ctx.config.public_base_url, rec.id))
        .await;
    let dl_url = ctx
        .shortener
        .shorten(&format!("{}dl/{}", ctx.config.public_base_url, rec.id))
        .await;
    let markup = inline_markup(vec![vec![
        url_btn("Stream", stream_url),
        url_btn("Download", dl_url),
    ]]);
    let _ = messages::edit_message_reply_markup(client, ch_peer, msg.id, markup).await;
    let warm_fleet = ctx.fleet.clone();
    let warm_db = ctx.db.clone();
    let warm_rec = rec.clone();
    tokio::spawn(async move {
        warm_fleet.prewarm_file_refs(&warm_db, &warm_rec).await;
    });
    Ok(())
}

async fn handle_callback_query(ctx: BotCtx, uctx: UpdateContext) -> Result<(), String> {
    let types::Update::UpdateBotCallbackQuery(cb) = &uctx.update else {
        return Ok(());
    };
    let client = uctx.client.clone();
    let data = cb
        .data
        .as_ref()
        .map(|b| String::from_utf8_lossy(&b.0).to_string())
        .unwrap_or_default();
    let chat_id = peer_id_signed(&cb.peer);
    let peer = client
        .resolve_peer_ref(chat_id)
        .await
        .map_err(|e| format!("resolve callback peer: {e}"))?;

    let parts: Vec<&str> = data.split('_').collect();
    match parts.first().copied().unwrap_or("") {
        "noop" => {
            let _ = messages::answer_callback_query(client, cb.query_id, None, None, false, 0).await;
        }
        "close" => {
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let _ = messages::delete_messages(client, vec![cb.msg_id], true).await;
        }
        "home" => {
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let first_name = friendly_name(&ctx, &client, cb.user_id);
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                start_text(&ctx.fleet.primary.username, &first_name, ctx.config.file_ttl_secs),
                nav_markup(&ctx.config, "home"),
            )
            .await;
        }
        "info" => {
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                info_text(&ctx, cb.user_id),
                nav_markup(&ctx.config, "info"),
            )
            .await;
        }
        "help" => {
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                help_text(&ctx.config),
                nav_markup(&ctx.config, "help"),
            )
            .await;
        }
        "about" => {
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                about_text(&ctx.fleet.primary.username),
                nav_markup(&ctx.config, "about"),
            )
            .await;
        }
        "files" => {
            let page = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let (text, markup) = render_files_page(&ctx, cb.user_id, page).await?;
            let _ = messages::edit_html_with_markup(client, peer, cb.msg_id, text, markup).await;
        }
        "file" if parts.len() >= 3 => {
            let file_id = parts[1];
            let page: usize = parts[2].parse().unwrap_or(1);
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            if let Some(rec) = ctx.db.get_file(file_id)? {
                let (text, _) = build_file_reply(&ctx, &rec, false).await;
                let base = &ctx.config.public_base_url;
                let markup = inline_markup(vec![
                    vec![
                        url_btn("Stream", format!("{base}watch/{}", rec.id)),
                        url_btn("Download", format!("{base}dl/{}", rec.id)),
                    ],
                    vec![
                        callback_btn("Delete", format!("delask_{}_{}", rec.id, page).as_bytes()),
                        callback_btn("Back", format!("files_{page}").as_bytes()),
                    ],
                ]);
                let _ = messages::edit_html_with_markup(client, peer, cb.msg_id, text, markup).await;
            } else {
                let _ = messages::edit_html_with_markup(
                    client,
                    peer,
                    cb.msg_id,
                    "<b>File not found or expired.</b>",
                    inline_markup(vec![vec![callback_btn("Back", format!("files_{page}").as_bytes())]]),
                )
                .await;
            }
        }
        "delask" if parts.len() >= 3 => {
            let (file_id, page) = (parts[1], parts[2]);
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let markup = inline_markup(vec![vec![
                callback_btn("Confirm Delete", format!("delyes_{file_id}_{page}").as_bytes()),
                callback_btn("Cancel", format!("file_{file_id}_{page}").as_bytes()),
            ]]);
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                "<b>Delete this file permanently?</b>",
                markup,
            )
            .await;
        }
        "delyes" if parts.len() >= 3 => {
            let (file_id, page) = (parts[1], parts[2].parse().unwrap_or(1));
            if let Some(rec) = ctx.db.get_file(file_id)? {
                if rec.user_id == cb.user_id || ctx.config.is_owner(cb.user_id) {
                    if let Some(removed) = ctx.db.delete_file(file_id)? {
                        delete_flog_message(&ctx, &removed).await;
                    }
                    let _ = messages::answer_callback_query(
                        client.clone(),
                        cb.query_id,
                        Some("File deleted".into()),
                        None,
                        false,
                        0,
                    )
                    .await;
                }
            } else {
                let _ = messages::answer_callback_query(
                    client.clone(),
                    cb.query_id,
                    Some("Already deleted".into()),
                    None,
                    false,
                    0,
                )
                .await;
            }
            let (text, markup) = render_files_page(&ctx, cb.user_id, page).await?;
            let _ = messages::edit_html_with_markup(client, peer, cb.msg_id, text, markup).await;
        }
        "delpvt" if parts.len() >= 2 => {
            let file_id = parts[1];
            let _ = messages::answer_callback_query(client.clone(), cb.query_id, None, None, false, 0).await;
            let markup = inline_markup(vec![vec![
                callback_btn("Yes, Revoke", format!("delpvtyes_{file_id}").as_bytes()),
                callback_btn("Cancel", b"close"),
            ]]);
            let _ = messages::edit_html_with_markup(
                client,
                peer,
                cb.msg_id,
                "<b>Revoke this link and delete the stored copy?</b>",
                markup,
            )
            .await;
        }
        "delpvtyes" if parts.len() >= 2 => {
            let file_id = parts[1];
            if let Some(rec) = ctx.db.get_file(file_id)? {
                if rec.user_id == cb.user_id || ctx.config.is_owner(cb.user_id) {
                    if let Some(removed) = ctx.db.delete_file(file_id)? {
                        delete_flog_message(&ctx, &removed).await;
                    }
                    let _ = messages::answer_callback_query(
                        client.clone(),
                        cb.query_id,
                        Some("Link revoked".into()),
                        None,
                        false,
                        0,
                    )
                    .await;
                    let _ = messages::edit_html_with_markup(
                        client,
                        peer,
                        cb.msg_id,
                        "<b>Link revoked and file removed.</b>",
                        inline_markup(vec![vec![callback_btn("Close", b"close")]]),
                    )
                    .await;
                    return Ok(());
                }
            }
            let _ = messages::answer_callback_query(
                client,
                cb.query_id,
                Some("Not allowed or already removed".into()),
                None,
                true,
                0,
            )
            .await;
        }
        _ => {
            let _ = messages::answer_callback_query(client, cb.query_id, None, None, false, 0).await;
        }
    }
    Ok(())
}

pub async fn delete_flog_message(ctx: &BotCtx, rec: &FileRecord) {
    let client = ctx.fleet.primary.client.clone();
    if let Some(ch) = ctx.fleet.resolve_channel_input(&ctx.fleet.primary, rec.flog_chat_id).await {
        if let Err(e) = channels::delete_messages(client, ch, vec![rec.flog_message_id]).await {
            error!(file_id = %rec.id, error = %e, "failed to delete FLOG channel message");
        }
    } else if let Err(e) = messages::delete_messages(client, vec![rec.flog_message_id], true).await {
        error!(file_id = %rec.id, error = %e, "failed to delete FLOG message");
    }
}

pub fn spawn_expiry_reaper(ctx: BotCtx) {
    if ctx.config.file_ttl_secs == 0 {
        return;
    }
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            match ctx.db.drain_expired(unix_now()) {
                Ok(expired) if !expired.is_empty() => {
                    info!(count = expired.len(), "reaping expired files");
                    for rec in expired {
                        delete_flog_message(&ctx, &rec).await;
                    }
                }
                Ok(_) => {}
                Err(e) => warn!(error = %e, "expiry reaper failed"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_file_detail_templates_match_expected_layout() {
        let s = start_text("Marc_Asst_Bot", "Aravind", 86_400);
        assert!(s.contains("👋 Welcome to <b>@Marc_Asst_Bot</b>!"));
        assert!(s.contains("Hey Aravind,"));
        assert!(s.contains("24-hour link validity"));

        let f = format_file_details(
            "Ramayana 2026.mkv",
            "video/x-matroska",
            3_876_207_984,
            "https://example.com/dl/abc",
            Some("https://example.com/watch/abc"),
            Some(86_400),
            "Marc_Asst_Bot",
        );
        assert!(f.contains("📁 File Details"));
        assert!(f.contains("• Name: Ramayana 2026.mkv"));
        assert!(f.contains("• Type: Video"));
        assert!(f.contains("• Size: 3.61 GB"));
        assert!(f.contains("🔗 Download Link:\nhttps://example.com/dl/abc"));
        assert!(f.contains("<a href=\"https://example.com/watch/abc\">Click Here</a>"));
        assert!(f.contains("⚠️ Link valid for 24 hours"));
        assert!(f.contains("✨ @Marc_Asst_Bot"));
    }
}
