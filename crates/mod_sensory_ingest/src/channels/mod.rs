//! Layer 1A: Ingestion Channels (Transport & Raw Capture).
//!
//! Captures freeform daily notes (Logseq/Markdown), passive IPC boundary events,
//! and multi-modal verification proof attachments into source-agnostic [`IngestEnvelope`]
//! structs without any knowledge of domain extraction rules or Graph $C$ semantics.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use symbiote_core::{
    BoundaryEventKind, EnvelopePayload, IngestEnvelope, IngestError, ProofKind, SourceTrustTier,
};
use uuid::Uuid;

pub const IDEMPOTENCY_LRU_CAPACITY: usize = 1000;
pub const BURST_COALESCING_WINDOW_SECS: u64 = 5;
pub const MAX_BODY_BYTES: usize = 65_536;

/// Layer 1A boundary contract implemented by all raw input transport channels.
pub trait IngestionChannel: Send + Sync {
    /// Stable identifier for this ingestion channel.
    fn channel_id(&self) -> &'static str;

    /// Drains pending raw inputs into source-agnostic [`IngestEnvelope`] batches.
    fn drain_envelopes(&mut self) -> Result<Vec<IngestEnvelope>, IngestError>;
}

/// 1,000-entry bounded LRU cache for deduplicating event identifiers at Layer 1A boundaries.
#[derive(Debug)]
pub struct IdempotencyLruCache {
    capacity: usize,
    entries: VecDeque<String>,
}

impl IdempotencyLruCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    /// Returns `true` if `key` is new (and records it), or `false` if `key` is a duplicate.
    pub fn check_and_insert(&mut self, key: &str) -> bool {
        if let Some(pos) = self.entries.iter().position(|k| k == key) {
            let existing = self.entries.remove(pos).unwrap();
            self.entries.push_back(existing);
            return false;
        }
        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(key.to_string());
        true
    }
}

impl Default for IdempotencyLruCache {
    fn default() -> Self {
        Self::new(IDEMPOTENCY_LRU_CAPACITY)
    }
}

/// Coalesces rapid commit floods arriving from the same `channel_id` within `5s`.
#[derive(Debug, Default)]
pub struct BurstCoalescer {
    pending: Option<IngestEnvelope>,
}

impl BurstCoalescer {
    /// Pushes an envelope, returning the prior envelope once the burst window ends or kinds diverge.
    pub fn push(&mut self, incoming: IngestEnvelope) -> Option<IngestEnvelope> {
        match self.pending.take() {
            None => {
                self.pending = Some(incoming);
                None
            }
            Some(mut current) => {
                let dt_secs = incoming.observed_at_utc.abs_diff(current.observed_at_utc);
                if current.channel_id == incoming.channel_id
                    && dt_secs <= BURST_COALESCING_WINDOW_SECS
                {
                    if let (
                        EnvelopePayload::PassiveTelemetryEvent {
                            event_kind: cur_kind,
                            raw_magnitude: cur_mag,
                            category_hint: cur_cat,
                            metadata_json: cur_meta,
                        },
                        EnvelopePayload::PassiveTelemetryEvent {
                            event_kind: in_kind,
                            raw_magnitude: in_mag,
                            category_hint: in_cat,
                            metadata_json: in_meta,
                        },
                    ) = (&mut current.payload, &incoming.payload)
                    {
                        if *cur_kind == BoundaryEventKind::Commit
                            && *in_kind == BoundaryEventKind::Commit
                        {
                            *cur_mag += *in_mag;
                            current.observed_at_utc = incoming.observed_at_utc;
                            if cur_cat.is_none() {
                                *cur_cat = *in_cat;
                            }
                            *cur_meta = merge_passive_metadata_json(cur_meta, in_meta);
                            self.pending = Some(current);
                            return None;
                        }
                    }
                }
                self.pending = Some(incoming);
                Some(current)
            }
        }
    }

    pub fn flush(&mut self) -> Option<IngestEnvelope> {
        self.pending.take()
    }
}

