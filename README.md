# AuraStream

High-performance Telegram-to-HTTP file streaming bot written in **Rust**. Built for tiny memory footprints, multi-bot striping, fair bandwidth scheduling, and zero external database dependencies.

## Highlights

- **Ultra-low memory:** Pure-Rust async runtime with `mimalloc` (`MIMALLOC_PURGE_DELAY=10`) actively returning freed buffers to the OS. Runs a 13-bot fleet in `~25–30 MiB` idle RSS and stays around `~125–155 MiB` peak under heavy concurrency.
- **High-speed HTTP streaming:** Full `Range` (`206` / `416`), `ETag`, `If-Range`, and `If-None-Match` (`304`) support with direct MTProto-to-HTTP streaming (no temp files written to disk).
- **Multi-bot fleet striping:** Scale across any number of worker bots (`MULTI_TOKEN1`, `MULTI_TOKEN2`, ...) or session strings (`>= 100` chars). Background `client_refs` pre-warming ensures immediate multi-source striping, paired with per-bot error/`FloodWait` cooldowns and least-loaded round-robin scheduling.
- **Fair admission & priority lanes:** Bounded in-flight byte budgets with smooth worker halving under load and a reserved fast lane for premium users (`/premium`, `/unpremium`, `PREMIUM_USERS`).
- **Zero external DB:** Embedded `redb` storage (`metadata.redb` + `fleet.redb`) with `(user_id, doc_id)` deduplication, cached in-memory premium lookups, `/files` pagination & revocation, and restart-safe TTL expiry (`FILE_TTL_SECS`).
- **Live dashboard:** Dark glassmorphic `/status` page with non-blocking telemetry, 3s-smoothed bandwidth (`MiB/s` / `Mbps`), combined RSS sparkline, request counters, and color-coded fleet tiles.
- **Free-PaaS ready:** Built-in self-ping keep-alive (`/health` every `KEEPALIVE_INTERVAL_SECS`, auto-enabled for non-localhost `PUBLIC_BASE_URL` / `RENDER_EXTERNAL_URL`), `render.yaml` Blueprint, and a `~34 MiB` public Docker image.

## Quickstart

