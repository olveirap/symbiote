//! Layer 1B: Signal Extractors & Reconciler (Domain & Graph Mapping).
//!
//! Normalizes source-agnostic [`IngestEnvelope`] batches into [`TelemetrySignal`]s and
//! Graph $C$ [`GraphDelta`]s, reconciles mutable freeform notes against today's
//! [`DailyClaimLedger`], manages [`IntentLifecycleState::Candidate`] goal inferences, and
//! verifies multi-modal proofs to retroactively elevate claim trust tiers.
//!
//! Strictly decoupled from `mod_morphology_communion` (`Mod-03`): interacts with local
//! inference/embeddings exclusively via [`symbiote_semantic_provider::SemanticCapability`].

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use symbiote_core::{
    AmbiguityConflict, AmbiguityKind, ArtifactNode, BehavioralPolarity, BoundaryEventKind,
    CanonicalActivityCategory, CrucibleWinCondition, CrucibleWindow, DisciplineTier, DomainId,
    EnvelopePayload, GraphDelta, IngestEnvelope, IngestError, IntentExecutionGraph,
    IntentLifecycleState, IntentNode, InvariantStatus, OathDeclaration, OathSource, SemanticTag,
    SourceTrustTier, TelemetryEventType, TelemetrySignal, VerificationNode, VerificationStatus,
};
use symbiote_semantic_provider::{
    cosine_similarity_384, deterministic_trigram_embedding, JsonSchema, SemanticCapability,
};
use uuid::Uuid;

pub const DEFAULT_PROOF_MAX_AGE_SECS: u64 = 7 * 86_400;
const SUBJECTIVE_NOTE_ETA_CAP: f32 = 0.90;
const SIMILARITY_OVERLAP_THRESHOLD: f32 = 0.42;

/// Uniform view over any [`IngestEnvelope`] payload used by Layer 1B plugins and filters.
#[derive(Clone, Debug, PartialEq)]
pub struct EnvelopeParts {
    pub signal_id: String,
    pub channel_id: String,
    pub event_kind: BoundaryEventKind,
    pub observed_at_utc: u64,
    pub raw_magnitude: f64,
    pub trust_tier: SourceTrustTier,
    pub category_hint: Option<CanonicalActivityCategory>,
    pub body: String,
    pub file_paths: Option<Vec<String>>,
}

impl EnvelopeParts {
    /// Extracts uniform processing metadata from passive telemetry or note batch envelopes.
    pub fn from_envelope(envelope: &IngestEnvelope) -> Result<Self, IngestError> {
        match &envelope.payload {
            EnvelopePayload::PassiveTelemetryEvent {
                event_kind,
                raw_magnitude,
                category_hint,
                metadata_json,
            } => {
                let (extracted_body, file_paths) = extract_passive_body_and_paths(metadata_json);
                Ok(Self {
                    signal_id: envelope.envelope_id.to_string(),
                    channel_id: envelope.channel_id.clone(),
                    event_kind: *event_kind,
                    observed_at_utc: envelope.observed_at_utc,
                    raw_magnitude: f64::from(*raw_magnitude),
                    trust_tier: envelope.trust_tier,
                    category_hint: *category_hint,
                    body: extracted_body,
                    file_paths,
                })
            }
            EnvelopePayload::FreeformNoteBatch {
                document_uri,
                raw_markdown,
            } => Ok(Self {
                signal_id: envelope.envelope_id.to_string(),
                channel_id: envelope.channel_id.clone(),
                event_kind: BoundaryEventKind::Commit,
                observed_at_utc: envelope.observed_at_utc,
                raw_magnitude: raw_markdown
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .count()
                    .max(1) as f64,
                trust_tier: envelope.trust_tier,
                category_hint: None,
                body: raw_markdown.clone(),
                file_paths: Some(vec![document_uri.clone()]),
            }),
            EnvelopePayload::VerificationProofAttachment { .. } => {
                Err(IngestError::MalformedPayload(
                    "VerificationProofAttachment must be processed via ProofVerifier::attach_proof"
                        .to_string(),
                ))
            }
        }
    }
}

fn extract_passive_body_and_paths(metadata_json: &str) -> (String, Option<Vec<String>>) {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(metadata_json) {
        let body = val
            .get("unstructured_body")
            .or_else(|| val.get("body"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| metadata_json.to_string());
        let file_paths = val.get("file_paths").and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(ToString::to_string))
                .collect::<Vec<_>>()
        });
        (body, file_paths)
    } else {
        (metadata_json.to_string(), None)
    }
}

/// Previously reconciled daily claim stored in [`DailyClaimLedger`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CommittedClaimRecord {
    pub claim_id: String,
    pub canonical_summary: String,
    pub document_uri: String,
    pub category: CanonicalActivityCategory,
    pub domain_id: DomainId,
    pub raw_magnitude: f64,
    pub convergence_ratio: f32,
    pub trust_tier: SourceTrustTier,
    pub committed_at_utc: u64,
    pub normalized_source_line: String,
    pub linked_intent_id: Option<String>,
    pub linked_artifact_id: Option<String>,
}

/// Append-and-reconcile ledger tracking today's committed claims across batch saves.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DailyClaimLedger {
    records: Vec<CommittedClaimRecord>,
}

impl DailyClaimLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn committed_claims(&self) -> &[CommittedClaimRecord] {
        &self.records
    }

    pub fn record_claim(&mut self, record: CommittedClaimRecord) {
        self.records.push(record);
    }

    /// Elevates matching uncorroborated/corroborated claims to `VerifiedObjectiveProof` ($\tau = 1.00$).
    pub fn upgrade_matching_claim_trust(
        &mut self,
        target_hint: &str,
        proof_timestamp_utc: u64,
    ) -> Vec<CommittedClaimRecord> {
        let hint_lower = target_hint.to_lowercase();
        let hint_tokens = significant_tokens(&hint_lower);
        let mut upgraded = Vec::new();

        for rec in &mut self.records {
            if rec.trust_tier == SourceTrustTier::VerifiedObjectiveProof {
                continue;
            }
            if matches_target_hint(rec, &hint_lower, &hint_tokens) {
                rec.trust_tier = SourceTrustTier::VerifiedObjectiveProof;
                rec.committed_at_utc = rec.committed_at_utc.max(proof_timestamp_utc);
                upgraded.push(rec.clone());
            }
        }
        upgraded
    }
}