fn merge_passive_metadata_json(left: &str, right: &str) -> String {
    let Ok(mut left_val) = serde_json::from_str::<serde_json::Value>(left) else {
        return left.to_string();
    };
    let Ok(right_val) = serde_json::from_str::<serde_json::Value>(right) else {
        return left.to_string();
    };
    if let (Some(l_paths), Some(r_paths)) = (
        left_val
            .get_mut("file_paths")
            .and_then(|v| v.as_array_mut()),
        right_val.get("file_paths").and_then(|v| v.as_array()),
    ) {
        for item in r_paths {
            if !l_paths.contains(item) {
                l_paths.push(item.clone());
            }
        }
    }
    left_val.to_string()
}

/// Layer 1A channel watching a Logseq/Obsidian/plain `.md` file or directory.
///
/// Emits `EnvelopePayload::FreeformNoteBatch` envelopes tagged with `SourceTrustTier::SubjectiveSelfReport`
/// whenever a Markdown file's SHA-256 content digest changes.
#[derive(Debug, Default)]
pub struct FreeformNoteChannel {
    watch_path: Option<PathBuf>,
    seen_hashes: BTreeMap<String, [u8; 32]>,
    staged_batches: Vec<(String, String, u64)>,
    clock_utc: u64,
}

impl FreeformNoteChannel {
    pub const CHANNEL_ID: &'static str = "freeform_note_channel";

    /// Watches a Markdown file or directory on disk for content changes.
    pub fn watch_path(path: impl Into<PathBuf>) -> Self {
        Self {
            watch_path: Some(path.into()),
            seen_hashes: BTreeMap::new(),
            staged_batches: Vec::new(),
            clock_utc: 0,
        }
    }

    /// Creates a batch-driven in-memory note channel (useful when an editor plugin pushes saves directly).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Sets an explicit virtual UTC timestamp used by [`IngestionChannel::drain_envelopes`].
    pub fn with_clock_utc(mut self, now_utc: u64) -> Self {
        self.clock_utc = now_utc;
        self
    }

    /// Updates the explicit virtual UTC timestamp used by [`IngestionChannel::drain_envelopes`].
    pub fn set_clock_utc(&mut self, now_utc: u64) {
        self.clock_utc = now_utc;
    }

    /// Stages a saved Markdown note batch directly without waiting for continuous disk polling.
    pub fn push_note_batch(
        &mut self,
        document_uri: impl Into<String>,
        raw_markdown: impl Into<String>,
        observed_at_utc: u64,
    ) {
        self.staged_batches
            .push((document_uri.into(), raw_markdown.into(), observed_at_utc));
    }

    /// Drains changed Markdown files using an explicit UTC timestamp (deterministic for offline/test runs).
    pub fn drain_envelopes_at(
        &mut self,
        observed_at_utc: u64,
    ) -> Result<Vec<IngestEnvelope>, IngestError> {
        let mut envelopes = Vec::new();

        for (uri, mut md, ts) in std::mem::take(&mut self.staged_batches) {
            if let Some(env) = self.build_if_changed(uri, &mut md, ts) {
                envelopes.push(env);
            }
        }

        if let Some(root) = self.watch_path.clone() {
            if root.exists() {
                let mut paths = Vec::new();
                collect_markdown_files(&root, &mut paths)?;
                paths.sort();
                for path in paths {
                    let uri = path.to_string_lossy().replace('\\', "/");
                    let mut raw_md =
                        fs::read_to_string(&path).map_err(|e| IngestError::PluginFailure {
                            plugin_id: Self::CHANNEL_ID.to_string(),
                            reason: format!("failed to read note '{}': {e}", path.display()),
                        })?;
                    if let Some(env) = self.build_if_changed(uri, &mut raw_md, observed_at_utc) {
                        envelopes.push(env);
                    }
                }
            }
        }

        Ok(envelopes)
    }

