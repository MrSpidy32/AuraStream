use crate::config::Config;
use crate::db::{FileRecord, MetaDb};
use crate::fleet::{ClientLease, Fleet};
use auragram::transfers::{RangedDownloadStream, TransferLease};
use auragram::{
    TransferAdmission, TransferError, TransferOptions, download_stream_multi_range,
};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end_inclusive: u64,
    pub is_partial: bool,
}

impl ByteRange {
    pub fn content_length(&self) -> u64 {
        self.end_inclusive.saturating_sub(self.start).saturating_add(1)
    }

    pub fn content_range_header(&self, total_size: u64) -> String {
        format!("bytes {}-{}/{total_size}", self.start, self.end_inclusive)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RangeError {
    Unsatisfiable,
}

pub fn parse_byte_range(header: Option<&str>, total_size: u64) -> Result<ByteRange, RangeError> {
    let Some(raw) = header.map(str::trim).filter(|s| !s.is_empty()) else {
        if total_size == 0 {
            return Err(RangeError::Unsatisfiable);
        }
        return Ok(ByteRange {
            start: 0,
            end_inclusive: total_size - 1,
            is_partial: false,
        });
    };
    if total_size == 0 {
        return Err(RangeError::Unsatisfiable);
    }
    let Some(spec) = raw.strip_prefix("bytes=") else {
        return Err(RangeError::Unsatisfiable);
    };
    // Only single byte ranges are served; pick the first if well-formed without commas.
    if spec.contains(',') {
        return Err(RangeError::Unsatisfiable);
    }
    let (start_s, end_s) = spec.split_once('-').ok_or(RangeError::Unsatisfiable)?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_s.parse().map_err(|_| RangeError::Unsatisfiable)?;
        if suffix == 0 {
            return Err(RangeError::Unsatisfiable);
        }
        let len = suffix.min(total_size);
        return Ok(ByteRange {
            start: total_size - len,
            end_inclusive: total_size - 1,
            is_partial: true,
        });
    }

    let start: u64 = start_s.parse().map_err(|_| RangeError::Unsatisfiable)?;
    if start >= total_size {
        return Err(RangeError::Unsatisfiable);
    }
    let end_inclusive = if end_s.is_empty() {
        total_size - 1
    } else {
        let parsed: u64 = end_s.parse().map_err(|_| RangeError::Unsatisfiable)?;
        if parsed < start {
            return Err(RangeError::Unsatisfiable);
        }
        parsed.min(total_size - 1)
    };
    Ok(ByteRange {
        start,
        end_inclusive,
        is_partial: true,
    })
}

pub struct StreamEngine {
    pub chunk_size: usize,
    pub stream_workers: usize,
    pub premium_stream_workers: usize,
    pub pool_size: usize,
    pub chunk_timeout: Duration,
    pub admission: TransferAdmission,
    pub shared_chunks: usize,
    pub premium_chunks: usize,
}

pub struct ActiveStream {
    pub stream: RangedDownloadStream,
    pub sources_count: usize,
    pub _admission: TransferLease,
    pub _clients: Vec<ClientLease>,
}

impl StreamEngine {
    pub fn from_config(cfg: &Config) -> Arc<Self> {
        let admission = TransferAdmission::new(
            cfg.max_streams,
            cfg.max_inflight_bytes,
            cfg.stream_workers,
            cfg.chunk_size,
        );
        Arc::new(Self {
            chunk_size: cfg.chunk_size,
            stream_workers: cfg.stream_workers,
            premium_stream_workers: cfg.premium_stream_workers,
            pool_size: cfg.pool_size,
            chunk_timeout: Duration::from_secs(cfg.chunk_timeout_secs),
            admission,
            shared_chunks: cfg.gate_shared_chunks,
            premium_chunks: cfg.gate_premium_chunks,
        })
    }

    /// Choose per-stream worker count fairly based on current active streams.
    /// Keeps total in-flight chunks bounded so `MemoryGate` and `next_chunk`
    /// sequencing can never starve or deadlock under high concurrency, while
    /// giving premium users a 2x faster lane.
    fn fair_workers(&self, active_before: usize, priority: bool) -> usize {
        let total_active = active_before + 1;
        let base_cap = self.stream_workers.max(1);
        let prem_cap = self.premium_stream_workers.max(base_cap);
        if priority {
            (prem_cap / total_active).clamp(2, prem_cap)
        } else {
            (self.shared_chunks.max(base_cap) / total_active).clamp(1, base_cap)
        }
    }