fn matches_target_hint(
    rec: &CommittedClaimRecord,
    hint_lower: &str,
    hint_tokens: &BTreeSet<String>,
) -> bool {
    if hint_lower.len() < 2 {
        return false;
    }
    if rec.claim_id.eq_ignore_ascii_case(hint_lower)
        || rec.linked_intent_id.as_deref().is_some_and(|id| {
            id.to_lowercase().contains(hint_lower) || hint_lower.contains(&id.to_lowercase())
        })
        || rec.linked_artifact_id.as_deref().is_some_and(|id| {
            id.to_lowercase().contains(hint_lower) || hint_lower.contains(&id.to_lowercase())
        })
        || rec.canonical_summary.to_lowercase().contains(hint_lower)
        || rec.normalized_source_line.contains(hint_lower)
    {
        return true;
    }

    if hint_tokens.is_empty() {
        return false;
    }
    let claim_tokens = significant_tokens(&rec.normalized_source_line);
    !hint_tokens.is_disjoint(&claim_tokens)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtractedEntryKind {
    ActivityClaim,
    CandidateGoalIntent,
    AmbiguousReference,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExtractedNoteEntry {
    pub raw_excerpt: String,
    pub entry_kind: ExtractedEntryKind,
    pub category: CanonicalActivityCategory,
    pub domain_id: DomainId,
    pub estimated_magnitude: f64,
    pub base_convergence_eta: f32,
    pub invariant_status: InvariantStatus,
    pub goal_label: Option<String>,
}

/// Structured high-stakes commitment candidate extracted from a freeform note batch.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExtractedOathCandidate {
    pub milestone_label: String,
    pub verbatim_excerpt: String,
    pub target_polarity: BehavioralPolarity,
    pub duration_hours: u32,
    #[serde(default)]
    pub required_blocks: Option<u8>,
    #[serde(default)]
    pub min_eta: Option<f32>,
    #[serde(default)]
    pub max_overrides: Option<u8>,
}

/// Schema-constrained batch extraction payload returned via [`SemanticCapability::extract_structured`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct BatchExtractionOutput {
    pub entries: Vec<ExtractedNoteEntry>,
    #[serde(default)]
    pub extracted_oaths: Vec<ExtractedOathCandidate>,
}

impl JsonSchema for BatchExtractionOutput {
    fn schema_name() -> &'static str {
        "BatchExtractionOutput"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "required": ["entries"],
            "properties": {
                "entries": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": [
                            "raw_excerpt",
                            "entry_kind",
                            "category",
                            "domain_id",
                            "estimated_magnitude",
                            "base_convergence_eta",
                            "invariant_status"
                        ],
                        "properties": {
                            "raw_excerpt": { "type": "string" },
                            "entry_kind": {
                                "type": "string",
                                "enum": ["ActivityClaim", "CandidateGoalIntent", "AmbiguousReference"]
                            },
                            "category": { "type": "string" },
                            "domain_id": { "type": "string" },
                            "estimated_magnitude": { "type": "number" },
                            "base_convergence_eta": { "type": "number" },
                            "invariant_status": { "type": "string" },
                            "goal_label": { "type": ["string", "null"] }
                        }
                    }
                },
                "extracted_oaths": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": [
                            "milestone_label",
                            "verbatim_excerpt",
                            "target_polarity",
                            "duration_hours"
                        ],
                        "properties": {
                            "milestone_label": { "type": "string" },
                            "verbatim_excerpt": { "type": "string" },
                            "target_polarity": { "type": "string" },
                            "duration_hours": { "type": "integer" },
                            "required_blocks": { "type": ["integer", "null"] },
                            "min_eta": { "type": ["number", "null"] },
                            "max_overrides": { "type": ["integer", "null"] }
                        }
                    }
                }
            }
        })
    }
}

/// Per-item outcome produced by [`NoteBatchReconciler::reconcile_freeform_note`].
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum ReconciliationOutcome {
    NewClaim {
        claim: CommittedClaimRecord,
        signal: TelemetrySignal,
        delta: GraphDelta,
    },
    UnchangedClaim {
        claim_id: String,
    },
    AmbiguousOverlap {
        conflict: AmbiguityConflict,
    },
    InferredGoalIntent {
        intent: IntentNode,
        graph_delta: GraphDelta,
    },
    ExplicitOathDeclared {
        oath: OathDeclaration,
        crucible: CrucibleWindow,
        graph_delta: GraphDelta,
    },
    CandidateOathPending {
        conflict: AmbiguityConflict,
        graph_delta: GraphDelta,
    },
}

/// Aggregated batch result ready for downstream `Mod-02` / `Mod-03` application at batch boundaries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteReconciliationReport {
    pub outcomes: Vec<ReconciliationOutcome>,
    pub emitted_signals: Vec<TelemetrySignal>,
    pub graph_deltas: Vec<GraphDelta>,
    pub ambiguity_conflicts: Vec<AmbiguityConflict>,
    pub explicit_oaths: Vec<OathDeclaration>,
    pub spawned_crucibles: Vec<CrucibleWindow>,
}

const NOTE_EXTRACTION_SYSTEM_CONSTRAINT: &str = "\
You are a deterministic claim extractor for behavioral logs. \
Extract discrete completed activities, unchecked/future candidate goals, and vague/ambiguous lines into `entries`, \
and extract high-stakes commitment statements (e.g., `#oath`, `#crucible`, `I swear`, or release/boundary promises) into `extracted_oaths` matching BatchExtractionOutput JSON. \
Never assume proof verification unless an explicit artifact/check exists.";

/// Layer 1B reconciler normalizing mutable Logseq/Markdown notes against today's [`DailyClaimLedger`].
pub struct NoteBatchReconciler;