    fn build_if_changed(
        &mut self,
        document_uri: String,
        raw_markdown: &mut String,
        observed_at_utc: u64,
    ) -> Option<IngestEnvelope> {
        *raw_markdown = normalize_line_endings(raw_markdown);
        if raw_markdown.len() > MAX_BODY_BYTES {
            let boundary = floor_char_boundary(raw_markdown, MAX_BODY_BYTES);
            raw_markdown.truncate(boundary);
        }
        let digest = sha256_bytes(raw_markdown.as_bytes());
        if self.seen_hashes.get(&document_uri) == Some(&digest) {
            return None;
        }
        self.seen_hashes.insert(document_uri.clone(), digest);
        Some(IngestEnvelope {
            envelope_id: Uuid::new_v4(),
            channel_id: Self::CHANNEL_ID.to_string(),
            observed_at_utc,
            trust_tier: SourceTrustTier::SubjectiveSelfReport,
            payload: EnvelopePayload::FreeformNoteBatch {
                document_uri,
                raw_markdown: raw_markdown.clone(),
            },
        })
    }
}

impl IngestionChannel for FreeformNoteChannel {
    fn channel_id(&self) -> &'static str {
        Self::CHANNEL_ID
    }

    fn drain_envelopes(&mut self) -> Result<Vec<IngestEnvelope>, IngestError> {
        self.drain_envelopes_at(self.clock_utc)
    }
}

/// Layer 1A channel draining passive background telemetry from a JSONL pipe or pushed buffer.
#[derive(Debug, Default)]
pub struct PassiveIpcChannel {
    pipe_path: Option<PathBuf>,
    lru: IdempotencyLruCache,
    staged: Vec<IngestEnvelope>,
    read_offset: u64,
}

impl PassiveIpcChannel {
    pub const CHANNEL_ID: &'static str = "passive_ipc_channel";

    pub fn from_pipe(pipe_path: impl Into<PathBuf>) -> Self {
        Self {
            pipe_path: Some(pipe_path.into()),
            lru: IdempotencyLruCache::default(),
            staged: Vec::new(),
            read_offset: 0,
        }
    }

    /// Pushes a pre-built passive telemetry envelope into the channel buffer.
    pub fn push_envelope(&mut self, envelope: IngestEnvelope) {
        self.staged.push(envelope);
    }

    /// Drains staged and JSONL-spooled [`IngestEnvelope`] items with deduplication and burst coalescing.
    pub fn drain_raw_envelopes(&mut self) -> Result<Vec<IngestEnvelope>, IngestError> {
        let mut out = Vec::new();
        let mut coalescer = BurstCoalescer::default();

        for env in std::mem::take(&mut self.staged) {
            if self.lru.check_and_insert(&env.envelope_id.to_string()) {
                if let Some(ready) = coalescer.push(env) {
                    out.push(ready);
                }
            }
        }

        let mut parse_error: Option<IngestError> = None;
        if let Some(path) = self.pipe_path.as_ref() {
            if path.exists() {
                let mut file = fs::File::open(path).map_err(|e| IngestError::PluginFailure {
                    plugin_id: Self::CHANNEL_ID.to_string(),
                    reason: format!("failed opening IPC pipe '{}': {e}", path.display()),
                })?;
                let file_len = file
                    .metadata()
                    .map(|m| m.len())
                    .map_err(|e| IngestError::MalformedPayload(e.to_string()))?;
                if file_len < self.read_offset {
                    self.read_offset = 0;
                }
                file.seek(SeekFrom::Start(self.read_offset))
                    .map_err(|e| IngestError::MalformedPayload(e.to_string()))?;

                let mut reader = BufReader::new(file);
                loop {
                    let mut line = String::new();
                    let read = reader
                        .read_line(&mut line)
                        .map_err(|e| IngestError::MalformedPayload(e.to_string()))?;
                    if read == 0 {
                        break;
                    }
                    let ends_newline = line.ends_with('\n');
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        if ends_newline {
                            self.read_offset = self.read_offset.saturating_add(read as u64);
                        }
                        continue;
                    }
                    match serde_json::from_str::<IngestEnvelope>(trimmed) {
                        Ok(env) => {
                            self.read_offset = self.read_offset.saturating_add(read as u64);
                            if self.lru.check_and_insert(&env.envelope_id.to_string()) {
                                if let Some(ready) = coalescer.push(env) {
                                    out.push(ready);
                                }
                            }
                        }
                        Err(err) if ends_newline => {
                            self.read_offset = self.read_offset.saturating_add(read as u64);
                            if parse_error.is_none() {
                                parse_error = Some(IngestError::MalformedPayload(format!(
                                    "malformed JSONL IPC line: {err}"
                                )));
                            }
                        }
                        Err(_) => {
                            // Incomplete trailing line being written; retry on next poll.
                            break;
                        }
                    }
                }
            }
        }

