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

## Tests

```bash
cargo test --locked
```

## License

AGPL-3.0-or-later
