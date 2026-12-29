use auragram::{TransferOptions, send_uploaded_document_to_with_caption, upload_file};
use aurastream::config::Config;
use aurastream::db::{ClientDocRef, FileRecord, MetaDb};
use aurastream::fleet::Fleet;
use aurastream::metrics::Metrics;
use aurastream::server::{AppState, build_router};
use aurastream::streaming::StreamEngine;
use aurastream::utils::{compute_hash6, read_proc_mem_mib, unix_now};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Arc::new(Config::from_env()?);
    std::fs::create_dir_all(&cfg.data_dir)?;
    let db = MetaDb::open(cfg.data_dir.join("metadata.redb"))?;
    let fleet = Fleet::init(&cfg).await?;
    let engine = StreamEngine::from_config(&cfg);
    let metrics = Metrics::new();
    metrics.spawn_sampler();
    let start_time = Instant::now();

    let (rss0, hwm0) = read_proc_mem_mib();
    println!(
        "Connected bot=@{} user_id={} rss={rss0:.1} MiB peak_rss={hwm0:.1} MiB",
        fleet.primary.username, fleet.primary.user_id
    );

    let test_file = PathBuf::from(
        std::env::var("SMOKE_FILE").unwrap_or_else(|_| "/tmp/auragram-test-100m.bin".into()),
    );
    let expected = tokio::fs::read(&test_file).await?;
    let peer = fleet.primary.client.resolve_peer_ref(cfg.flog_channel).await?;
    let up_opts = TransferOptions {
        pool_size: Some(6),
        workers: 16,
        ..TransferOptions::default()
    };

    let t_up = Instant::now();
    let uploaded = upload_file(
        fleet.primary.client.clone(),
        &test_file,
        "aurastream-smoke.bin".to_string(),
        up_opts,
    )
    .await?;
    let sent = send_uploaded_document_to_with_caption(
        fleet.primary.client.clone(),
        uploaded,
        peer,
        "aurastream-smoke.bin".to_string(),
        "application/octet-stream".to_string(),
        format!("AuraStream live smoke test ({} bytes)", expected.len()),
    )
    .await?;
    let up_secs = t_up.elapsed().as_secs_f64();
    let flog_msg_id = sent.message_id.ok_or("missing message_id")?;
    let hash6 = compute_hash6(&cfg.link_hash_secret, sent.id, flog_msg_id);
    let mut client_refs = BTreeMap::new();
    client_refs.insert(
        fleet.primary.user_id,
        ClientDocRef {
            doc_id: sent.id,
            access_hash: sent.access_hash,
            file_reference: sent.file_reference.clone(),
            dc_id: sent.dc_id,
            photo_thumb_size: sent.photo_thumb_size.clone(),
        },
    );
    let (rec, _) = db.add_file(FileRecord {
        id: String::new(),
        hash6: hash6.clone(),
        user_id: cfg.flog_channel,
        source_chat_id: cfg.flog_channel,
        flog_chat_id: cfg.flog_channel,
        flog_message_id: flog_msg_id,
        doc_id: sent.id,
        access_hash: sent.access_hash,
        file_reference: sent.file_reference,
        dc_id: sent.dc_id,
        size: sent.size,
        mime_type: "application/octet-stream".to_string(),
        file_name: "aurastream-smoke.bin".to_string(),
        supports_streaming: false,
        photo_thumb_size: None,
        created_at: unix_now(),
        expires_at: None,
        owner_bot_id: fleet.primary.user_id,
        client_refs,
    })?;
    println!(
        "Uploaded & indexed id={} short={}{} msg_id={} size={} bytes in {up_secs:.2}s ({:.2} MiB/s)",
        rec.id,
        rec.hash6,
        rec.flog_message_id,
        flog_msg_id,
        rec.size,
        (rec.size as f64 / (1024.0 * 1024.0)) / up_secs
    );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let app = build_router(AppState {
        config: cfg.clone(),
        db,
        fleet: Some(fleet),
        engine,
        metrics,
        start_time,
    });
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let http = reqwest::Client::new();
    let base = format!("http://{addr}");

    // 1. /status & /watch/{id}
    let status_json: serde_json::Value = http.get(format!("{base}/status")).send().await?.json().await?;
    println!("GET /status: {status_json}");
    let watch_resp = http.get(format!("{base}/watch/{}", rec.id)).send().await?;
    assert_eq!(watch_resp.status(), 200);
    let watch_html = watch_resp.text().await?;
    assert!(watch_html.contains("aurastream-smoke.bin"));
    println!("GET /watch/{}: 200 OK ({} bytes HTML)", rec.id, watch_html.len());

    // 2. Range 206 Partial Content via short hash link /{hash6}{msg_id}
    let range_resp = http
        .get(format!("{base}/{}{}", rec.hash6, rec.flog_message_id))
        .header("Range", "bytes=1048576-2097151")
        .send()
        .await?;
    assert_eq!(range_resp.status(), 206);
    assert_eq!(
        range_resp.headers().get("content-range").and_then(|v| v.to_str().ok()),
        Some(&*format!("bytes 1048576-2097151/{}", rec.size))
    );
    let range_bytes = range_resp.bytes().await?;
    assert_eq!(range_bytes.as_ref(), &expected[1048576..=2097151]);
    println!("GET /{}{} Range 206 verified ({} bytes exact match)", rec.hash6, rec.flog_message_id, range_bytes.len());

    // 3. Invalid hash -> 403
    let bad_resp = http.get(format!("{base}/000000{}", rec.flog_message_id)).send().await?;
    assert_eq!(bad_resp.status(), 403);
    println!("GET /000000{}: 403 Forbidden OK", rec.flog_message_id);

    // 4. Full HTTP streaming download /dl/{id}
    let t_dl = Instant::now();
    let dl_resp = http.get(format!("{base}/dl/{}", rec.id)).send().await?;
    assert_eq!(dl_resp.status(), 200);
    let dl_bytes = dl_resp.bytes().await?;
    let dl_secs = t_dl.elapsed().as_secs_f64();
    assert_eq!(dl_bytes.as_ref(), expected.as_slice());
    let (rss1, hwm1) = read_proc_mem_mib();
    println!(
        "GET /dl/{}: 200 OK {} bytes in {dl_secs:.2}s ({:.2} MiB/s / {:.2} Mbps) byte-for-byte MATCH [rss={rss1:.1} MiB peak_rss={hwm1:.1} MiB]",
        rec.id,
        dl_bytes.len(),
        (dl_bytes.len() as f64 / (1024.0 * 1024.0)) / dl_secs,
        (dl_bytes.len() as f64 * 8.0 / 1_000_000.0) / dl_secs,
    );

    // 5. Concurrent 2x HTTP streaming download
    let t_c = Instant::now();
    let url = format!("{base}/dl/{}", rec.id);
    let (r1, r2) = tokio::join!(
        async { http.get(&url).send().await?.bytes().await },
        async { http.get(&url).send().await?.bytes().await },
    );
    let (b1, b2) = (r1?, r2?);
    let c_secs = t_c.elapsed().as_secs_f64();
    assert_eq!(b1.as_ref(), expected.as_slice());
    assert_eq!(b2.as_ref(), expected.as_slice());
    let agg_bytes = (b1.len() + b2.len()) as f64;
    let (rss2, hwm2) = read_proc_mem_mib();
    println!(
        "2x Concurrent GET /dl/{}: {} bytes total in {c_secs:.2}s ({:.2} MiB/s / {:.2} Mbps aggregate) BOTH MATCH [rss={rss2:.1} MiB peak_rss={hwm2:.1} MiB]",
        rec.id,
        b1.len() + b2.len(),
        (agg_bytes / (1024.0 * 1024.0)) / c_secs,
        (agg_bytes * 8.0 / 1_000_000.0) / c_secs,
    );

    server_task.abort();
    Ok(())
}