        if let Some(err) = parse_error {
            return Err(err);
        }

        if let Some(last) = coalescer.flush() {
            out.push(last);
        }
        Ok(out)
    }
}

impl IngestionChannel for PassiveIpcChannel {
    fn channel_id(&self) -> &'static str {
        Self::CHANNEL_ID
    }

    fn drain_envelopes(&mut self) -> Result<Vec<IngestEnvelope>, IngestError> {
        self.drain_raw_envelopes()
    }
}

/// Optional JSON manifest schema for file-dropped proofs in [`ProofAttachmentChannel`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ProofDropManifest {
    pub target_intent_or_artifact_hint: String,
    pub proof_kind: ProofKind,
    pub observed_at_utc: u64,
    #[serde(default)]
    pub content_sha256: Option<[u8; 32]>,
    #[serde(default)]
    pub artifact_bytes_utf8: Option<String>,
    #[serde(default)]
    pub extracted_metadata: BTreeMap<String, String>,
}

/// Layer 1A channel ingesting multi-modal verification proofs (EXIF receipts, GPS traces, artifact hashes, test passes).
#[derive(Debug, Default)]
pub struct ProofAttachmentChannel {
    proof_dir: Option<PathBuf>,
    seen_proofs: BTreeMap<String, [u8; 32]>,
    staged_proofs: Vec<ProofDropManifest>,
}

impl ProofAttachmentChannel {
    pub const CHANNEL_ID: &'static str = "proof_attachment_channel";

    pub fn watch_directory(proof_dir: impl Into<PathBuf>) -> Self {
        Self {
            proof_dir: Some(proof_dir.into()),
            seen_proofs: BTreeMap::new(),
            staged_proofs: Vec::new(),
        }
    }

    /// Stages a raw proof artifact in memory; computes SHA-256 if `content_sha256` is omitted.
    pub fn stage_proof(&mut self, manifest: ProofDropManifest) {
        self.staged_proofs.push(manifest);
    }

    /// Stages raw proof bytes with EXIF/trace metadata directly without touching disk.
    pub fn stage_raw_bytes(
        &mut self,
        target_intent_or_artifact_hint: impl Into<String>,
        proof_kind: ProofKind,
        raw_bytes: &[u8],
        observed_at_utc: u64,
        extracted_metadata: BTreeMap<String, String>,
    ) {
        self.staged_proofs.push(ProofDropManifest {
            target_intent_or_artifact_hint: target_intent_or_artifact_hint.into(),
            proof_kind,
            observed_at_utc,
            content_sha256: Some(sha256_bytes(raw_bytes)),
            artifact_bytes_utf8: None,
            extracted_metadata,
        });
    }
}