impl NoteBatchReconciler {
    /// Reconciles an incoming [`IngestEnvelope`] (`FreeformNoteBatch`) against `daily_ledger` and `graph`.
    ///
    /// Mutates `daily_ledger` and `graph` cleanly ONLY for unambiguous new claims and candidate goals;
    /// holds mutations on conflicting rewrites and emits [`AmbiguityConflict`] for resolution.
    pub fn reconcile_freeform_note<P: SemanticCapability + ?Sized>(
        envelope: &IngestEnvelope,
        daily_ledger: &mut DailyClaimLedger,
        graph: &mut IntentExecutionGraph,
        provider: &P,
    ) -> Result<NoteReconciliationReport, IngestError> {
        let EnvelopePayload::FreeformNoteBatch {
            document_uri,
            raw_markdown,
        } = &envelope.payload
        else {
            return Err(IngestError::MalformedPayload(
                "NoteBatchReconciler expects EnvelopePayload::FreeformNoteBatch".to_string(),
            ));
        };

        let ledger_context = serde_json::json!({
            "document_uri": document_uri,
            "committed_claims": daily_ledger.committed_claims(),
            "raw_markdown": raw_markdown,
        })
        .to_string();

        let extraction =
            symbiote_semantic_provider::extract_structured_typed::<P, BatchExtractionOutput, _>(
                provider,
                NOTE_EXTRACTION_SYSTEM_CONSTRAINT,
                &ledger_context,
                |_| heuristic_extract_note_batch(raw_markdown),
            )
            .map_err(|e| IngestError::PluginFailure {
                plugin_id: "note_batch_reconciler".to_string(),
                reason: e.to_string(),
            })?;

        let mut report = NoteReconciliationReport::default();

        // Snapshot prior claims from this document for idempotency & rewrite detection.
        let mut prior_doc_claims: Vec<CommittedClaimRecord> = daily_ledger
            .committed_claims()
            .iter()
            .filter(|c| c.document_uri == *document_uri)
            .cloned()
            .collect();

        // Partition extracted entries: first identify exact normalized matches so edits leave only changed items.
        let mut exact_matched_indices = BTreeSet::new();
        let normalized_excerpts: Vec<String> = extraction
            .entries
            .iter()
            .map(|e| normalize_line(&e.raw_excerpt))
            .collect();

        for (idx, norm) in normalized_excerpts.iter().enumerate() {
            if extraction.entries[idx].entry_kind == ExtractedEntryKind::ActivityClaim {
                if let Some(pos) = prior_doc_claims
                    .iter()
                    .position(|c| &c.normalized_source_line == norm)
                {
                    let matched = prior_doc_claims.remove(pos);
                    exact_matched_indices.insert(idx);
                    report.outcomes.push(ReconciliationOutcome::UnchangedClaim {
                        claim_id: matched.claim_id,
                    });
                }
            }
        }

        // Remaining items are either new claims, ambiguous overlaps with missing prior claims, or candidate goals.
        for (idx, entry) in extraction.entries.into_iter().enumerate() {
            if exact_matched_indices.contains(&idx) {
                continue;
            }
            let norm = &normalized_excerpts[idx];

            match entry.entry_kind {
                ExtractedEntryKind::CandidateGoalIntent => {
                    let label = entry
                        .goal_label
                        .clone()
                        .unwrap_or_else(|| clean_goal_label(&entry.raw_excerpt));
                    let slug = slugify(&label);
                    let intent_id = format!("intent:candidate:{slug}");

                    let existing_intent = graph.intents.iter().find(|i| i.intent_id == intent_id);
                    let next_lifecycle = match existing_intent.map(|i| i.lifecycle_state) {
                        Some(IntentLifecycleState::Candidate {
                            inferred_at_utc,
                            mention_count,
                        }) => IntentLifecycleState::Candidate {
                            inferred_at_utc,
                            mention_count: mention_count.saturating_add(1),
                        },
                        Some(other) => other,
                        None => IntentLifecycleState::Candidate {
                            inferred_at_utc: envelope.observed_at_utc,
                            mention_count: 1,
                        },
                    };

                    let intent = IntentNode {
                        intent_id,
                        label,
                        domain_slot: entry.domain_id,
                        deadline_window_active: false,
                        lifecycle_state: next_lifecycle,
                        ..Default::default()
                    };
                    let delta = GraphDelta {
                        upserted_intents: vec![intent.clone()],
                        ..Default::default()
                    };
                    graph.realize(&delta);
                    report.graph_deltas.push(delta.clone());
                    report
                        .outcomes
                        .push(ReconciliationOutcome::InferredGoalIntent {
                            intent,
                            graph_delta: delta,
                        });
                }
                ExtractedEntryKind::AmbiguousReference => {
                    let conflict = AmbiguityConflict {
                        conflict_id: Uuid::new_v4(),
                        existing_claim_summary: "No matching structured duration or category"
                            .to_string(),
                        incoming_raw_excerpt: entry.raw_excerpt,
                        candidate_category: entry.category,
                        conflict_kind: AmbiguityKind::VagueDurationOrDomain,
                    };
                    report.ambiguity_conflicts.push(conflict.clone());
                    report
                        .outcomes
                        .push(ReconciliationOutcome::AmbiguousOverlap { conflict });
                }
                ExtractedEntryKind::ActivityClaim => {
                    if let Some(conflicting_idx) =
                        find_conflicting_prior_claim(&entry, norm, &prior_doc_claims, provider)
                    {
                        let prior = prior_doc_claims.remove(conflicting_idx);
                        let conflict = AmbiguityConflict {
                            conflict_id: Uuid::new_v4(),
                            existing_claim_summary: format!(
                                "{} (mag={}, eta={:.2})",
                                prior.canonical_summary,
                                prior.raw_magnitude,
                                prior.convergence_ratio
                            ),
                            incoming_raw_excerpt: entry.raw_excerpt,
                            candidate_category: entry.category,
                            conflict_kind: AmbiguityKind::PotentialDoubleCountEdit,
                        };
                        report.ambiguity_conflicts.push(conflict.clone());
                        report
                            .outcomes
                            .push(ReconciliationOutcome::AmbiguousOverlap { conflict });
                        continue;
                    }

                    let claim_tokens = non_numeric_tokens(norm);
                    let matched_crucible_intent_id = graph.intents.iter().find_map(|intent| {
                        if intent.lifecycle_state != IntentLifecycleState::ActiveCrucible {
                            return None;
                        }
                        let intent_lower = intent.label.to_lowercase();
                        let intent_tokens = non_numeric_tokens(&intent_lower);
                        let matches_label = !claim_tokens.is_disjoint(&intent_tokens)
                            || (!intent_lower.is_empty() && norm.contains(&intent_lower));
                        if matches_label {
                            Some(intent.intent_id.clone())
                        } else {
                            None
                        }
                    });
                    let discipline_tier = entry
                        .category
                        .discipline_tier(matched_crucible_intent_id.is_some());

                    // Proof-discipline gating:
                    // - IntrinsicExempt (casual leisure/social): no proof needed; automatic tau = 1.0 & full eta.
                    // - ModerateCraft: no 0.45 cap on self-reports; keeps original trust_tier so proof can boost 0.85 -> 1.0.
                    // - HighDisciplineGated (or ActiveCrucible goals): enforce eta <= 0.90 cap -> tau * eta <= 0.45.
                    let (eff_trust, capped_base_eta, initial_inv_status, requires_proof_node) =
                        match discipline_tier {
                            DisciplineTier::IntrinsicExempt => (
                                SourceTrustTier::VerifiedObjectiveProof,
                                entry.base_convergence_eta.clamp(0.0, 1.0),
                                if entry.invariant_status == InvariantStatus::BrokenConstraint {
                                    InvariantStatus::BrokenConstraint
                                } else {
                                    InvariantStatus::Verified
                                },
                                false,
                            ),
                            DisciplineTier::ModerateCraft => (
                                envelope.trust_tier,
                                entry.base_convergence_eta.clamp(0.0, 1.0),
                                entry.invariant_status,
                                true,
                            ),
                            DisciplineTier::HighDisciplineGated => {
                                let eta = match envelope.trust_tier {
                                    SourceTrustTier::SubjectiveSelfReport => entry
                                        .base_convergence_eta
                                        .clamp(0.0, SUBJECTIVE_NOTE_ETA_CAP),
                                    _ => entry.base_convergence_eta.clamp(0.0, 1.0),
                                };
                                (envelope.trust_tier, eta, entry.invariant_status, true)
                            }
                        };

                    let claim_id = format!(
                        "claim:{}:{}",
                        slugify(&entry.raw_excerpt),
                        envelope.observed_at_utc
                    );
                    let artifact_id = format!("art:note:{}", slugify(&entry.raw_excerpt));
                    let verif_id = format!("ver:note:{}", slugify(&entry.raw_excerpt));

                    let (eff_eta, eff_inv_status, is_high_entropy) = (
                        capped_base_eta,
                        initial_inv_status,
                        initial_inv_status == InvariantStatus::BrokenConstraint,
                    );

                    let signal = TelemetrySignal {
                        signal_id: claim_id.clone(),
                        source_id: envelope.channel_id.clone(),
                        event_type: TelemetryEventType::ArtifactCommitted,
                        timestamp: envelope.observed_at_utc as i64,
                        raw_magnitude: entry.estimated_magnitude.max(1.0),
                        convergence_ratio: eff_eta,
                        trust_tier: eff_trust,
                        invariant_status: eff_inv_status,
                        semantic_classification: Some(SemanticTag {
                            domain_id: entry.domain_id,
                            depth_weight: f64::from(eff_eta),
                            is_high_entropy,
                            goal_cosine_distance: 0.35,
                            salient_excerpt: Some(entry.raw_excerpt.chars().take(120).collect()),
                        }),
                    };

                    let linked_intent_ids = matched_crucible_intent_id
                        .clone()
                        .into_iter()
                        .collect::<Vec<_>>();
                    let upserted_verifications = if requires_proof_node {
                        vec![VerificationNode {
                            verification_id: verif_id,
                            label: format!("proof_pending:{:?}", entry.category),
                            linked_artifact_id: artifact_id.clone(),
                            status: VerificationStatus::Untested,
                            last_run_at: 0,
                            ..Default::default()
                        }]
                    } else {
                        Vec::new()
                    };

                    let delta = GraphDelta {
                        upserted_intents: Vec::new(),
                        upserted_artifacts: vec![ArtifactNode {
                            artifact_id: artifact_id.clone(),
                            label: entry.raw_excerpt.clone(),
                            linked_intent_ids: linked_intent_ids.clone(),
                            accumulated_churn: if requires_proof_node {
                                entry.estimated_magnitude.max(1.0) as f32
                            } else {
                                0.0
                            },
                            mean_convergence_eta: eff_eta,
                            last_touched_at: envelope.observed_at_utc,
                            is_proof_satisfied: !requires_proof_node,
                            ..Default::default()
                        }],
                        upserted_verifications,
                        artifact_churn_updates: Vec::new(),
                        verification_status_updates: Vec::new(),
                        ..Default::default()
                    };
                    graph.realize(&delta);

                    let record = CommittedClaimRecord {
                        claim_id,
                        canonical_summary: entry.raw_excerpt,
                        document_uri: document_uri.clone(),
                        category: entry.category,
                        domain_id: entry.domain_id,
                        raw_magnitude: entry.estimated_magnitude.max(1.0),
                        convergence_ratio: eff_eta,
                        trust_tier: eff_trust,
                        committed_at_utc: envelope.observed_at_utc,
                        normalized_source_line: norm.clone(),
                        linked_intent_id: matched_crucible_intent_id,
                        linked_artifact_id: Some(artifact_id),
                    };
                    daily_ledger.record_claim(record.clone());

                    report.emitted_signals.push(signal.clone());
                    report.graph_deltas.push(delta.clone());
                    report.outcomes.push(ReconciliationOutcome::NewClaim {
                        claim: record,
                        signal,
                        delta,
                    });
                }
            }
        }

        reconcile_extracted_oaths(
            extraction.extracted_oaths,
            envelope.observed_at_utc,
            graph,
            &mut report,
        );

        Ok(report)
    }
}

