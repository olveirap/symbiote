//! Module 01: 2-Layer Sensory & Semantic Ingest Pipeline (`mod-01-sensory-ingest`).
//!
//! - **Layer 1A (`channels`)**: Source-agnostic raw capture channels (`FreeformNoteChannel`,
//!   `PassiveIpcChannel`, `ProofAttachmentChannel`) emitting [`IngestEnvelope`] batches.
//! - **Layer 1B (`extractors`)**: Reconciles mutable daily notes against `DailyClaimLedger`,
//!   infers `IntentLifecycleState::Candidate` goals, verifies multi-modal proofs, and hosts
//!   deterministic filtering (`ArtifactFilter`) + fallback enrichers (`SemanticEnricher`).
//! - **Domain Plugins (`plugins`)**: Pluggable craft rehydrators (`DevCraftPlugin`,
//!   `GeneralKnowledgePlugin`).

use std::io;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glob::Pattern;
use serde::{Deserialize, Serialize};
use symbiote_core::{
    BoundaryEventKind, CanonicalActivityCategory, DomainId, EnvelopePayload, GoalVectorIndex,
    IngestEnvelope, InvariantStatus, SemanticTag, SourceTrustTier, TelemetryEventType,
    TelemetrySignal,
};
use symbiote_semantic_provider::{JsonSchema, SemanticCapability};
use uuid::Uuid;

pub mod channels;
pub mod extractors;
pub mod plugins;

pub use channels::{
    BurstCoalescer, FreeformNoteChannel, IdempotencyLruCache, IngestionChannel, PassiveIpcChannel,
    ProofAttachmentChannel, ProofDropManifest, BURST_COALESCING_WINDOW_SECS,
    IDEMPOTENCY_LRU_CAPACITY, MAX_BODY_BYTES,
};
pub use extractors::{
    BatchExtractionOutput, CommittedClaimRecord, DailyClaimLedger, EnvelopeParts,
    ExtractedEntryKind, ExtractedNoteEntry, ExtractedOathCandidate, NoteBatchReconciler,
    NoteReconciliationReport, ProofVerificationResult, ProofVerifier, ReconciliationOutcome,
    DEFAULT_PROOF_MAX_AGE_SECS,
};
pub use plugins::*;

pub const MAX_DIFF_MAGNITUDE: f64 = 1000.0;
pub const MAX_TIMER_MINUTES: f64 = 240.0;
pub const HARD_INFERENCE_TIMEOUT_MS: u64 = 2500;
pub const MAX_EXCERPT_CHARS: usize = 120;

/// Glob wrapper used by `ArtifactFilter::sanitize_magnitude` (`mod-01-sensory-ingest`).
#[derive(Clone, Debug)]
pub struct Glob {
    raw: String,
    pattern: Pattern,
}

impl Glob {
    pub fn new(pattern: &str) -> Result<Self, glob::PatternError> {
        Ok(Self {
            raw: pattern.to_string(),
            pattern: Pattern::new(pattern)?,
        })
    }

