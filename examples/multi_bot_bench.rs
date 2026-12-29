use auragram::{
    DocumentRefresh, DownloadSource, TransferOptions, download_stream_multi_range,
    get_channel_document, send_uploaded_document_to_with_caption, types, upload_file,
};
use aurastream::config::Config;
use aurastream::fleet::Fleet;
use aurastream::utils::read_proc_mem_mib;
use futures::StreamExt;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

async fn measure_multi_stream(
    label: &str,
    sources: Vec<DownloadSource>,
    size: u64,
    expected_sha: &str,
    workers: usize,
    pool_size: usize,
    chunk_size: usize,
    timeout_secs: u64,
) -> Result<(f64, u64, u64, f64), String> {
    let options = TransferOptions {
        workers,
        pool_size: Some(pool_size),
        part_size: auragram::UPLOAD_PART_SIZE,
        chunk_size,
        timeout: Duration::from_secs(timeout_secs),
        memory_gate: None,
        priority: true,
    };
    let n_src = sources.len();
    let t0 = Instant::now();
    let mut stream = download_stream_multi_range(sources, size, 0, size - 1, options)
        .await
        .map_err(|e| format!("{label}: open failed: {e}"))?;

    let bytes_seen = Arc::new(AtomicU64::new(0));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let b_mon = bytes_seen.clone();
    let d_mon = done.clone();
    let mon = tokio::spawn(async move {
        let mut prev = 0u64;
        let mut zero_secs = 0u64;
        let mut cur_zero = 0u64;
        let mut max_zero = 0u64;
        let mut max_rss = 0.0f64;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.tick().await;
        while !d_mon.load(Ordering::Relaxed) {
            tick.tick().await;
            if d_mon.load(Ordering::Relaxed) {
                break;
            }
            let cur = b_mon.load(Ordering::Relaxed);
            let delta = cur.saturating_sub(prev);
            prev = cur;
            if delta == 0 {
                zero_secs += 1;
                cur_zero += 1;
                max_zero = max_zero.max(cur_zero);
            } else {
                cur_zero = 0;
            }
            let (rss, _) = read_proc_mem_mib();
            if rss > max_rss {
                max_rss = rss;
            }
        }
        (zero_secs, max_zero, max_rss)
    });

    let mut hasher = Sha256::new();
    let mut total = 0u64;
    while let Some(item) = stream.next().await {
        let chunk = item.map_err(|e| format!("{label}: stream err: {e}"))?;
        hasher.update(&chunk);
        total += chunk.len() as u64;
        bytes_seen.store(total, Ordering::Relaxed);
    }
    done.store(true, Ordering::Relaxed);
    let wall = t0.elapsed().as_secs_f64();
    let (zero_secs, max_zero, max_rss) = mon.await.unwrap_or((0, 0, 0.0));
    let sha = hex::encode(hasher.finalize());
    let (rss, hwm) = read_proc_mem_mib();
    let max_rss = max_rss.max(rss);
    if total != size || sha != expected_sha {
        return Err(format!(
            "{label}: mismatch total={total}/{size} sha={} expected={}",
            &sha[..12],
            &expected_sha[..12]
        ));
    }
    let mib_s = (total as f64 / (1024.0 * 1024.0)) / wall;
    let mbps = (total as f64 * 8.0 / 1_000_000.0) / wall;
    println!(
        "{label:<28} src={n_src} pool={pool_size} w={workers:<2} chunk={:<4} | {wall:5.2}s | {mib_s:6.2} MiB/s ({mbps:6.2} Mbps) | zero={zero_secs}s max_z={max_zero}s | rss={max_rss:5.1} peak={hwm:5.1} | OK",
        if chunk_size == 524_288 { "512K" } else { "1M" },
    );
    Ok((mib_s, zero_secs, max_zero, max_rss))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Arc::new(Config::from_env()?);
    let fleet = Fleet::init(&cfg).await?;
    let (rss0, hwm0) = read_proc_mem_mib();
    println!(
        "Connected {} bots (idle rss={rss0:.1} MiB peak={hwm0:.1} MiB), dump={}",
        fleet.clients.len(),
        cfg.flog_channel
    );
    for fc in &fleet.clients {
        println!("  {} @{} (uid={})", fc.label, fc.username, fc.user_id);
    }

    let test_file = PathBuf::from(
        std::env::var("BENCH_FILE").unwrap_or_else(|_| "/tmp/auragram-test-100m.bin".into()),
    );
    let data = tokio::fs::read(&test_file).await?;
    let size = data.len() as u64;
    let expected_sha = hex::encode(Sha256::digest(&data));
    drop(data);

    let flog_peer = fleet.primary.client.resolve_peer_ref(cfg.flog_channel).await?;
    let msg_id: i32 = match std::env::var("BENCH_MSG_ID").ok().and_then(|s| s.parse().ok()) {
        Some(id) => {
            println!("Reusing dump message_id={id} ({size} bytes)");
            id
        }
        None => {
            let t_up = Instant::now();
            let uploaded = upload_file(
                fleet.primary.client.clone(),
                &test_file,
                "aurastream-multibot-bench.bin".to_string(),
                TransferOptions {
                    pool_size: Some(6),
                    workers: 16,
                    ..TransferOptions::default()
                },
            )
            .await?;
            let sent = send_uploaded_document_to_with_caption(
                fleet.primary.client.clone(),
                uploaded,
                flog_peer,
                "aurastream-multibot-bench.bin".to_string(),
                "application/octet-stream".to_string(),
                format!("AuraStream 6-bot speed bench ({size} bytes)"),
            )
            .await?;
            let id = sent.message_id.ok_or("missing message_id")?;
            let dt = t_up.elapsed().as_secs_f64();
            println!(
                "Uploaded to dump {} msg_id={id} in {dt:.2}s ({:.2} MiB/s)",
                cfg.flog_channel,
                (size as f64 / (1024.0 * 1024.0)) / dt
            );
            id
        }
    };

    let mut all_sources = Vec::new();
    for fc in &fleet.clients {
        let Some(ch) = fleet.resolve_channel_input(fc, cfg.flog_channel).await else {
            println!("  SKIP {}: cannot resolve channel {}", fc.label, cfg.flog_channel);
            continue;
        };
        match get_channel_document(fc.client.clone(), ch.clone(), msg_id).await {
            Ok(Some(doc)) => {
                println!(
                    "  OK   {} @{} dc={} doc_id={}",
                    fc.label, fc.username, doc.dc_id, doc.id
                );
                all_sources.push((
                    fc.label.clone(),
                    DownloadSource {
                        client: fc.client.clone(),
                        dc_id: doc.dc_id,
                        location: doc.location(),
                        refresh: Some(DocumentRefresh {
                            channel: ch,
                            message_id: msg_id,
                        }),
                    },
                ));
            }
            Ok(None) => println!("  MISS {}: message {msg_id} not found", fc.label),
            Err(e) => println!("  ERR  {}: {e}", fc.label),
        }
    }

    if all_sources.is_empty() {
        return Err("no bot could access the dump channel message".into());
    }
    println!("\n=== SINGLE-FILE MULTI-BOT SWEEP ({} bytes, {} reachable bots) ===", size, all_sources.len());
    let src_only = |n: usize| -> Vec<DownloadSource> {
        all_sources.iter().take(n).map(|(_, s)| s.clone()).collect()
    };

    let nmax = all_sources.len();
    let mut configs: Vec<(&str, usize, usize, usize, usize)> = vec![
        ("1bot_p4_w4_1m", 1, 4, 4, 1_048_576),
        ("1bot_p6_w6_1m", 1, 6, 6, 1_048_576),
        ("1bot_p6_w6_512k", 1, 6, 6, 524_288),
    ];
    if nmax >= 2 {
        configs.push(("2bot_p2_w4_1m", 2, 2, 4, 1_048_576));
        configs.push(("2bot_p3_w6_1m", 2, 3, 6, 1_048_576));
        configs.push(("2bot_p3_w6_512k", 2, 3, 6, 524_288));
        configs.push(("2bot_p4_w8_1m", 2, 4, 8, 1_048_576));
    }
    if nmax >= 4 {
        configs.push(("4bot_p1_w4_1m", 4, 1, 4, 1_048_576));
        configs.push(("4bot_p2_w8_1m", 4, 2, 8, 1_048_576));
        configs.push(("4bot_p2_w8_512k", 4, 2, 8, 524_288));
        configs.push(("4bot_p3_w12_1m", 4, 3, 12, 1_048_576));
    }
    if nmax >= 6 {
        configs.push(("6bot_p1_w6_1m", 6, 1, 6, 1_048_576));
        configs.push(("6bot_p2_w12_1m", 6, 2, 12, 1_048_576));
        configs.push(("6bot_p2_w12_512k", 6, 2, 12, 524_288));
        configs.push(("6bot_p3_w18_1m", 6, 3, 18, 1_048_576));
        configs.push(("6bot_p4_w24_1m", 6, 4, 24, 1_048_576));
    }

    let mut best: Option<(String, f64)> = None;
    for (label, n_src, per_pool, workers, chunk) in configs {
        match measure_multi_stream(label, src_only(n_src), size, &expected_sha, workers, per_pool, chunk, 15).await {
            Ok((mib_s, _, _, _)) => {
                if best.as_ref().is_none_or(|(_, b)| mib_s > *b) {
                    best = Some((label.to_string(), mib_s));
                }
            }
            Err(e) => println!("{label:<28} FAILED: {e}"),
        }
    }

    if nmax >= 2 {
        println!("\n=== PARALLEL {nmax}x STREAMS (1 bot per stream, total {} MiB) ===", (size * nmax as u64) / (1024 * 1024));
        let t0 = Instant::now();
        let tasks = all_sources.iter().map(|(label, src)| {
            let label = label.clone();
            let src = src.clone();
            let sha = expected_sha.clone();
            async move {
                let mut stream = download_stream_multi_range(
                    vec![src],
                    size,
                    0,
                    size - 1,
                    TransferOptions {
                        workers: 4,
                        pool_size: Some(4),
                        part_size: auragram::UPLOAD_PART_SIZE,
                        chunk_size: 1_048_576,
                        timeout: Duration::from_secs(15),
                        memory_gate: None,
                        priority: true,
                    },
                )
                .await
                .map_err(|e| format!("{label}: open failed: {e}"))?;
                let ts = Instant::now();
                let mut hasher = Sha256::new();
                let mut total = 0u64;
                while let Some(item) = stream.next().await {
                    let chunk = item.map_err(|e| format!("{label}: {e}"))?;
                    hasher.update(&chunk);
                    total += chunk.len() as u64;
                }
                let dt = ts.elapsed().as_secs_f64();
                let got = hex::encode(hasher.finalize());
                if total != size || got != sha {
                    return Err(format!("{label}: sha mismatch"));
                }
                Ok::<_, String>((label, dt, (total as f64 / (1024.0 * 1024.0)) / dt))
            }
        });
        let results = futures::future::join_all(tasks).await;
        let wall = t0.elapsed().as_secs_f64();
        let mut ok_count = 0usize;
        for r in results {
            match r {
                Ok((lbl, dt, sp)) => {
                    ok_count += 1;
                    println!("  {lbl:<10} {dt:5.2}s  {sp:6.2} MiB/s  OK");
                }
                Err(e) => println!("  ERR: {e}"),
            }
        }
        let agg_mib_s = ((ok_count as u64 * size) as f64 / (1024.0 * 1024.0)) / wall;
        let agg_mbps = ((ok_count as u64 * size) as f64 * 8.0 / 1_000_000.0) / wall;
        let (rss, hwm) = read_proc_mem_mib();
        println!(
            "PARALLEL AGG ({ok_count}/{nmax} ok): wall={wall:.2}s | {agg_mib_s:.2} MiB/s ({agg_mbps:.2} Mbps) | rss={rss:.1} peak={hwm:.1}"
        );
    }

    if let Some((lbl, sp)) = best {
        println!("\nBEST SINGLE-FILE: {lbl} = {sp:.2} MiB/s ({:.2} Mbps)", sp * 8.0 * 1.048576);
    }
    let _ = types::InputPeer::InputPeerSelf(types::ctor::InputPeerSelf {});
    Ok(())
}