    pub async fn open_range_stream(
        &self,
        fleet: &Fleet,
        db: &MetaDb,
        record: &FileRecord,
        range: ByteRange,
        priority: bool,
    ) -> Result<ActiveStream, StreamOpenError> {
        let active_before = self.admission.active_streams();
        let mut total_workers = self.fair_workers(active_before, priority);
        // auragram's DownloadStream bounds its ordered output queue to 2 chunks, so charging
        // 1x chunk_size per worker keeps memory safely bounded while doubling stream concurrency
        // (16–24+ simultaneous streams on 128 MiB without 503 rejections).
        let mut cost = total_workers * self.chunk_size;
        let lease = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                match self.admission.try_acquire_cost(cost) {
                    Ok(Some(lease)) => break lease,
                    Ok(None) if total_workers > 1 => {
                        total_workers = (total_workers / 2).max(1);
                        cost = total_workers * self.chunk_size;
                    }
                    Ok(None) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(75)).await;
                    }
                    Ok(None) => return Err(StreamOpenError::Busy),
                    Err(e) => return Err(StreamOpenError::Transfer(e)),
                }
            }
        };

        let max_sources = if priority {
            fleet.clients.len().max(1)
        } else {
            2
        };
        let (sources, client_leases) = fleet
            .resolve_sources(record, db, max_sources)
            .await
            .map_err(StreamOpenError::Resolve)?;
        let sources_count = sources.len().max(1);

        // Keep per-bot DC socket count gentle (<= 6 for single-bot legacy files,
        // <= 4 per bot when striping across multiple bots) so Telegram DC 5 never
        // drops excess reconnects while 6-bot striping still hits 24 total lanes.
        let max_per_source = if sources_count == 1 { 6 } else { 4 };
        let per_source_pool = (self.pool_size / sources_count).clamp(1, max_per_source);
        if sources_count == 1 {
            total_workers = total_workers.min(per_source_pool + 2);
        }

        // NOTE: auragram 1.0.2's shared MemoryGate acquires permits before popping
        // the next chunk index, so sharing a gate smaller than sum(stream_workers)
        // can deadlock out-of-order head chunks across concurrent streams.
        // We enforce memory bounds upfront via `TransferAdmission::try_acquire_cost`
        // plus dynamic `fair_workers` scaling, avoiding cross-stream deadlock.
        let options = TransferOptions {
            workers: total_workers,
            pool_size: Some(per_source_pool),
            part_size: auragram::UPLOAD_PART_SIZE,
            chunk_size: self.chunk_size,
            timeout: self.chunk_timeout,
            memory_gate: None,
            priority,
        };

        let stream = download_stream_multi_range(
            sources,
            record.size,
            range.start,
            range.end_inclusive,
            options,
        )
        .await
        .map_err(StreamOpenError::Transfer)?;

        Ok(ActiveStream {
            stream,
            sources_count,
            _admission: lease,
            _clients: client_leases,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StreamOpenError {
    #[error("server transfer capacity reached")]
    Busy,
    #[error("failed to resolve media source: {0}")]
    Resolve(String),
    #[error(transparent)]
    Transfer(#[from] TransferError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_open_suffix_and_invalid_ranges() {
        assert_eq!(
            parse_byte_range(None, 1000).unwrap(),
            ByteRange {
                start: 0,
                end_inclusive: 999,
                is_partial: false
            }
        );
        assert_eq!(
            parse_byte_range(Some("bytes=0-99"), 1000).unwrap(),
            ByteRange {
                start: 0,
                end_inclusive: 99,
                is_partial: true
            }
        );
        assert_eq!(
            parse_byte_range(Some("bytes=500-"), 1000).unwrap(),
            ByteRange {
                start: 500,
                end_inclusive: 999,
                is_partial: true
            }
        );
        assert_eq!(
            parse_byte_range(Some("bytes=900-5000"), 1000).unwrap(),
            ByteRange {
                start: 900,
                end_inclusive: 999,
                is_partial: true
            }
        );
        assert_eq!(
            parse_byte_range(Some("bytes=-128"), 1000).unwrap(),
            ByteRange {
                start: 872,
                end_inclusive: 999,
                is_partial: true
            }
        );
        assert_eq!(parse_byte_range(Some("bytes=1000-1001"), 1000), Err(RangeError::Unsatisfiable));
        assert_eq!(parse_byte_range(Some("bytes=200-100"), 1000), Err(RangeError::Unsatisfiable));
        assert_eq!(parse_byte_range(Some("bytes=-0"), 1000), Err(RangeError::Unsatisfiable));
        assert_eq!(parse_byte_range(Some("items=0-5"), 1000), Err(RangeError::Unsatisfiable));
        assert_eq!(parse_byte_range(Some("bytes=0-1,2-3"), 1000), Err(RangeError::Unsatisfiable));
        assert_eq!(parse_byte_range(None, 0), Err(RangeError::Unsatisfiable));
    }
}