impl IngestionChannel for ProofAttachmentChannel {
    fn channel_id(&self) -> &'static str {
        Self::CHANNEL_ID
    }

    fn drain_envelopes(&mut self) -> Result<Vec<IngestEnvelope>, IngestError> {
        let mut out = Vec::new();

        for item in std::mem::take(&mut self.staged_proofs) {
            let hash = resolve_proof_digest(&item)?;
            out.push(IngestEnvelope {
                envelope_id: Uuid::new_v4(),
                channel_id: Self::CHANNEL_ID.to_string(),
                observed_at_utc: item.observed_at_utc,
                trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                payload: EnvelopePayload::VerificationProofAttachment {
                    target_intent_or_artifact_hint: item.target_intent_or_artifact_hint,
                    proof_kind: item.proof_kind,
                    content_sha256: hash,
                    extracted_metadata: item.extracted_metadata,
                },
            });
        }

        if let Some(dir) = self.proof_dir.as_ref() {
            if dir.exists() {
                let mut files = Vec::new();
                collect_proof_manifests(dir, &mut files)?;
                files.sort();
                for path in files {
                    let content = fs::read_to_string(&path).map_err(|e| {
                        IngestError::MalformedPayload(format!(
                            "failed reading proof manifest '{}': {e}",
                            path.display()
                        ))
                    })?;
                    let manifest: ProofDropManifest =
                        serde_json::from_str(&content).map_err(|e| {
                            IngestError::MalformedPayload(format!(
                                "invalid proof manifest '{}': {e}",
                                path.display()
                            ))
                        })?;
                    let hash = resolve_proof_digest(&manifest)?;
                    let key = path.to_string_lossy().replace('\\', "/");
                    if self.seen_proofs.get(&key) == Some(&hash) {
                        continue;
                    }
                    self.seen_proofs.insert(key, hash);
                    out.push(IngestEnvelope {
                        envelope_id: Uuid::new_v4(),
                        channel_id: Self::CHANNEL_ID.to_string(),
                        observed_at_utc: manifest.observed_at_utc,
                        trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                        payload: EnvelopePayload::VerificationProofAttachment {
                            target_intent_or_artifact_hint: manifest.target_intent_or_artifact_hint,
                            proof_kind: manifest.proof_kind,
                            content_sha256: hash,
                            extracted_metadata: manifest.extracted_metadata,
                        },
                    });
                }
            }
        }

        Ok(out)
    }
}

fn resolve_proof_digest(manifest: &ProofDropManifest) -> Result<[u8; 32], IngestError> {
    if let Some(digest) = manifest.content_sha256 {
        if digest != [0u8; 32] {
            return Ok(digest);
        }
    }
    if let Some(ref raw) = manifest.artifact_bytes_utf8 {
        return Ok(sha256_bytes(raw.as_bytes()));
    }
    Err(IngestError::MalformedPayload(
        "proof attachment missing non-zero content_sha256 or artifact_bytes_utf8".to_string(),
    ))
}

fn normalize_line_endings(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let result = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

fn collect_markdown_files(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), IngestError> {
    if path.is_file() {
        if path.extension().and_then(|s| s.to_str()) == Some("md") {
            out.push(path.to_path_buf());
        }
        return Ok(());
    }
    let entries = fs::read_dir(path).map_err(|e| IngestError::PluginFailure {
        plugin_id: FreeformNoteChannel::CHANNEL_ID.to_string(),
        reason: e.to_string(),
    })?;
    for entry in entries.flatten() {
        let child = entry.path();
        if child.is_dir() {
            collect_markdown_files(&child, out)?;
        } else if child.extension().and_then(|s| s.to_str()) == Some("md") {
            out.push(child);
        }
    }
    Ok(())
}

fn collect_proof_manifests(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), IngestError> {
    if dir.is_file() {
        if dir.extension().and_then(|s| s.to_str()) == Some("json") {
            out.push(dir.to_path_buf());
        }
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| IngestError::PluginFailure {
        plugin_id: ProofAttachmentChannel::CHANNEL_ID.to_string(),
        reason: e.to_string(),
    })?;
    for entry in entries.flatten() {
        let child = entry.path();
        if child.is_file() && child.extension().and_then(|s| s.to_str()) == Some("json") {
            out.push(child);
        }
    }
    Ok(())
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}