    pub fn matches(&self, path: &str) -> bool {
        let normalized = path.replace('\\', "/");
        self.pattern.matches(&normalized)
            || normalized
                .rsplit('/')
                .next()
                .map(|basename| self.pattern.matches(basename))
                .unwrap_or(false)
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

/// Default exclusion globs from `mod-01-sensory-ingest` Section 4 Step 2.
pub fn default_ignore_globs() -> Vec<Glob> {
    [
        "*.lock",
        "*lock.json",
        "package-lock.json",
        "Cargo.lock",
        "poetry.lock",
        "*.min.js",
        "*.svg",
        "dist/*",
        "node_modules/*",
    ]
    .iter()
    .filter_map(|g| Glob::new(g).ok())
    .collect()
}

/// Named-pipe / JSONL spool ingestion server backed by Layer 1A [`PassiveIpcChannel`].
pub struct IpcIngestServer;

impl IpcIngestServer {
    /// Reads existing spooled events and keeps tailing `pipe_path` on a background thread,
    /// stopping cleanly if the returned [`Receiver`] is dropped.
    pub fn listen(pipe_path: &Path) -> Result<Receiver<IngestEnvelope>, io::Error> {
        let (tx, rx) = mpsc::channel();
        let mut channel = PassiveIpcChannel::from_pipe(pipe_path);
        if pipe_path.exists() {
            let initial = channel
                .drain_envelopes()
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{e:?}")))?;
            for env in initial {
                if tx.send(env).is_err() {
                    return Ok(rx);
                }
            }
        }

        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(25));
            match channel.drain_envelopes() {
                Ok(batch) => {
                    for env in batch {
                        if tx.send(env).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => {
                    // Preserve listener liveness if an invalid line arrived; offset advanced past it.
                }
            }
        });

        Ok(rx)
    }

    /// Converts a sanitized & enriched [`IngestEnvelope`] into a normalized [`TelemetrySignal`].
    pub fn into_telemetry_signal(
        envelope: &IngestEnvelope,
        ignore_globs: &[Glob],
        semantic_tag: Option<SemanticTag>,
    ) -> TelemetrySignal {
        let parts = EnvelopeParts::from_envelope(envelope).unwrap_or_else(|_| EnvelopeParts {
            signal_id: envelope.envelope_id.to_string(),
            channel_id: envelope.channel_id.clone(),
            event_kind: BoundaryEventKind::Commit,
            observed_at_utc: envelope.observed_at_utc,
            raw_magnitude: 0.0,
            trust_tier: envelope.trust_tier,
            category_hint: None,
            body: String::new(),
            file_paths: None,
        });
        let sanitized_mag = ArtifactFilter::sanitize_magnitude(envelope, ignore_globs);
        let (base_eta, invariant_status) = match parts.event_kind {
            BoundaryEventKind::Abort => (0.0, InvariantStatus::BrokenConstraint),
            BoundaryEventKind::Override => (0.20, InvariantStatus::UnverifiedChurn),
            BoundaryEventKind::IdleTick => (0.0, InvariantStatus::UnverifiedChurn),
            BoundaryEventKind::Start | BoundaryEventKind::Commit | BoundaryEventKind::Complete => {
                match parts.trust_tier {
                    SourceTrustTier::SubjectiveSelfReport => {
                        (0.50, InvariantStatus::UnverifiedChurn)
                    }
                    SourceTrustTier::CorroboratedClaim => (0.70, InvariantStatus::Verified),
                    SourceTrustTier::VerifiedObjectiveProof => (0.90, InvariantStatus::Verified),
                }
            }
        };

        let resolved_tag = semantic_tag.or_else(|| {
            let domain_id = parts.category_hint.map(|cat| match cat {
                CanonicalActivityCategory::StructuralDesign => DomainId::Architecture,
                CanonicalActivityCategory::TacticalExecution => DomainId::Implementation,
                CanonicalActivityCategory::KnowledgeExploration => DomainId::Research,
                CanonicalActivityCategory::RigorousVerification => DomainId::Verification,
                CanonicalActivityCategory::KineticHighIntensity => DomainId::Delivery,
                CanonicalActivityCategory::SomaticEndurance => DomainId::Maintenance,
                CanonicalActivityCategory::SocialAlignment => DomainId::Coordination,
                CanonicalActivityCategory::LeisureAndSanctuary => DomainId::Recovery,
                CanonicalActivityCategory::BoundaryOverdrive => DomainId::Overdrive,
            })?;
            let is_high_entropy = parts.event_kind == BoundaryEventKind::Abort
                || parts.event_kind == BoundaryEventKind::Override;
            Some(SemanticTag {
                domain_id,
                depth_weight: f64::from(base_eta).clamp(0.1, 1.0),
                is_high_entropy,
                goal_cosine_distance: 0.25,
                salient_excerpt: if parts.body.trim().is_empty() {
                    None
                } else {
                    Some(parts.body.chars().take(MAX_EXCERPT_CHARS).collect())
                },
            })
        });

        TelemetrySignal {
            signal_id: parts.signal_id,
            source_id: parts.channel_id,
            event_type: TelemetryEventType::from(parts.event_kind),
            timestamp: parts.observed_at_utc as i64,
            raw_magnitude: sanitized_mag,
            convergence_ratio: base_eta,
            trust_tier: parts.trust_tier,
            invariant_status,
            semantic_classification: resolved_tag,
        }
    }
}

/// Helper builder for creating [`IngestEnvelope`] passive telemetry payloads cleanly.
pub fn build_passive_envelope(
    channel_id: impl Into<String>,
    observed_at_utc: u64,
    trust_tier: SourceTrustTier,
    event_kind: BoundaryEventKind,
    raw_magnitude: f32,
    body: Option<&str>,
    file_paths: Option<&[String]>,
) -> IngestEnvelope {
    let metadata_json = match (body, file_paths) {
        (Some(b), Some(fps)) => serde_json::json!({
            "unstructured_body": b,
            "file_paths": fps
        })
        .to_string(),
        (Some(b), None) => b.to_string(),
        (None, Some(fps)) => serde_json::json!({ "file_paths": fps }).to_string(),
        (None, None) => String::new(),
    };
    IngestEnvelope {
        envelope_id: Uuid::new_v4(),
        channel_id: channel_id.into(),
        observed_at_utc,
        trust_tier,
        payload: EnvelopePayload::PassiveTelemetryEvent {
            event_kind,
            raw_magnitude,
            category_hint: None,
            metadata_json,
        },
    }
}

/// Magnitude sanitizer and lockfile/generated-asset filter (`mod-01-sensory-ingest`).
pub struct ArtifactFilter;

impl ArtifactFilter {
    /// Strips files matching `ignore_globs` and clamps remaining `raw_magnitude`.
    pub fn sanitize_magnitude(envelope: &IngestEnvelope, ignore_globs: &[Glob]) -> f64 {
        let Ok(parts) = EnvelopeParts::from_envelope(envelope) else {
            return 0.0;
        };
        let max_cap = match parts.event_kind {
            BoundaryEventKind::Commit => MAX_DIFF_MAGNITUDE,
            _ => MAX_TIMER_MINUTES,
        };

        if let Some(paths) = &parts.file_paths {
            if !paths.is_empty() {
                let mut explicit_line_sum = 0.0;
                let mut has_explicit_counts = false;
                let mut kept_files = 0usize;
                let mut total_files = 0usize;

                for entry in paths {
                    total_files += 1;
                    let (clean_path, line_count_opt) = Self::parse_path_and_count(entry);
                    let is_ignored = ignore_globs.iter().any(|g| g.matches(clean_path));
                    if !is_ignored {
                        kept_files += 1;
                        if let Some(lines) = line_count_opt {
                            has_explicit_counts = true;
                            explicit_line_sum += lines;
                        }
                    } else if line_count_opt.is_some() {
                        has_explicit_counts = true;
                    }
                }

                if kept_files == 0 {
                    return 0.0;
                }

                if has_explicit_counts {
                    return explicit_line_sum.clamp(0.0, max_cap);
                }

                if let Some(diffstat_sum) =
                    Self::extract_non_ignored_diffstat(&parts.body, ignore_globs)
                {
                    return diffstat_sum.clamp(0.0, max_cap);
                }

                let ratio = (kept_files as f64) / (total_files as f64);
                return (parts.raw_magnitude * ratio).clamp(0.0, max_cap);
            }
        }

        parts.raw_magnitude.clamp(0.0, max_cap)
    }

    fn parse_path_and_count(entry: &str) -> (&str, Option<f64>) {
        if let Some((path_part, count_part)) = entry.rsplit_once(':') {
            if let Ok(lines) = count_part.trim().parse::<f64>() {
                return (path_part.trim(), Some(lines));
            }
        }
        (entry.trim(), None)
    }

    fn extract_non_ignored_diffstat(body: &str, ignore_globs: &[Glob]) -> Option<f64> {
        let mut matched_any = false;
        let mut kept_sum = 0.0;
        for line in body.lines() {
            if let Some((left, right)) = line.split_once('|') {
                let path = left.trim();
                let num_token = right.split_whitespace().next().unwrap_or("");
                if let Ok(lines) = num_token.parse::<f64>() {
                    matched_any = true;
                    let ignored = ignore_globs.iter().any(|g| g.matches(path));
                    if !ignored {
                        kept_sum += lines;
                    }
                }
            }
        }
        if matched_any {
            Some(kept_sum)
        } else {
            None
        }
    }
}

/// Local planned goal vector index used to compute `goal_cosine_distance` (`mod-01-sensory-ingest`).
#[derive(Clone, Debug, Default)]
pub struct VectorIndex {
    pub active_goal_keywords: Vec<String>,
}

impl VectorIndex {
    pub fn new(goals: Vec<String>) -> Self {
        Self {
            active_goal_keywords: goals,
        }
    }
}

impl GoalVectorIndex for VectorIndex {
    fn nearest_cosine_distance(&self, artifact_text: &str) -> f64 {
        if self.active_goal_keywords.is_empty() {
            return 0.20;
        }
        let lower = artifact_text.to_lowercase();
        let hits = self
            .active_goal_keywords
            .iter()
            .filter(|kw| lower.contains(&kw.to_lowercase()))
            .count();

        if hits == 0 {
            0.85
        } else {
            let ratio = (hits as f64 / self.active_goal_keywords.len() as f64).clamp(0.0, 1.0);
            (1.0 - ratio) * 0.50
        }
    }
}

/// Deterministic regex/keyword/extension fallback when inference times out or runs in HeuristicOnly profile (`mod-01`).
pub struct HeuristicFallback;

impl HeuristicFallback {
    pub fn classify(
        file_paths: Option<&[String]>,
        unstructured_body: &str,
        goal_index: &VectorIndex,
    ) -> SemanticTag {
        let lower = unstructured_body.to_lowercase();

        let is_high_entropy = lower.contains("hotfix")
            || lower.contains("revert")
            || lower.contains("panic")
            || lower.contains("urgent")
            || lower.contains("hack")
            || lower.contains("wip");

        let domain_id = if let Some(paths) = file_paths {
            Self::domain_from_paths(paths).unwrap_or_else(|| Self::domain_from_text(&lower))
        } else {
            Self::domain_from_text(&lower)
        };

        let depth_weight = if lower.contains("spec")
            || lower.contains("proof")
            || lower.contains("architecture")
            || lower.contains("refactor")
        {
            0.85
        } else if is_high_entropy {
            0.45
        } else {
            0.60
        };

        let goal_cosine_distance = goal_index.nearest_cosine_distance(unstructured_body);
        let trimmed = unstructured_body.trim();
        let salient_excerpt = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.chars().take(MAX_EXCERPT_CHARS).collect())
        };