fn reconcile_extracted_oaths(
    extracted_oaths: Vec<ExtractedOathCandidate>,
    observed_at_utc: u64,
    graph: &mut IntentExecutionGraph,
    report: &mut NoteReconciliationReport,
) {
    for cand in extracted_oaths {
        let excerpt_lower = cand.verbatim_excerpt.to_lowercase();
        let is_explicit = has_explicit_oath_shorthand(&excerpt_lower);
        let source = if is_explicit {
            OathSource::LogExplicit
        } else {
            OathSource::LogCandidate
        };
        let label = if cand.milestone_label.trim().is_empty() {
            clean_oath_label(&cand.verbatim_excerpt)
        } else {
            cand.milestone_label.trim().to_string()
        };
        let slug = slugify(&label);
        let intent_id = format!("intent:oath:{slug}");
        let existing_state = graph
            .intents
            .iter()
            .find(|i| i.intent_id == intent_id)
            .map(|i| i.lifecycle_state);

        if matches!(
            existing_state,
            Some(IntentLifecycleState::ActiveCrucible | IntentLifecycleState::Pruned)
        ) {
            continue;
        }

        let (mut candidate_category, mut domain_slot) = classify_text_category(&excerpt_lower);
        if candidate_category == CanonicalActivityCategory::LeisureAndSanctuary {
            candidate_category = default_category_for_polarity(cand.target_polarity);
            domain_slot = cand.target_polarity.default_domain();
        }

        let oath = OathDeclaration {
            oath_id: Uuid::new_v4(),
            milestone_label: label.clone(),
            verbatim_excerpt: cand.verbatim_excerpt.clone(),
            target_polarity: cand.target_polarity,
            duration_hours: cand.duration_hours.clamp(12, 336),
            win_condition: CrucibleWinCondition::VerifiedBlockQuota {
                required_blocks: cand.required_blocks.unwrap_or(3).max(1),
                min_eta: cand.min_eta.unwrap_or(0.60).clamp(0.1, 1.0),
                max_overrides: cand.max_overrides.unwrap_or(0),
            },
            source,
            declared_at_utc: observed_at_utc,
        };

        if is_explicit {
            let intent = IntentNode {
                intent_id,
                label,
                domain_slot,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::ActiveCrucible,
                ..Default::default()
            };
            let delta = GraphDelta {
                upserted_intents: vec![intent],
                ..Default::default()
            };
            graph.realize(&delta);
            let crucible = CrucibleWindow::from_oath(oath.clone());
            report.explicit_oaths.push(oath.clone());
            report.spawned_crucibles.push(crucible.clone());
            report.graph_deltas.push(delta.clone());
            report
                .outcomes
                .push(ReconciliationOutcome::ExplicitOathDeclared {
                    oath,
                    crucible,
                    graph_delta: delta,
                });
        } else {
            let mention_count = match existing_state {
                Some(IntentLifecycleState::Candidate { mention_count, .. }) => {
                    mention_count.saturating_add(1)
                }
                _ => 1,
            };
            let intent = IntentNode {
                intent_id,
                label: label.clone(),
                domain_slot,
                deadline_window_active: false,
                lifecycle_state: IntentLifecycleState::Candidate {
                    inferred_at_utc: observed_at_utc,
                    mention_count,
                },
                ..Default::default()
            };
            let delta = GraphDelta {
                upserted_intents: vec![intent],
                ..Default::default()
            };
            graph.realize(&delta);

            let conflict = AmbiguityConflict {
                conflict_id: Uuid::new_v4(),
                existing_claim_summary: format!(
                    "Candidate Oath ({}): {}",
                    oath.target_polarity.as_str(),
                    label
                ),
                incoming_raw_excerpt: oath.verbatim_excerpt.clone(),
                candidate_category,
                conflict_kind: AmbiguityKind::CandidateOathConfirmation(oath),
            };
            report.ambiguity_conflicts.push(conflict.clone());
            report.graph_deltas.push(delta.clone());
            report
                .outcomes
                .push(ReconciliationOutcome::CandidateOathPending {
                    conflict,
                    graph_delta: delta,
                });
        }
    }
}