### Prebuilt Binary
Download `aurastream-linux-x86_64.tar.gz` from [Releases](https://github.com/MrSpidy32/AuraStream/releases), place `.env` in the same folder, and run:

```bash
tar -xzf aurastream-linux-x86_64.tar.gz
./aurastream-linux-x86_64
```

### Docker (GHCR)
```bash
docker run -d --name aurastream --restart unless-stopped \
  -p 8080:8080 -v aurastream-data:/data --env-file .env \
  ghcr.io/mrspidy32/aurastream:latest
```

### Render (Blueprint)
Deploy directly with [`render.yaml`](render.yaml) (uses the prebuilt GHCR image tuned for `512 MB` RAM / `0.1 vCPU`, with built-in `/health` keep-alive):

`https://render.com/deploy?repo=https://github.com/MrSpidy32/AuraStream`

### Build From Source
```bash
cp .env.example .env
# Fill in API_ID, API_HASH, BOT_TOKEN, FLOG_CHANNEL, OWNER_ID
cargo build --release --locked
MIMALLOC_PURGE_DELAY=10 ./target/release/aurastream
```

## Configuration

See [`.env.example`](.env.example) for all options:

| Variable | Purpose |
|---|---|
| `API_ID`, `API_HASH`, `BOT_TOKEN` | Core Telegram API & primary bot credentials |
| `MULTI_TOKEN1`, `MULTI_TOKEN2`, ... | Optional extra worker bots or session strings (`>= 100` chars) |
| `FLOG_CHANNEL` | Storage channel (`-100...`) with all fleet bots added as admins |
| `OWNER_ID`, `PREMIUM_USERS`, `AUTH_USERS` | Admin, fast-lane priority, and access whitelist IDs |
| `PUBLIC_BASE_URL` / `RENDER_EXTERNAL_URL` | Public origin used in generated links & auto keep-alive |
| `KEEPALIVE_ENABLED`, `KEEPALIVE_INTERVAL_SECS` | Self-ping `/health` toggle & interval (default `true`, `300s`) |
| `FILE_TTL_SECS` | `0` = persistent links, `86400` = 24h auto-expiry |
| `CHUNK_SIZE`, `POOL_SIZE`, `MAX_INFLIGHT_BYTES` | Streaming chunk, DC pool, and memory admission tuning |
| `STREAM_WORKERS`, `PREMIUM_STREAM_WORKERS` | Per-stream concurrency caps for standard & premium tiers |
| `MODE` | `primary` (bot + HTTP) or `secondary` (HTTP worker only) |

## Endpoints

- `GET /`, `GET /status` — Live status dashboard for browsers (`Accept: text/html`); JSON for API clients or `?format=json`
- `GET /api/status`, `GET /status.json` — Raw JSON metrics (bandwidth, sparkline histories, active streams, fleet loads, RSS / peak RSS)
- `GET /health` — Lightweight liveness & keep-alive check
- `GET /watch/{id}` or `/watch/{hash6}{msg_id}` — Responsive HTML5 player (Mini-App compatible)
- `GET`/`HEAD` `/dl/{id}` or `/{hash6}{msg_id}` — Range-capable direct download & streaming

## Bot Commands

- **Users:** `/start`, `/info`, `/files`, `/help`, `/about`
- **Admins:** `/status`, `/users`, `/ban`, `/unban`, `/premium`, `/unpremium`, `/del`, `/broadcast`

## Benchmarks & Report Summary

Measured on a **2-core / 7.8 GiB RAM Linux** host (`--release`, `mimalloc`, `MIMALLOC_PURGE_DELAY=10`, `MAX_INFLIGHT_BYTES=128 MiB`, `POOL_SIZE=24`, `CHUNK_SIZE=1 MiB`), zero temp files written to disk.

### Footprint
- **Release binary:** `8.0 MiB` (`3.6 MiB` `.tar.gz`)
- **Docker image (`ghcr.io/mrspidy32/aurastream:latest`):** `33.74 MiB` compressed
- **Embedded databases (`13` bots + metadata):** `1.2 MiB` on disk
- **13-bot cold idle RSS:** `24.5–29.5 MiB`

### Multi-Bot Scaling Sweep (`100 MiB` file)

| Config | Bots | Pool / bot | Workers | Chunk | Wall | Avg Speed | `0 B/s` pauses | RSS |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `1bot_p6_w6_1m` | 1 | 6 | 6 | 1 MiB | `13.10s` | `7.63 MiB/s` (`64.02 Mbps`) | `3s` (max `1s`) | `44.3 MiB` |
| `1bot_p6_w6_512k` | 1 | 6 | 6 | 512 KiB | `8.35s` | `11.97 MiB/s` (`100.42 Mbps`) | **`0s`** | `38.6 MiB` |
| `2bot_p4_w8_1m` | 2 | 4 | 8 | 1 MiB | `4.94s` | `20.24 MiB/s` (`169.81 Mbps`) | **`0s`** | `47.8 MiB` |
| `6bot_p2_w12_1m` | 6 | 2 | 12 | 1 MiB | `4.05s` | `24.71 MiB/s` (`207.32 Mbps`) | **`0s`** | `71.3 MiB` |
| `6bot_p4_w24_1m` | 6 | 4 | 24 | 1 MiB | `2.75s` | **`36.33 MiB/s` (`304.75 Mbps`)** | **`0s`** | `84.3 MiB` |
| Parallel `6x` (`600 MiB`) | 6×1 | 4 | 4/each | 1 MiB | `13.80s` | **`43.47 MiB/s` (`364.66 Mbps`)** | `6/6 OK` | `95.3 MiB` |

### Stress Test (`1.94 GiB` file, `13/13` bots, zero `503`s, `68/68` OK / `0` aborted)

| Wave | OK / Total | Wall | Avg Speed | Peak 1s | `0 B/s` | RSS / Peak | `/api/status` (`loc` / `tunnel`) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `1x_256M` *(cold)* | `1/1` | `9.90s` | `25.86 MiB/s` (`216.9 Mbps`) | `78.00 MiB/s` (`654.3 Mbps`) | `3s` | `91.7 / 91.7 MiB` | `1.3 / 45.5 ms` |
| `2x_128M` | `2/2` | `5.06s` | `50.56 MiB/s` (`424.1 Mbps`) | `83.00 MiB/s` (`696.3 Mbps`) | **`0s`** | `101.6 / 104.0 MiB` | `1.3 / 35.2 ms` |
| `4x_128M` | `4/4` | `11.17s` | `45.83 MiB/s` (`384.5 Mbps`) | `93.00 MiB/s` (`780.1 Mbps`) | **`0s`** | `116.8 / 116.8 MiB` | `0.8 / 34.7 ms` |
| `8x_128M` | `8/8` | `15.42s` | **`66.41 MiB/s` (`557.1 Mbps`)** | `226.00 MiB/s` (`1,895.8 Mbps`) | **`0s`** | `118.2 / 124.5 MiB` | `1.4 / 34.8 ms` |
| `12x_128M` | `12/12` | `78.79s` | `19.50 MiB/s` (`163.5 Mbps`) | `157.00 MiB/s` (`1,317.0 Mbps`) | **`0s`** | `121.2 / 124.5 MiB` | `1.4 / 37.4 ms` |
| `16x_64M` | `16/16` | `36.21s` | `28.28 MiB/s` (`237.2 Mbps`) | **`368.25 MiB/s` (`3,089.1 Mbps`)** | **`0s`** | `104.8 / 124.5 MiB` | `1.2 / 38.7 ms` |
| `24x_64M` | `24/24` | `51.76s` | `29.68 MiB/s` (`249.0 Mbps`) | **`370.00 MiB/s` (`3,103.8 Mbps`)** | **`0s`** | `121.1 / 125.1 MiB` | `1.0 / 36.3 ms` |
| `FULL_1.94G` | `1/1` | `30.28s` | **`65.58 MiB/s` (`550.1 Mbps`)** | `140.00 MiB/s` (`1,174.4 Mbps`) | **`0s`** | **`89.6 / 125.1 MiB`** | `1.5 / 40.4 ms` |

### Report Summary
- **Peak numbers:** **`3.10 Gbps`** 1s burst (`13` bots, `24x_64M`), **`1.71 Gbps`** 3s-smoothed `/api/status` peak, and **`101.14 MiB/s` (`848.4 Mbps`)** sustained full-file (`1.94 GiB` in `19.64s`, `src=9` during earlier `pool=24` run).
- **Allocator impact (`glibc` vs `mimalloc` + `128 MiB` cap, same `6`-bot file):** Switching to `mimalloc` raised best wave average from `81.87` → **`95.52 MiB/s`**, cut overall peak RSS from `159.0–169.3` → **`145.4 MiB`** (`125.1 MiB` with `13` bots), eliminated `1s` pauses across all waves, and returned idle memory (`133–154 MiB` stuck on `glibc` → **`64.0 MiB`** after 15s idle on `mimalloc`, `6` threads, `12.5%` avg CPU).
- **Public tunnel vs local engine:** The quick tunnel averaged **`51.01 MiB/s` (`427.87 Mbps`)** (`88.75 MiB/s` peak) on a `256 MiB` slice while localhost cleared `73–95 MiB/s` sustained — direct VPS TLS removes the tunnel bottleneck.
- **Tuning note:** On `13` bots, `POOL_SIZE=24` allocates `24 / 13 = 1` TCP lane/bot (minimizing RAM to `125.1 MiB` peak); raising `POOL_SIZE` to `26` or `39` gives `2–3` lanes/bot for higher sustained `12x`–`24x` averages.

## TODO / Roadmap

- [ ] **External database backends (`DATABASE_URL`):** Pluggable storage trait supporting **PostgreSQL** and **MongoDB** alongside embedded `redb`, keeping links, user plans, and cached session state persistent across ephemeral PaaS restarts (e.g., Render Free).
- [ ] **Stateless short-link fallback:** Recover `/{hash6}{msg_id}` metadata directly from `FLOG_CHANNEL` when a record is missing from the local DB.
- [ ] **Dynamic pool auto-scaling:** Compute `per_source_pool` from reachable bot count (e.g., `2–3` lanes/bot) instead of integer division of `POOL_SIZE`.
- [ ] **Quota enforcement & metrics auth:** Optional hard daily limit enforcement for free users and optional bearer token on `/api/status` & `/status.json`.
- [ ] **Multi-arch releases:** Add `aarch64-unknown-linux-gnu` release binaries and multi-arch (`amd64` + `arm64`) GHCR Docker images.
- [ ] **Transport hardening:** Add explicit TCP connect timeouts and a reusable chunk buffer pool in the underlying transfer layer.
- [ ] **Direct TLS deployment guide:** Add sample Caddy / Nginx reverse-proxy configs for full multi-gigabit public throughput.

## Tests

```bash
cargo test --locked
```

## License

AGPL-3.0-or-later