        SemanticTag {
            domain_id,
            depth_weight,
            is_high_entropy,
            goal_cosine_distance,
            salient_excerpt,
        }
    }

    fn domain_from_paths(paths: &[String]) -> Option<DomainId> {
        for p in paths {
            let lower = p.to_lowercase();
            if lower.ends_with(".rs") || lower.ends_with(".c") || lower.ends_with(".cpp") {
                return Some(DomainId::Architecture);
            }
            if lower.ends_with(".sh")
                || lower.ends_with(".py")
                || lower.contains(".github/workflows")
            {
                return Some(DomainId::Implementation);
            }
            if lower.ends_with(".tla") || lower.contains("spec") || lower.contains("proof") {
                return Some(DomainId::Verification);
            }
            if lower.ends_with(".md") || lower.ends_with(".txt") {
                return Some(DomainId::Research);
            }
        }
        None
    }

    fn domain_from_text(lower: &str) -> DomainId {
        if lower.contains("hotfix")
            || lower.contains("incident")
            || lower.contains("legacy")
            || lower.contains("binge")
            || lower.contains("all-nighter")
        {
            DomainId::Overdrive
        } else if lower.contains("spec") || lower.contains("formal") || lower.contains("verify") {
            DomainId::Verification
        } else if lower.contains("ci") || lower.contains("script") || lower.contains("pipeline") {
            DomainId::Implementation
        } else if lower.contains("read") || lower.contains("literature") || lower.contains("notes")
        {
            DomainId::Research
        } else if lower.contains("rest") || lower.contains("sanctuary") || lower.contains("sleep") {
            DomainId::Recovery
        } else if lower.contains("triage") || lower.contains("inbox") || lower.contains("meeting") {
            DomainId::Coordination
        } else if lower.contains("sprint") || lower.contains("release") || lower.contains("deploy")
        {
            DomainId::Delivery
        } else {
            DomainId::Architecture
        }
    }
}

/// Trait and implementation for `SemanticEnricher` (`mod-01-sensory-ingest` Section 3 & 4).
pub trait SemanticEnricherTrait {
    fn enrich(&self, body: &str, goal_index: &VectorIndex, timeout_ms: u64) -> SemanticTag;
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct ExtractedSemanticTag {
    domain_key: Option<String>,
    category: Option<CanonicalActivityCategory>,
    depth_weight: f64,
    is_high_entropy: bool,
    salient_excerpt: Option<String>,
}

impl JsonSchema for ExtractedSemanticTag {
    fn schema_name() -> &'static str {
        "ExtractedSemanticTag"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "domain_key": { "type": ["string", "null"] },
                "category": { "type": ["string", "null"] },
                "depth_weight": { "type": "number" },
                "is_high_entropy": { "type": "boolean" },
                "salient_excerpt": { "type": ["string", "null"] }
            },
            "required": ["depth_weight", "is_high_entropy"]
        })
    }
}

#[derive(Clone, Default)]
pub struct SemanticEnricher {
    /// Optional simulated inference latency in milliseconds for testing timeout resilience.
    pub simulated_inference_delay_ms: u64,
    provider: Option<Arc<dyn SemanticCapability>>,
}

impl std::fmt::Debug for SemanticEnricher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SemanticEnricher")
            .field(
                "simulated_inference_delay_ms",
                &self.simulated_inference_delay_ms,
            )
            .field("has_provider", &self.provider.is_some())
            .finish()
    }
}

impl SemanticEnricher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_simulated_delay(delay_ms: u64) -> Self {
        Self {
            simulated_inference_delay_ms: delay_ms,
            provider: None,
        }
    }

    /// Attaches a real [`SemanticCapability`] backend (local daemon, ephemeral worker, or override).
    pub fn with_provider(provider: Arc<dyn SemanticCapability>) -> Self {
        Self {
            simulated_inference_delay_ms: 0,
            provider: Some(provider),
        }
    }

    /// Enriches `body` into a bounded `SemanticTag`, enforcing a hard `2500ms` cap (`HARD_INFERENCE_TIMEOUT_MS`).
    pub fn enrich(&self, body: &str, goal_index: &VectorIndex, timeout_ms: u64) -> SemanticTag {
        let effective_budget_ms = timeout_ms.min(HARD_INFERENCE_TIMEOUT_MS);
        let started = Instant::now();

        if self.simulated_inference_delay_ms > 0 {
            if self.simulated_inference_delay_ms > effective_budget_ms {
                return HeuristicFallback::classify(None, body, goal_index);
            }
            std::thread::sleep(Duration::from_millis(self.simulated_inference_delay_ms));
        }

        if started.elapsed() > Duration::from_millis(effective_budget_ms) {
            return HeuristicFallback::classify(None, body, goal_index);
        }

        if let Some(ref cap) = self.provider {
            let fallback_tag = HeuristicFallback::classify(None, body, goal_index);
            let fallback_extract = ExtractedSemanticTag {
                domain_key: Some(fallback_tag.domain_id.as_str().to_string()),
                category: None,
                depth_weight: fallback_tag.depth_weight,
                is_high_entropy: fallback_tag.is_high_entropy,
                salient_excerpt: fallback_tag.salient_excerpt.clone(),
            };
            if let Ok(parsed) = symbiote_semantic_provider::extract_structured_typed(
                cap.as_ref(),
                "Classify artifact domain, depth_weight [0.1,1.0], and entropy flag.",
                body,
                |_| fallback_extract.clone(),
            ) {
                let domain_id = parsed
                    .domain_key
                    .as_deref()
                    .and_then(DomainId::from_key)
                    .unwrap_or(fallback_tag.domain_id);
                let excerpt = parsed
                    .salient_excerpt
                    .or(fallback_tag.salient_excerpt)
                    .map(|s| s.chars().take(MAX_EXCERPT_CHARS).collect());
                return SemanticTag {
                    domain_id,
                    depth_weight: parsed.depth_weight.clamp(0.1, 1.0),
                    is_high_entropy: parsed.is_high_entropy,
                    goal_cosine_distance: fallback_tag.goal_cosine_distance,
                    salient_excerpt: excerpt,
                };
            }
        }

        HeuristicFallback::classify(None, body, goal_index)
    }
}