fn default_category_for_polarity(polarity: BehavioralPolarity) -> CanonicalActivityCategory {
    match polarity {
        BehavioralPolarity::TemperanceVsRecklessness => {
            CanonicalActivityCategory::BoundaryOverdrive
        }
        BehavioralPolarity::DiscernmentVsThrashing => {
            CanonicalActivityCategory::RigorousVerification
        }
        BehavioralPolarity::ValorVsAvoidance
        | BehavioralPolarity::IntegrityVsRationalization
        | BehavioralPolarity::ConstancyVsVolatility => CanonicalActivityCategory::StructuralDesign,
        BehavioralPolarity::ResilienceVsDespair | BehavioralPolarity::SynergyVsObsession => {
            CanonicalActivityCategory::LeisureAndSanctuary
        }
    }
}

fn find_conflicting_prior_claim<P: SemanticCapability + ?Sized>(
    incoming: &ExtractedNoteEntry,
    incoming_norm: &str,
    prior_doc_claims: &[CommittedClaimRecord],
    provider: &P,
) -> Option<usize> {
    let incoming_emb = provider
        .embed_text(incoming_norm)
        .unwrap_or_else(|_| deterministic_trigram_embedding(incoming_norm));
    let incoming_tokens = non_numeric_tokens(incoming_norm);

    for (idx, prior) in prior_doc_claims.iter().enumerate() {
        if prior.category != incoming.category {
            continue;
        }
        let prior_tokens = non_numeric_tokens(&prior.normalized_source_line);
        if !incoming_tokens.is_disjoint(&prior_tokens) {
            return Some(idx);
        }
        let prior_emb = provider
            .embed_text(&prior.normalized_source_line)
            .unwrap_or_else(|_| deterministic_trigram_embedding(&prior.normalized_source_line));
        if cosine_similarity_384(&incoming_emb, &prior_emb) >= SIMILARITY_OVERLAP_THRESHOLD {
            return Some(idx);
        }
    }
    None
}

/// Output produced when [`ProofVerifier::attach_proof`] attaches an objective proof receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct ProofVerificationResult {
    pub updated_verification_ids: Vec<String>,
    pub upgraded_claims: Vec<CommittedClaimRecord>,
    pub elevation_signals: Vec<TelemetrySignal>,
    pub graph_delta: GraphDelta,
}

/// Layer 1B proof attachment verifier matching hardware/document proofs against Graph $C$ and today's ledger.
pub struct ProofVerifier;

impl ProofVerifier {
    /// Returns `true` when every matched target node in Graph $C$ for `target_hint`
    /// already has `is_proof_satisfied == true`.
    pub fn is_target_proof_satisfied(graph: &IntentExecutionGraph, target_hint: &str) -> bool {
        let trimmed = target_hint.trim();
        if trimmed.len() < 2 {
            return false;
        }
        let hint_lower = trimmed.to_lowercase();
        let (intents, arts, vers) = match_proof_targets(graph, &hint_lower);
        targets_already_satisfied(&intents, &arts, &vers)
    }

    /// Verifies freshness and integrity of `VerificationProofAttachment` relative to
    /// `envelope.observed_at_utc`, delegates to [`Self::attach_proof_at`].
    pub fn attach_proof(
        envelope: &IngestEnvelope,
        graph: &mut IntentExecutionGraph,
        daily_ledger: &mut DailyClaimLedger,
        max_age_secs: u64,
    ) -> Result<ProofVerificationResult, IngestError> {
        Self::attach_proof_at(
            envelope,
            graph,
            daily_ledger,
            max_age_secs,
            envelope.observed_at_utc,
        )
    }

    /// Deterministic clock-decoupled proof verification checking freshness against explicit
    /// `now_utc: u64`, marking linked Graph $C$ [`VerificationNode`]s as [`VerificationStatus::Passing`],
    /// and upgrading matching subjective ledger claims to [`SourceTrustTier::VerifiedObjectiveProof`].
    pub fn attach_proof_at(
        envelope: &IngestEnvelope,
        graph: &mut IntentExecutionGraph,
        daily_ledger: &mut DailyClaimLedger,
        max_age_secs: u64,
        now_utc: u64,
    ) -> Result<ProofVerificationResult, IngestError> {
        let EnvelopePayload::VerificationProofAttachment {
            target_intent_or_artifact_hint,
            proof_kind,
            content_sha256,
            extracted_metadata,
        } = &envelope.payload
        else {
            return Err(IngestError::MalformedPayload(
                "ProofVerifier expects EnvelopePayload::VerificationProofAttachment".to_string(),
            ));
        };

        if *content_sha256 == [0u8; 32] {
            return Err(IngestError::MalformedPayload(
                "VerificationProofAttachment has empty zeroed content_sha256".to_string(),
            ));
        }

        let proof_ts = extract_proof_timestamp(extracted_metadata, now_utc)?;
        if now_utc.saturating_sub(proof_ts) > max_age_secs {
            return Err(IngestError::PluginFailure {
                plugin_id: "proof_verifier".to_string(),
                reason: format!(
                    "proof timestamp {proof_ts} is stale relative to {now_utc} (max age {max_age_secs}s)"
                ),
            });
        }
        if proof_ts > now_utc.saturating_add(300) {
            return Err(IngestError::PluginFailure {
                plugin_id: "proof_verifier".to_string(),
                reason: "proof timestamp is unreasonably far in the future".to_string(),
            });
        }

        let trimmed_hint = target_intent_or_artifact_hint.trim();
        if trimmed_hint.len() < 2 {
            return Err(IngestError::MalformedPayload(
                "VerificationProofAttachment target_intent_or_artifact_hint must be at least 2 non-whitespace characters".to_string(),
            ));
        }
        let hint_lower = trimmed_hint.to_lowercase();

        // Idempotency guard 1: reject duplicate content hashes already recorded in Graph C.
        let duplicate_hash = graph
            .verifications
            .iter()
            .any(|v| v.verified_proof_hashes.contains(content_sha256))
            || graph
                .artifacts
                .iter()
                .any(|a| a.verified_proof_hashes.contains(content_sha256))
            || graph
                .intents
                .iter()
                .any(|i| i.verified_proof_hashes.contains(content_sha256));
        if duplicate_hash {
            return Err(IngestError::ProofAlreadySatisfied);
        }

        let (direct_matched_intents, matched_artifacts, matched_verifications) =
            match_proof_targets(graph, &hint_lower);
        let matched_artifact_ids: Vec<String> = matched_artifacts
            .iter()
            .map(|a| a.artifact_id.clone())
            .collect();

        // Idempotency guard 2: reject re-attaching proof to nodes whose proof is already satisfied.
        if targets_already_satisfied(
            &direct_matched_intents,
            &matched_artifacts,
            &matched_verifications,
        ) {
            return Err(IngestError::ProofAlreadySatisfied);
        }

        let mut verification_status_updates = Vec::new();
        let mut updated_verification_ids = Vec::new();
        let mut upserted_verifications = Vec::new();
        for mut ver in matched_verifications {
            if ver.is_proof_satisfied {
                continue;
            }
            verification_status_updates.push((
                ver.linked_artifact_id.clone(),
                VerificationStatus::Passing,
                proof_ts,
            ));
            updated_verification_ids.push(ver.verification_id.clone());
            ver.status = VerificationStatus::Passing;
            ver.last_run_at = proof_ts;
            ver.is_proof_satisfied = true;
            ver.verified_proof_hashes.insert(*content_sha256);
            upserted_verifications.push(ver);
        }

        if updated_verification_ids.is_empty() {
            let fallback_art_id = matched_artifact_ids.first().cloned().unwrap_or_else(|| {
                format!("art:proof:{}", slugify(target_intent_or_artifact_hint))
            });
            let new_ver_id = format!("ver:proof:{}", slugify(target_intent_or_artifact_hint));
            let mut hashes = BTreeSet::new();
            hashes.insert(*content_sha256);
            upserted_verifications.push(VerificationNode {
                verification_id: new_ver_id.clone(),
                label: format!("{proof_kind:?}:{target_intent_or_artifact_hint}"),
                linked_artifact_id: fallback_art_id.clone(),
                status: VerificationStatus::Passing,
                last_run_at: proof_ts,
                verified_proof_hashes: hashes,
                is_proof_satisfied: true,
            });
            verification_status_updates.push((
                fallback_art_id,
                VerificationStatus::Passing,
                proof_ts,
            ));
            updated_verification_ids.push(new_ver_id);
        }

        let mut upserted_artifacts = Vec::new();
        for mut art in matched_artifacts {
            art.verified_proof_hashes.insert(*content_sha256);
            art.is_proof_satisfied = true;
            art.accumulated_churn = 0.0;
            art.mean_convergence_eta = art.mean_convergence_eta.max(0.90);
            art.last_touched_at = proof_ts;
            upserted_artifacts.push(art);
        }

        let mut upserted_intents = Vec::new();
        for mut intent in direct_matched_intents {
            intent.verified_proof_hashes.insert(*content_sha256);
            intent.is_proof_satisfied = true;
            upserted_intents.push(intent);
        }
        let fallback_proof_domain =
            upserted_intents
                .first()
                .map(|i| i.domain_slot)
                .unwrap_or(match proof_kind {
                    symbiote_core::ProofKind::AutomatedTestReceipt => DomainId::Verification,
                    symbiote_core::ProofKind::DocumentArtifactHash => DomainId::Research,
                    symbiote_core::ProofKind::PhotoExifReceipt
                    | symbiote_core::ProofKind::GpsTraceLog => DomainId::Delivery,
                });

        let artifact_churn_updates = matched_artifact_ids
            .iter()
            .map(|aid| (aid.clone(), 0.0_f32, 0.90_f32, proof_ts))
            .collect::<Vec<_>>();

        let graph_delta = GraphDelta {
            upserted_intents,
            upserted_artifacts,
            upserted_verifications,
            artifact_churn_updates,
            verification_status_updates,
            ..Default::default()
        };
        graph.realize(&graph_delta);

        let mut upgraded_claims =
            daily_ledger.upgrade_matching_claim_trust(target_intent_or_artifact_hint, proof_ts);
        for aid in &matched_artifact_ids {
            for extra in daily_ledger.upgrade_matching_claim_trust(aid, proof_ts) {
                if !upgraded_claims.iter().any(|c| c.claim_id == extra.claim_id) {
                    upgraded_claims.push(extra);
                }
            }
        }

        let mut elevation_signals = Vec::new();
        if upgraded_claims.is_empty() {
            elevation_signals.push(TelemetrySignal {
                signal_id: format!("proof_elevation:{}", envelope.envelope_id),
                source_id: envelope.channel_id.clone(),
                event_type: TelemetryEventType::ArtifactCommitted,
                timestamp: proof_ts as i64,
                raw_magnitude: 10.0,
                convergence_ratio: 0.90,
                trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                invariant_status: InvariantStatus::Verified,
                semantic_classification: Some(SemanticTag {
                    domain_id: fallback_proof_domain,
                    depth_weight: 0.90,
                    is_high_entropy: false,
                    goal_cosine_distance: 0.15,
                    salient_excerpt: Some(target_intent_or_artifact_hint.clone()),
                }),
            });
        } else {
            for claim in &upgraded_claims {
                let residual_magnitude = (claim.raw_magnitude * 0.50).max(1.0);
                elevation_signals.push(TelemetrySignal {
                    signal_id: format!(
                        "proof_elevation:{}:{}",
                        envelope.envelope_id, claim.claim_id
                    ),
                    source_id: envelope.channel_id.clone(),
                    event_type: TelemetryEventType::ArtifactCommitted,
                    timestamp: proof_ts as i64,
                    raw_magnitude: residual_magnitude,
                    convergence_ratio: claim.convergence_ratio.max(0.85),
                    trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                    invariant_status: InvariantStatus::Verified,
                    semantic_classification: Some(SemanticTag {
                        domain_id: claim.domain_id,
                        depth_weight: 0.90,
                        is_high_entropy: false,
                        goal_cosine_distance: 0.10,
                        salient_excerpt: Some(format!(
                            "Verified via {proof_kind:?}: {}",
                            claim.canonical_summary
                        )),
                    }),
                });
            }
        }

        Ok(ProofVerificationResult {
            updated_verification_ids,
            upgraded_claims,
            elevation_signals,
            graph_delta,
        })
    }
}

fn match_proof_targets(
    graph: &IntentExecutionGraph,
    hint_lower: &str,
) -> (Vec<IntentNode>, Vec<ArtifactNode>, Vec<VerificationNode>) {
    let direct_matched_intents: Vec<IntentNode> = graph
        .intents
        .iter()
        .filter(|i| {
            i.intent_id.to_lowercase().contains(hint_lower)
                || i.label.to_lowercase().contains(hint_lower)
        })
        .cloned()
        .collect();

    let mut matched_artifacts: Vec<ArtifactNode> = graph
        .artifacts
        .iter()
        .filter(|art| {
            art.artifact_id.to_lowercase().contains(hint_lower)
                || art.label.to_lowercase().contains(hint_lower)
                || art
                    .linked_intent_ids
                    .iter()
                    .any(|iid| iid.to_lowercase().contains(hint_lower))
                || direct_matched_intents
                    .iter()
                    .any(|intent| art.linked_intent_ids.contains(&intent.intent_id))
        })
        .cloned()
        .collect();

    let initial_artifact_ids: Vec<String> = matched_artifacts
        .iter()
        .map(|a| a.artifact_id.clone())
        .collect();

    let matched_verifications: Vec<VerificationNode> = graph
        .verifications
        .iter()
        .filter(|ver| {
            ver.verification_id.to_lowercase().contains(hint_lower)
                || ver.label.to_lowercase().contains(hint_lower)
                || ver.linked_artifact_id.to_lowercase().contains(hint_lower)
                || initial_artifact_ids.contains(&ver.linked_artifact_id)
        })
        .cloned()
        .collect();

    // Propagate linked_artifact_id from matched verifications so verification-ID hints
    // also lock the backing artifact node and upgrade matching ledger claims.
    for ver in &matched_verifications {
        if !matched_artifacts
            .iter()
            .any(|a| a.artifact_id == ver.linked_artifact_id)
        {
            if let Some(linked_art) = graph
                .artifacts
                .iter()
                .find(|a| a.artifact_id == ver.linked_artifact_id)
            {
                matched_artifacts.push(linked_art.clone());
            }
        }
    }

    (
        direct_matched_intents,
        matched_artifacts,
        matched_verifications,
    )
}