impl SemanticEnricherTrait for SemanticEnricher {
    fn enrich(&self, body: &str, goal_index: &VectorIndex, timeout_ms: u64) -> SemanticTag {
        SemanticEnricher::enrich(self, body, goal_index, timeout_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use symbiote_core::{
        AmbiguityKind, ArtifactNode, GraphDelta, InstrumentationPlugin, IntentExecutionGraph,
        IntentLifecycleState, IntentNode, ProofKind, VerificationNode, VerificationStatus,
    };
    use symbiote_semantic_provider::AdaptiveSemanticProvider;

    #[test]
    fn test_artifact_filter_strips_package_lock_and_keeps_source_lines() {
        let ignore_globs = default_ignore_globs();
        let envelope = build_passive_envelope(
            "git_hook",
            1_700_000_000,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Commit,
            500.0,
            Some("package-lock.json | 490 +++++++++++++++++++++++++++++++++++++\nsrc/engine.rs | 10 ++"),
            Some(&[
                "package-lock.json:490".to_string(),
                "src/engine.rs:10".to_string(),
            ]),
        );

        let sanitized = ArtifactFilter::sanitize_magnitude(&envelope, &ignore_globs);
        assert!((sanitized - 10.0).abs() < 1e-9);
    }

    #[test]
    fn test_semantic_enricher_aborts_on_3000ms_stall_with_deterministic_fallback() {
        let enricher = SemanticEnricher::with_simulated_delay(3000);
        let goal_index = VectorIndex::new(vec!["architecture".to_string(), "spec".to_string()]);
        let tag = enricher.enrich(
            "refactor: formalize architecture spec for deterministic core",
            &goal_index,
            HARD_INFERENCE_TIMEOUT_MS,
        );

        assert_eq!(tag.domain_id, DomainId::Verification);
        assert!((tag.depth_weight - 0.85).abs() < 1e-9);
        assert!(!tag.is_high_entropy);
        assert!(tag.salient_excerpt.is_some());
    }

    #[test]
    fn test_idempotency_lru_and_burst_coalescer() {
        let mut cache = IdempotencyLruCache::new(3);
        assert!(cache.check_and_insert("k1"));
        assert!(!cache.check_and_insert("k1"));

        let mut coalescer = BurstCoalescer::default();
        let p1 = build_passive_envelope(
            "git_hook",
            1_700_000_000,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Commit,
            15.0,
            None,
            Some(&["src/a.rs".to_string()]),
        );
        let p2 = build_passive_envelope(
            "git_hook",
            1_700_000_002,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Commit,
            25.0,
            None,
            Some(&["src/b.rs".to_string()]),
        );
        assert!(coalescer.push(p1).is_none());
        assert!(coalescer.push(p2).is_none());
        let merged = coalescer.flush().expect("coalesced envelope");
        let parts = EnvelopeParts::from_envelope(&merged).unwrap();
        assert!((parts.raw_magnitude - 40.0).abs() < 1e-9);
        assert_eq!(parts.file_paths.unwrap().len(), 2);
    }

    #[test]
    fn test_dev_and_general_knowledge_plugins_rehydrate_and_slice_bottleneck() {
        let mut graph = IntentExecutionGraph::new(10.0);
        graph.realize(&GraphDelta {
            upserted_intents: vec![IntentNode {
                intent_id: "intent:raft".to_string(),
                label: "Consensus Engine".to_string(),
                domain_slot: DomainId::Architecture,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::ActiveCrucible,
                ..Default::default()
            }],
            upserted_artifacts: vec![ArtifactNode {
                artifact_id: "art:src/consensus.rs".to_string(),
                label: "src/consensus.rs".to_string(),
                linked_intent_ids: vec!["intent:raft".to_string()],
                accumulated_churn: 0.0,
                last_touched_at: 1_700_000_000,
                mean_convergence_eta: 1.0,
                ..Default::default()
            }],
            upserted_verifications: vec![VerificationNode {
                verification_id: "ver:consensus_tests".to_string(),
                label: "consensus_test_suite".to_string(),
                linked_artifact_id: "art:src/consensus.rs".to_string(),
                status: VerificationStatus::Untested,
                last_run_at: 0,
                ..Default::default()
            }],
            ..Default::default()
        });

        let dev_plugin = DevCraftPlugin::new(vec!["consensus".to_string()]);
        let thrash_env = build_passive_envelope(
            "git_hook",
            1_700_001_000,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Commit,
            25.0,
            Some("wip: rewrite consensus loop todo hack"),
            Some(&["src/consensus.rs:25".to_string()]),
        );

        let (sig1, delta1) = dev_plugin
            .rehydrate(&thrash_env, &graph)
            .expect("rehydrate succeeds");
        assert_eq!(sig1.invariant_status, InvariantStatus::UnverifiedChurn);
        assert!(sig1.convergence_ratio < 0.35);
        graph.realize(&delta1);

        let slice = graph
            .slice_bottleneck()
            .expect("BottleneckSlice must be identified after unverified churn");
        assert_eq!(slice.intent_label, "Consensus Engine");
        assert_eq!(slice.artifact_label, "src/consensus.rs");
        assert_eq!(slice.broken_or_unrun_verification, "consensus_test_suite");

        let scholar_plugin = GeneralKnowledgePlugin::new(vec!["ontology".to_string()]);
        let notes_env = build_passive_envelope(
            "obsidian_watcher",
            1_700_002_000,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Commit,
            15.0,
            Some("## Ontology Theorem\n- [x] synthesis: @cite(shannon1948) recall_passed"),
            Some(&["notes/ontology.md:15".to_string()]),
        );
        let (sig2, _delta2) = scholar_plugin
            .rehydrate(&notes_env, &graph)
            .expect("scholar rehydrate succeeds");
        assert_eq!(sig2.invariant_status, InvariantStatus::Verified);
        assert!(sig2.convergence_ratio >= 0.70);
    }

    #[test]
    fn test_freeform_logseq_note_idempotency_and_ambiguity() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut channel = FreeformNoteChannel::in_memory();

        // Save 1: Initial Logseq daily note with one completed activity and one TODO candidate goal
        channel.push_note_batch(
            "journals/2026_11_13.md",
            "- [x] Ran 5km morning interval track\n- [ ] TODO Implement raft snapshot compaction\n",
            1_700_600_000,
        );
        let batch1 = channel.drain_envelopes_at(1_700_600_000).unwrap();
        assert_eq!(batch1.len(), 1);
        assert_eq!(batch1[0].trust_tier, SourceTrustTier::SubjectiveSelfReport);

        let rep1 = NoteBatchReconciler::reconcile_freeform_note(
            &batch1[0],
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(rep1.emitted_signals.len(), 1);
        assert_eq!(ledger.committed_claims().len(), 1);
        assert_eq!(graph.intents.len(), 1);
        assert!(matches!(
            graph.intents[0].lifecycle_state,
            IntentLifecycleState::Candidate {
                mention_count: 1,
                ..
            }
        ));

        // Save 2: User re-saves the exact same content -> Layer 1A deduplicates; Layer 1B also stays idempotent
        channel.push_note_batch(
            "journals/2026_11_13.md",
            "- [x] Ran 5km morning interval track\n- [ ] TODO Implement raft snapshot compaction\n",
            1_700_600_060,
        );
        assert!(channel
            .drain_envelopes_at(1_700_600_060)
            .unwrap()
            .is_empty());

        // Save 3: User appends a second distinct item while keeping line 1 intact -> NO double-count on line 1
        channel.push_note_batch(
            "journals/2026_11_13.md",
            "- [x] Ran 5km morning interval track\n- Studied type theory lecture 45m\n- [ ] TODO Implement raft snapshot compaction\n",
            1_700_600_120,
        );
        let batch3 = channel.drain_envelopes_at(1_700_600_120).unwrap();
        let rep3 = NoteBatchReconciler::reconcile_freeform_note(
            &batch3[0],
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(
            rep3.emitted_signals.len(),
            1,
            "only newly appended line should emit signal"
        );
        assert!(rep3.emitted_signals[0]
            .semantic_classification
            .as_ref()
            .unwrap()
            .salient_excerpt
            .as_deref()
            .unwrap()
            .contains("type theory"));
        assert_eq!(ledger.committed_claims().len(), 2);

        // Save 4: User modifies the existing first line in-place (5km -> 8km) -> AmbiguityConflict, zero mutation!
        channel.push_note_batch(
            "journals/2026_11_13.md",
            "- [x] Ran 8km morning interval track\n- Studied type theory lecture 45m\n",
            1_700_600_240,
        );
        let batch4 = channel.drain_envelopes_at(1_700_600_240).unwrap();
        let rep4 = NoteBatchReconciler::reconcile_freeform_note(
            &batch4[0],
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(
            rep4.emitted_signals.len(),
            0,
            "ambiguous edit must hold mutation"
        );
        assert_eq!(rep4.ambiguity_conflicts.len(), 1);
        assert_eq!(
            rep4.ambiguity_conflicts[0].conflict_kind,
            AmbiguityKind::PotentialDoubleCountEdit
        );
        assert_eq!(ledger.committed_claims().len(), 2);
    }

    #[test]
    fn test_proof_verifier_upgrades_claim_and_marks_graph_passing() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut note_chan = FreeformNoteChannel::in_memory();

        note_chan.push_note_batch(
            "journals/2026_11_13.md",
            "- [x] Completed 5km morning cardio run\n",
            1_700_700_000,
        );
        let note_env = &note_chan.drain_envelopes_at(1_700_700_000).unwrap()[0];
        let rep = NoteBatchReconciler::reconcile_freeform_note(
            note_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(rep.emitted_signals.len(), 1);
        assert_eq!(
            ledger.committed_claims()[0].trust_tier,
            SourceTrustTier::SubjectiveSelfReport
        );

        let mut proof_chan = ProofAttachmentChannel::default();
        let mut meta = BTreeMap::new();
        meta.insert("exif_timestamp_utc".to_string(), "1700700300".to_string());
        proof_chan.stage_raw_bytes(
            "morning cardio run",
            ProofKind::PhotoExifReceipt,
            b"exif-jpeg-track-receipt-bytes",
            1_700_700_600,
            meta,
        );
        let proof_env = &proof_chan.drain_envelopes().unwrap()[0];
        let ver_res = ProofVerifier::attach_proof(
            proof_env,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
        )
        .unwrap();

        assert!(!ver_res.updated_verification_ids.is_empty());
        assert_eq!(
            ledger.committed_claims()[0].trust_tier,
            SourceTrustTier::VerifiedObjectiveProof
        );
        assert_eq!(ver_res.elevation_signals.len(), 1);
        assert_eq!(
            ver_res.elevation_signals[0].trust_tier,
            SourceTrustTier::VerifiedObjectiveProof
        );
        assert_eq!(graph.verifications[0].status, VerificationStatus::Passing);
    }

    #[test]
    fn test_explicit_now_utc_time_decoupling_in_channels_and_proof_verifier() {
        let temp_dir =
            std::env::temp_dir().join(format!("symbiote_note_clock_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let note_path = temp_dir.join("2026_11_13.md");
        std::fs::write(&note_path, "- practiced kata 25m").unwrap();

        let deterministic_utc = 1_700_800_000;
        let mut channel =
            FreeformNoteChannel::watch_path(&note_path).with_clock_utc(deterministic_utc);
        let drained = channel.drain_envelopes().unwrap();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].observed_at_utc, deterministic_utc);

        let _ = std::fs::remove_dir_all(&temp_dir);

        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::default();
        let mut graph = IntentExecutionGraph::default();
        let mut note_chan = FreeformNoteChannel::in_memory().with_clock_utc(deterministic_utc);
        note_chan.push_note_batch(
            "journals/kata.md",
            "- [x] Completed Kata proof log 25m\n",
            deterministic_utc,
        );
        let note_env = &note_chan.drain_envelopes().unwrap()[0];
        NoteBatchReconciler::reconcile_freeform_note(note_env, &mut ledger, &mut graph, &provider)
            .unwrap();

        let mut proof_chan = ProofAttachmentChannel::default();
        let mut meta = BTreeMap::new();
        meta.insert("exif_timestamp_utc".to_string(), "1700800000".to_string());
        proof_chan.stage_raw_bytes(
            "Kata proof log",
            ProofKind::AutomatedTestReceipt,
            b"deterministic-receipt",
            deterministic_utc + 100,
            meta,
        );
        let proof_env = &proof_chan.drain_envelopes().unwrap()[0];

        // Under an advanced virtual clock `now_utc`, the proof is stale (> 600s old) and must fail.
        let stale_res = ProofVerifier::attach_proof_at(
            proof_env,
            &mut graph,
            &mut ledger,
            600,
            deterministic_utc + 1_000,
        );
        assert!(stale_res.is_err());

        // Under a virtual clock within max_age_secs, the exact same proof succeeds.
        let fresh_res = ProofVerifier::attach_proof_at(
            proof_env,
            &mut graph,
            &mut ledger,
            600,
            deterministic_utc + 200,
        );
        assert!(fresh_res.is_ok());
        assert_eq!(graph.verifications[0].status, VerificationStatus::Passing);
    }

    #[test]
    fn test_repro_audit_abort_empty_proof_and_ipc_spool_replay() {
        // #4: Abort event must never become Verified / 0.70 convergence_ratio
        let abort_env = build_passive_envelope(
            "workstation_mcp",
            1_700_900_000,
            SourceTrustTier::VerifiedObjectiveProof,
            BoundaryEventKind::Abort,
            1.0,
            None,
            None,
        );
        let abort_sig =
            IpcIngestServer::into_telemetry_signal(&abort_env, &default_ignore_globs(), None);
        assert_eq!(
            abort_sig.invariant_status,
            InvariantStatus::BrokenConstraint
        );
        assert!(abort_sig.convergence_ratio < 0.1);

        // #5: Empty target_intent_or_artifact_hint must be rejected cleanly
        let mut graph = IntentExecutionGraph::default();
        graph.artifacts.push(ArtifactNode {
            artifact_id: "art:a".to_string(),
            label: "Module A".to_string(),
            linked_intent_ids: vec![],
            accumulated_churn: 20.0,
            last_touched_at: 100,
            mean_convergence_eta: 0.2,
            ..Default::default()
        });
        graph.verifications.push(VerificationNode {
            verification_id: "ver:a".to_string(),
            label: "Tests A".to_string(),
            linked_artifact_id: "art:a".to_string(),
            status: VerificationStatus::Untested,
            last_run_at: 0,
            ..Default::default()
        });
        let mut ledger = DailyClaimLedger::new();
        let mut empty_proof_chan = ProofAttachmentChannel::default();
        empty_proof_chan.stage_raw_bytes(
            "",
            ProofKind::AutomatedTestReceipt,
            b"some-proof-bytes",
            1_700_900_000,
            BTreeMap::new(),
        );
        let empty_env = &empty_proof_chan.drain_envelopes().unwrap()[0];
        assert!(
            ProofVerifier::attach_proof_at(empty_env, &mut graph, &mut ledger, 600, 1_700_900_010)
                .is_err(),
            "empty proof hint must never mark graph passing"
        );
        assert_eq!(graph.verifications[0].status, VerificationStatus::Untested);

        // #7: Spool > 1,000 events must not replay on second drain
        let dir = std::env::temp_dir().join(format!("ipc_spool_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let spool = dir.join("events.jsonl");
        let mut jsonl = String::new();
        for i in 0..1050 {
            let env = build_passive_envelope(
                "git_hook",
                1_700_900_000 + i * 10,
                SourceTrustTier::CorroboratedClaim,
                BoundaryEventKind::Commit,
                5.0,
                None,
                None,
            );
            jsonl.push_str(&serde_json::to_string(&env).unwrap());
            jsonl.push('\n');
        }
        std::fs::write(&spool, jsonl).unwrap();
        let mut ipc = PassiveIpcChannel::from_pipe(&spool);
        let first_drain = ipc.drain_envelopes().unwrap();
        assert_eq!(first_drain.len(), 1050);
        let second_drain = ipc.drain_envelopes().unwrap();
        assert!(
            second_drain.is_empty(),
            "already drained spool lines must never replay"
        );

        // Corrupt JSONL line surfaces an explicit error and does not jam subsequent valid appends
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&spool)
            .unwrap();
        use std::io::Write;
        writeln!(f, "{{not valid json").unwrap();
        assert!(ipc.drain_envelopes().is_err());

        // IpcIngestServer::listen stays open and receives newly appended events
        let stream_path = dir.join("stream.jsonl");
        std::fs::write(&stream_path, "").unwrap();
        let rx = IpcIngestServer::listen(&stream_path).unwrap();
        let live_env = build_passive_envelope(
            "pomodoro_ipc",
            1_700_920_000,
            SourceTrustTier::CorroboratedClaim,
            BoundaryEventKind::Complete,
            25.0,
            None,
            None,
        );
        let mut sf = std::fs::OpenOptions::new()
            .append(true)
            .open(&stream_path)
            .unwrap();
        writeln!(sf, "{}", serde_json::to_string(&live_env).unwrap()).unwrap();
        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("listen receiver must stream appended events");
        assert_eq!(received.envelope_id, live_env.envelope_id);
        drop(rx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_semantic_enricher_uses_provider_override() {
        use symbiote_semantic_provider::{DeterministicOverrideProvider, ManualExtractionOverride};

        let provider = DeterministicOverrideProvider::manual(ManualExtractionOverride {
            raw_json_override: Some(serde_json::json!({
                "domain_key": "architecture",
                "category": "StructuralDesign",
                "depth_weight": 0.92,
                "is_high_entropy": false,
                "salient_excerpt": "Contract invariant preserved"
            })),
            ..Default::default()
        });
        let enricher = SemanticEnricher::with_provider(Arc::new(provider));
        let tag = enricher.enrich("architectural upgrade", &VectorIndex::default(), 1000);
        assert_eq!(tag.domain_id, DomainId::Architecture);
        assert!((tag.depth_weight - 0.92).abs() < 1e-6);
        assert_eq!(
            tag.salient_excerpt.as_deref(),
            Some("Contract invariant preserved")
        );
    }

    #[test]
    fn test_duplicate_proof_rejected() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut note_chan = FreeformNoteChannel::in_memory();
        let t0 = 1_700_750_000u64;

        note_chan.push_note_batch(
            "journals/2026_11_18.md",
            "- [x] Completed 5km morning cardio run\n",
            t0,
        );
        let note_env = &note_chan.drain_envelopes_at(t0).unwrap()[0];
        let rep = NoteBatchReconciler::reconcile_freeform_note(
            note_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(rep.emitted_signals.len(), 1);
        assert!(!graph.verifications.is_empty());
        assert!(!graph.verifications[0].is_proof_satisfied);

        let mut proof_chan = ProofAttachmentChannel::default();
        let mut meta = BTreeMap::new();
        meta.insert("exif_timestamp_utc".to_string(), (t0 + 60).to_string());
        proof_chan.stage_raw_bytes(
            "morning cardio run",
            ProofKind::PhotoExifReceipt,
            b"exif-receipt-attempt-1",
            t0 + 120,
            meta.clone(),
        );
        let proof_env_1 = &proof_chan.drain_envelopes().unwrap()[0];
        let res1 = ProofVerifier::attach_proof_at(
            proof_env_1,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            t0 + 120,
        )
        .expect("first proof attachment must succeed");
        assert_eq!(res1.elevation_signals.len(), 1);
        assert!(graph.verifications[0].is_proof_satisfied);
        assert!(graph.artifacts[0].is_proof_satisfied);

        // Attempt 2: identical bytes -> must reject with ProofAlreadySatisfied
        let mut proof_chan_2 = ProofAttachmentChannel::default();
        proof_chan_2.stage_raw_bytes(
            "morning cardio run",
            ProofKind::PhotoExifReceipt,
            b"exif-receipt-attempt-1",
            t0 + 180,
            meta.clone(),
        );
        let proof_env_2 = &proof_chan_2.drain_envelopes().unwrap()[0];
        let err_dup = ProofVerifier::attach_proof_at(
            proof_env_2,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            t0 + 180,
        )
        .expect_err("duplicate proof hash must be rejected");
        assert_eq!(err_dup, symbiote_core::IngestError::ProofAlreadySatisfied);

        // Attempt 3: distinct bytes on the exact same already-verified node -> must reject
        let mut proof_chan_3 = ProofAttachmentChannel::default();
        proof_chan_3.stage_raw_bytes(
            "morning cardio run",
            ProofKind::GpsTraceLog,
            b"gps-receipt-different-bytes-exploit",
            t0 + 240,
            meta,
        );
        let proof_env_3 = &proof_chan_3.drain_envelopes().unwrap()[0];
        let err_already_satisfied = ProofVerifier::attach_proof_at(
            proof_env_3,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            t0 + 240,
        )
        .expect_err("already satisfied node must reject second proof farming attempt");
        assert_eq!(
            err_already_satisfied,
            symbiote_core::IngestError::ProofAlreadySatisfied
        );
        assert_eq!(graph.verifications[0].verified_proof_hashes.len(), 1);
    }

    #[test]
    fn test_log_oath_candidate_vs_explicit() {
        use symbiote_core::{AmbiguityKind, BehavioralPolarity, CrucibleWinCondition, OathSource};
        use symbiote_semantic_provider::{DeterministicOverrideProvider, ManualExtractionOverride};

        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut chan = FreeformNoteChannel::in_memory();
        let t0 = 1_700_810_000u64;

        // 1. Casual journal note -> CandidateOathConfirmation only (no active Crucible armed)
        chan.push_note_batch(
            "journals/2026_11_19_casual.md",
            "Big release Friday—no 2 AM panic sessions\n",
            t0,
        );
        let casual_env = &chan.drain_envelopes_at(t0).unwrap()[0];
        let casual_rep = NoteBatchReconciler::reconcile_freeform_note(
            casual_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();

        assert!(
            casual_rep.explicit_oaths.is_empty() && casual_rep.spawned_crucibles.is_empty(),
            "casual journal note must NOT silently arm an active Crucible"
        );
        assert_eq!(casual_rep.ambiguity_conflicts.len(), 1);
        match &casual_rep.ambiguity_conflicts[0].conflict_kind {
            AmbiguityKind::CandidateOathConfirmation(oath) => {
                assert_eq!(oath.source, OathSource::LogCandidate);
                assert_eq!(
                    oath.target_polarity,
                    BehavioralPolarity::TemperanceVsRecklessness
                );
                assert!(oath.verbatim_excerpt.contains("no 2 AM panic sessions"));
                assert_eq!(
                    oath.win_condition,
                    CrucibleWinCondition::VerifiedBlockQuota {
                        required_blocks: 3,
                        min_eta: 0.60,
                        max_overrides: 0,
                    }
                );
            }
            other => panic!("expected CandidateOathConfirmation, got {other:?}"),
        }
        assert!(
            graph
                .intents
                .iter()
                .any(|i| matches!(i.lifecycle_state, IntentLifecycleState::Candidate { .. })),
            "casual oath must stay in IntentLifecycleState::Candidate until confirmed"
        );
        assert!(
            !graph
                .intents
                .iter()
                .any(|i| i.lifecycle_state == IntentLifecycleState::ActiveCrucible),
            "casual oath must not promote to ActiveCrucible prematurely"
        );

        // 2. Explicit shorthands (#oath, #crucible, "I swear...") -> LogExplicit + immediate CrucibleWindow
        chan.push_note_batch(
            "journals/2026_11_19_explicit.md",
            "#oath Ship the auth boundary without avoiding hard conversations\n#crucible Verify every PR with unit tests before merge\nI swear no burnout crunch nights before Friday release\n",
            t0 + 60,
        );
        let explicit_env = &chan.drain_envelopes_at(t0 + 60).unwrap()[0];
        let explicit_rep = NoteBatchReconciler::reconcile_freeform_note(
            explicit_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();

        assert!(
            explicit_rep.ambiguity_conflicts.is_empty(),
            "explicit shorthands bypass CandidateOathConfirmation"
        );
        assert_eq!(explicit_rep.explicit_oaths.len(), 3);
        assert_eq!(explicit_rep.spawned_crucibles.len(), 3);
        assert!(explicit_rep
            .explicit_oaths
            .iter()
            .all(|o| o.source == OathSource::LogExplicit));
        assert_eq!(
            explicit_rep.explicit_oaths[0].target_polarity,
            BehavioralPolarity::ValorVsAvoidance
        );
        assert_eq!(
            explicit_rep.explicit_oaths[1].target_polarity,
            BehavioralPolarity::DiscernmentVsThrashing
        );
        assert_eq!(
            explicit_rep.explicit_oaths[2].target_polarity,
            BehavioralPolarity::TemperanceVsRecklessness
        );
        assert_eq!(
            explicit_rep.spawned_crucibles[0].starts_at,
            (t0 + 60) as i64
        );

        // 3. Structured LLM JSON extraction respects the same Anti-Accidental-Curse Safeguard
        let structured_provider = DeterministicOverrideProvider::manual(ManualExtractionOverride {
            raw_json_override: Some(serde_json::json!({
                "entries": [],
                "extracted_oaths": [
                    {
                        "milestone_label": "Clean deploy",
                        "verbatim_excerpt": "Need a clean deploy without skipping verification tests",
                        "target_polarity": "DiscernmentVsThrashing",
                        "duration_hours": 48
                    },
                    {
                        "milestone_label": "Rest boundary",
                        "verbatim_excerpt": "#oath Sleep by midnight every night this sprint",
                        "target_polarity": "TemperanceVsRecklessness",
                        "duration_hours": 96
                    }
                ]
            })),
            ..Default::default()
        });
        chan.push_note_batch(
            "journals/2026_11_19_structured.md",
            "Structured oath payload test\n",
            t0 + 120,
        );
        let struct_env = &chan.drain_envelopes_at(t0 + 120).unwrap()[0];
        let struct_rep = NoteBatchReconciler::reconcile_freeform_note(
            struct_env,
            &mut ledger,
            &mut graph,
            &structured_provider,
        )
        .unwrap();
        assert_eq!(struct_rep.ambiguity_conflicts.len(), 1);
        assert_eq!(struct_rep.explicit_oaths.len(), 1);
        assert_eq!(struct_rep.spawned_crucibles.len(), 1);
        assert_eq!(
            struct_rep.explicit_oaths[0].target_polarity,
            BehavioralPolarity::TemperanceVsRecklessness
        );
    }

    #[test]
    fn test_leisure_exempt_from_proof_gate() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut note_chan = FreeformNoteChannel::in_memory();
        let t0 = 1_700_760_000u64;

        note_chan.push_note_batch("journals/2026_11_18.md", "- Rest and recovery break\n", t0);
        let note_env = &note_chan.drain_envelopes_at(t0).unwrap()[0];
        let rep = NoteBatchReconciler::reconcile_freeform_note(
            note_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(rep.emitted_signals.len(), 1);
        let sig = &rep.emitted_signals[0];
        assert_eq!(sig.trust_tier, SourceTrustTier::VerifiedObjectiveProof);
        assert!(sig.convergence_ratio >= 0.79);
        assert_eq!(
            sig.invariant_status,
            symbiote_core::InvariantStatus::Verified
        );
        assert!(
            graph.verifications.is_empty(),
            "leisure claims require no VerificationNode"
        );
        assert_eq!(
            ledger.committed_claims()[0].category,
            CanonicalActivityCategory::LeisureAndSanctuary
        );
        assert_eq!(
            ledger.committed_claims()[0].category.discipline_tier(false),
            symbiote_core::DisciplineTier::IntrinsicExempt
        );
        assert_eq!(
            ledger.committed_claims()[0].category.discipline_tier(true),
            symbiote_core::DisciplineTier::HighDisciplineGated
        );
        assert!(graph.artifacts[0].is_proof_satisfied);
    }

    #[test]
    fn test_attach_proof_by_verification_id_upgrades_artifact_and_claim() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut note_chan = FreeformNoteChannel::in_memory();
        let t0 = 1_700_770_000u64;

        note_chan.push_note_batch(
            "journals/2026_11_18.md",
            "- [x] Completed 5km morning cardio run\n",
            t0,
        );
        let note_env = &note_chan.drain_envelopes_at(t0).unwrap()[0];
        let rep = NoteBatchReconciler::reconcile_freeform_note(
            note_env,
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(rep.emitted_signals.len(), 1);
        assert_eq!(graph.verifications.len(), 1);
        assert_eq!(graph.artifacts.len(), 1);
        let ver_id = graph.verifications[0].verification_id.clone();
        assert!(ver_id.starts_with("ver:note:"));
        assert!(!ProofVerifier::is_target_proof_satisfied(&graph, &ver_id));

        let mut proof_chan = ProofAttachmentChannel::default();
        let mut meta = BTreeMap::new();
        meta.insert("exif_timestamp_utc".to_string(), (t0 + 60).to_string());
        proof_chan.stage_raw_bytes(
            ver_id.clone(),
            ProofKind::PhotoExifReceipt,
            b"audit-verification-receipt",
            t0 + 120,
            meta.clone(),
        );
        let proof_env = &proof_chan.drain_envelopes().unwrap()[0];
        let attached = ProofVerifier::attach_proof_at(
            proof_env,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            t0 + 120,
        )
        .expect("verification_id-targeted proof must succeed");
        assert_eq!(attached.elevation_signals.len(), 1);
        assert!(graph.verifications[0].is_proof_satisfied);
        assert!(
            graph.artifacts[0].is_proof_satisfied,
            "matching verification's linked_artifact_id must propagate lock to ArtifactNode"
        );
        assert_eq!(
            ledger.committed_claims()[0].trust_tier,
            SourceTrustTier::VerifiedObjectiveProof,
            "matching claim in DailyClaimLedger must upgrade via linked artifact"
        );
        assert!(ProofVerifier::is_target_proof_satisfied(&graph, &ver_id));

        // Second attachment by the exact same verification_id must be rejected cleanly
        let mut dup_chan = ProofAttachmentChannel::default();
        dup_chan.stage_raw_bytes(
            ver_id.clone(),
            ProofKind::PhotoExifReceipt,
            b"audit-verification-receipt-2",
            t0 + 180,
            meta,
        );
        let dup_env = &dup_chan.drain_envelopes().unwrap()[0];
        let err = ProofVerifier::attach_proof_at(
            dup_env,
            &mut graph,
            &mut ledger,
            DEFAULT_PROOF_MAX_AGE_SECS,
            t0 + 180,
        )
        .expect_err("locked verification_id must reject duplicate proof");
        assert_eq!(err, symbiote_core::IngestError::ProofAlreadySatisfied);
    }

    #[test]
    fn test_freeform_note_crlf_and_lf_produce_identical_digest_without_double_count() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        let mut ledger = DailyClaimLedger::new();
        let mut graph = IntentExecutionGraph::default();
        let mut channel = FreeformNoteChannel::in_memory();
        let t0 = 1_700_780_000u64;

        channel.push_note_batch(
            "specs/auth_spec.md",
            "- [x] Implement PKCE verifier check 30m\n- [ ] TODO Add token rotation\n",
            t0,
        );
        let batch_lf = channel.drain_envelopes_at(t0).unwrap();
        assert_eq!(batch_lf.len(), 1);
        NoteBatchReconciler::reconcile_freeform_note(
            &batch_lf[0],
            &mut ledger,
            &mut graph,
            &provider,
        )
        .unwrap();
        assert_eq!(ledger.committed_claims().len(), 1);

        channel.push_note_batch(
            "specs/auth_spec.md",
            "- [x] Implement PKCE verifier check 30m\r\n- [ ] TODO Add token rotation\r\n",
            t0 + 60,
        );
        let batch_crlf = channel.drain_envelopes_at(t0 + 60).unwrap();
        assert!(
            batch_crlf.is_empty(),
            "CRLF vs LF save of identical markdown must produce identical digest and zero new envelopes"
        );
        assert_eq!(ledger.committed_claims().len(), 1);
    }
}