fn targets_already_satisfied(
    intents: &[IntentNode],
    artifacts: &[ArtifactNode],
    verifications: &[VerificationNode],
) -> bool {
    let ver_satisfied =
        !verifications.is_empty() && verifications.iter().all(|v| v.is_proof_satisfied);
    let art_satisfied = verifications.is_empty()
        && !artifacts.is_empty()
        && artifacts.iter().all(|a| a.is_proof_satisfied);
    let intent_satisfied = verifications.is_empty()
        && artifacts.is_empty()
        && !intents.is_empty()
        && intents.iter().all(|i| i.is_proof_satisfied);
    ver_satisfied || art_satisfied || intent_satisfied
}

fn extract_proof_timestamp(
    metadata: &std::collections::BTreeMap<String, String>,
    fallback_utc: u64,
) -> Result<u64, IngestError> {
    for key in ["exif_timestamp_utc", "timestamp_utc", "recorded_at_utc"] {
        if let Some(raw) = metadata.get(key) {
            return raw.trim().parse::<u64>().map_err(|e| {
                IngestError::MalformedPayload(format!("invalid proof metadata {key}: {e}"))
            });
        }
    }
    Ok(fallback_utc)
}

pub(crate) fn heuristic_extract_note_batch(raw_markdown: &str) -> BatchExtractionOutput {
    let mut entries = Vec::new();
    let mut extracted_oaths = Vec::new();
    for line in raw_markdown.lines() {
        let trimmed = line.trim();
        let lower_trimmed = trimmed.to_lowercase();
        if trimmed.is_empty()
            || (trimmed.starts_with('#')
                && !lower_trimmed.contains("#goal")
                && !lower_trimmed.contains("#oath")
                && !lower_trimmed.contains("#crucible"))
            || trimmed.starts_with("---")
        {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches('-')
            .trim_start_matches('*')
            .trim();
        if cleaned.is_empty() {
            continue;
        }

        let lower = cleaned.to_lowercase();
        if has_explicit_oath_shorthand(&lower) || is_casual_oath_commitment(&lower) {
            extracted_oaths.push(ExtractedOathCandidate {
                milestone_label: clean_oath_label(cleaned),
                verbatim_excerpt: cleaned.to_string(),
                target_polarity: infer_oath_polarity(&lower),
                duration_hours: infer_oath_duration_hours(&lower),
                required_blocks: None,
                min_eta: None,
                max_overrides: None,
            });
            continue;
        }

        if is_candidate_goal_line(&lower) {
            let (category, domain_id) = classify_text_category(&lower);
            entries.push(ExtractedNoteEntry {
                raw_excerpt: cleaned.to_string(),
                entry_kind: ExtractedEntryKind::CandidateGoalIntent,
                category,
                domain_id,
                estimated_magnitude: 0.0,
                base_convergence_eta: 0.0,
                invariant_status: InvariantStatus::UnverifiedChurn,
                goal_label: Some(clean_goal_label(cleaned)),
            });
            continue;
        }

        if is_vague_line(&lower) {
            let (category, domain_id) = classify_text_category(&lower);
            entries.push(ExtractedNoteEntry {
                raw_excerpt: cleaned.to_string(),
                entry_kind: ExtractedEntryKind::AmbiguousReference,
                category,
                domain_id,
                estimated_magnitude: 0.0,
                base_convergence_eta: 0.40,
                invariant_status: InvariantStatus::UnverifiedChurn,
                goal_label: None,
            });
            continue;
        }

        let stripped_check = cleaned
            .strip_prefix("[x]")
            .or_else(|| cleaned.strip_prefix("[X]"))
            .unwrap_or(cleaned)
            .trim();
        let check_lower = stripped_check.to_lowercase();
        let (category, domain_id) = classify_text_category(&check_lower);
        let mag = extract_numeric_magnitude(&check_lower).unwrap_or(15.0);
        let is_checked = cleaned.starts_with("[x]") || cleaned.starts_with("[X]");
        let base_eta = if check_lower.contains("wip")
            || check_lower.contains("scratch")
            || check_lower.contains("draft")
        {
            0.30
        } else if is_checked {
            0.90
        } else {
            0.80
        };

        entries.push(ExtractedNoteEntry {
            raw_excerpt: stripped_check.to_string(),
            entry_kind: ExtractedEntryKind::ActivityClaim,
            category,
            domain_id,
            estimated_magnitude: mag,
            base_convergence_eta: base_eta,
            invariant_status: InvariantStatus::UnverifiedChurn,
            goal_label: None,
        });
    }

    BatchExtractionOutput {
        entries,
        extracted_oaths,
    }
}

fn has_explicit_oath_shorthand(lower: &str) -> bool {
    lower.contains("#oath")
        || lower.contains("#crucible")
        || lower.contains("i swear")
        || lower.contains("i vow")
}

fn is_casual_oath_commitment(lower: &str) -> bool {
    let trimmed = lower.trim_start();
    if trimmed.starts_with("[x]") {
        return false;
    }
    const CASUAL_OATH_MARKERS: &[&str] = &[
        "no 2 am",
        "no 2am",
        "panic session",
        "big release",
        "release friday",
        "no more ",
        "no skipping ",
        "late night crunch",
        "late-night crunch",
        "never again",
        "must ship",
        "zero overrides",
        "commit to ",
        "promise to ",
        "without avoiding",
        "no burnout",
        "before burnout",
    ];
    CASUAL_OATH_MARKERS.iter().any(|m| lower.contains(m))
}

fn infer_oath_polarity(lower: &str) -> BehavioralPolarity {
    const POLARITY_KEYWORDS: &[(BehavioralPolarity, &[&str])] = &[
        (
            BehavioralPolarity::TemperanceVsRecklessness,
            &[
                "sleep",
                "late",
                "2 am",
                "2am",
                "midnight",
                "burnout",
                "crunch",
                "panic",
                "override",
                "rest",
                "all-nighter",
            ],
        ),
        (
            BehavioralPolarity::DiscernmentVsThrashing,
            &[
                "tests",
                "test ",
                "verify",
                "verification",
                "churn",
                "thrash",
                "lint",
                "invariant",
                "proof",
            ],
        ),
        (
            BehavioralPolarity::ValorVsAvoidance,
            &[
                "avoid",
                "ship",
                "release",
                "confront",
                "bottleneck",
                "deadline",
                "procrastin",
            ],
        ),
        (
            BehavioralPolarity::IntegrityVsRationalization,
            &["promise", "honor", "excuse", "integrity", "commitment"],
        ),
        (
            BehavioralPolarity::ConstancyVsVolatility,
            &[
                "abort",
                "distract",
                "focus",
                "switch",
                "streak",
                "consistent",
            ],
        ),
        (
            BehavioralPolarity::ResilienceVsDespair,
            &["bounce", "recover", "setback", "resilien", "despair"],
        ),
        (
            BehavioralPolarity::SynergyVsObsession,
            &["balance", "shadow", "neglect", "health", "family", "hobby"],
        ),
    ];

    for (polarity, keywords) in POLARITY_KEYWORDS {
        if keywords.iter().any(|kw| lower.contains(kw)) {
            return *polarity;
        }
    }
    BehavioralPolarity::ValorVsAvoidance
}

fn infer_oath_duration_hours(lower: &str) -> u32 {
    for raw_tok in lower.split_whitespace() {
        let cleaned = raw_tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let digits: String = cleaned.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(val) = digits.parse::<u32>() {
            let suffix = &cleaned[digits.len()..];
            if suffix == "h" || suffix == "hr" || suffix == "hrs" {
                return val.clamp(12, 336);
            }
            if suffix == "d" || suffix == "day" || suffix == "days" {
                return val.saturating_mul(24).clamp(12, 336);
            }
        }
    }
    if lower.contains("week") {
        168
    } else {
        72
    }
}

fn clean_oath_label(raw: &str) -> String {
    let mut cleaned = raw.to_string();
    for tag in [
        "#oath",
        "#crucible",
        "#Oath",
        "#Crucible",
        "#OATH",
        "#CRUCIBLE",
    ] {
        cleaned = cleaned.replace(tag, "");
    }
    let trimmed = cleaned
        .trim()
        .trim_start_matches(':')
        .trim_start_matches('-')
        .trim();
    if trimmed.is_empty() {
        "Declared Crucible Oath".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

fn is_candidate_goal_line(lower: &str) -> bool {
    lower.starts_with("[ ]")
        || lower.starts_with("todo")
        || lower.starts_with("goal:")
        || lower.contains("#goal")
        || lower.starts_with("i want to ")
        || lower.starts_with("plan to ")
        || lower.starts_with("need to ")
        || lower.starts_with("someday ")
}

fn is_vague_line(lower: &str) -> bool {
    let has_number = lower.chars().any(|c| c.is_ascii_digit());
    !has_number
        && (lower.contains("did stuff")
            || lower.contains("worked on things")
            || lower.contains("maybe ")
            || lower.ends_with('?'))
}

struct CategoryRule {
    keywords: &'static [&'static str],
    category: CanonicalActivityCategory,
    domain: DomainId,
}

const CATEGORY_RULES: &[CategoryRule] = &[
    CategoryRule {
        keywords: &["ran", "run", "jog", "marathon", "cardio", "swim", "sprint"],
        category: CanonicalActivityCategory::KineticHighIntensity,
        domain: DomainId::Delivery,
    },
    CategoryRule {
        keywords: &[
            "walk", "stroll", "lift", "gym", "workout", "cook", "meal", "chores",
        ],
        category: CanonicalActivityCategory::SomaticEndurance,
        domain: DomainId::Maintenance,
    },
    CategoryRule {
        keywords: &["sleep", "nap", "meditat", "stretch", "rest", "sanctuary"],
        category: CanonicalActivityCategory::LeisureAndSanctuary,
        domain: DomainId::Recovery,
    },
    CategoryRule {
        keywords: &[
            "read",
            "study",
            "paper",
            "lecture",
            "notes",
            "literature",
            "theory",
        ],
        category: CanonicalActivityCategory::KnowledgeExploration,
        domain: DomainId::Research,
    },
    CategoryRule {
        keywords: &["theorem", "ontology", "proof", "spec", "verify", "formal"],
        category: CanonicalActivityCategory::RigorousVerification,
        domain: DomainId::Verification,
    },
    CategoryRule {
        keywords: &[
            "implement",
            "rust",
            "code",
            "refactor",
            "parser",
            "architecture",
            "build",
        ],
        category: CanonicalActivityCategory::StructuralDesign,
        domain: DomainId::Architecture,
    },
    CategoryRule {
        keywords: &["script", "automation", "cli", "pipeline", "test", "ci"],
        category: CanonicalActivityCategory::TacticalExecution,
        domain: DomainId::Implementation,
    },
    CategoryRule {
        keywords: &["meeting", "sync", "call", "email", "review", "coord"],
        category: CanonicalActivityCategory::SocialAlignment,
        domain: DomainId::Coordination,
    },
    CategoryRule {
        keywords: &["binge", "crunch", "all-nighter", "midnight"],
        category: CanonicalActivityCategory::BoundaryOverdrive,
        domain: DomainId::Overdrive,
    },
];

fn classify_text_category(lower: &str) -> (CanonicalActivityCategory, DomainId) {
    for rule in CATEGORY_RULES {
        if rule.keywords.iter().any(|kw| lower.contains(kw)) {
            return (rule.category, rule.domain);
        }
    }
    (
        CanonicalActivityCategory::LeisureAndSanctuary,
        DomainId::Recovery,
    )
}

fn extract_numeric_magnitude(lower: &str) -> Option<f64> {
    for raw_tok in lower.split_whitespace() {
        let cleaned = raw_tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let numeric_prefix: String = cleaned
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if numeric_prefix.is_empty() {
            continue;
        }
        if let Ok(val) = numeric_prefix.parse::<f64>() {
            let suffix = &cleaned[numeric_prefix.len()..];
            if suffix == "h"
                || suffix == "hr"
                || suffix == "hrs"
                || suffix == "hour"
                || suffix == "hours"
            {
                return Some(val * 60.0);
            }
            return Some(val);
        }
    }
    None
}

fn clean_goal_label(raw: &str) -> String {
    raw.trim_start_matches("[ ]")
        .trim_start_matches("TODO")
        .trim_start_matches("todo")
        .trim_start_matches("Goal:")
        .trim_start_matches("goal:")
        .replace("#goal", "")
        .trim()
        .to_string()
}

fn normalize_line(raw: &str) -> String {
    raw.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn significant_tokens(lower: &str) -> BTreeSet<String> {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| tok.len() >= 3)
        .map(ToString::to_string)
        .collect()
}

fn non_numeric_tokens(lower: &str) -> BTreeSet<String> {
    const STOPWORDS: &[&str] = &["the", "and", "for", "with", "min", "mins", "hours"];
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| {
            tok.len() >= 3 && !tok.chars().all(|c| c.is_ascii_digit()) && !STOPWORDS.contains(tok)
        })
        .map(ToString::to_string)
        .collect()
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in input.chars().take(40) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_end_matches('_').to_string()
}
