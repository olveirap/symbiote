use symbiote_core::{
    ArtifactNode, DomainId, GraphDelta, IngestEnvelope, IngestError, InstrumentationPlugin,
    IntentExecutionGraph, InvariantStatus, SourceTrustTier, TelemetryEventType, TelemetrySignal,
    VerificationNode, VerificationStatus,
};

use crate::{
    default_ignore_globs, extractors::EnvelopeParts, ArtifactFilter, HeuristicFallback, VectorIndex,
};

/// Reference Domain Instrumentation Plugin for software engineering craft (`mod-01-sensory-ingest`).
/// Translates structural git diffs, AST signature changes, and test runner executions into
/// universal convergence ratio ($\eta$) and Bipartite Intent-Execution Graph ($C$) deltas.
#[derive(Clone, Debug, Default)]
pub struct DevCraftPlugin {
    pub goal_index: VectorIndex,
}

impl DevCraftPlugin {
    pub fn new(goal_keywords: Vec<String>) -> Self {
        Self {
            goal_index: VectorIndex::new(goal_keywords),
        }
    }

    fn compute_eta_and_invariant(body: &str, sanitized_mag: f64) -> (f32, InvariantStatus) {
        let lower = body.to_lowercase();
        let invariant_status = if lower.contains("test result: failed")
            || lower.contains("failed")
            || lower.contains("error[")
            || lower.contains("broken_constraint")
            || lower.contains("panic!")
        {
            InvariantStatus::BrokenConstraint
        } else if lower.contains("test result: ok")
            || lower.contains("passed")
            || lower.contains("verified")
            || lower.contains("check:ok")
        {
            InvariantStatus::Verified
        } else {
            InvariantStatus::UnverifiedChurn
        };

        // Explicit `eta=0.XX` override in structured adapter metadata if present
        if let Some(explicit_eta) = extract_explicit_eta(&lower) {
            return (explicit_eta, invariant_status);
        }

        let structural_markers = [
            "fn ",
            "pub fn ",
            "struct ",
            "enum ",
            "trait ",
            "impl ",
            "def ",
            "class ",
            "interface ",
            "#[test]",
            "assert_eq!",
        ];
        let thrash_markers = [
            "wip",
            "fixup",
            "revert",
            "thrash",
            " rewrite ",
            "todo",
            "hack",
        ];

        let mut structural_hits = 0usize;
        for line in body.lines() {
            let trimmed = line.trim();
            if structural_markers.iter().any(|m| trimmed.contains(m)) {
                structural_hits += 1;
            }
        }
        let thrash_hits = thrash_markers
            .iter()
            .filter(|m| lower.contains(**m))
            .count();

        let base_eta = match invariant_status {
            InvariantStatus::Verified => {
                let bonus = (structural_hits as f32 * 0.06).min(0.20);
                (0.76 + bonus - (thrash_hits as f32 * 0.08)).clamp(0.70, 0.98)
            }
            InvariantStatus::BrokenConstraint => {
                (0.22 - (thrash_hits as f32 * 0.05)).clamp(0.05, 0.34)
            }
            InvariantStatus::UnverifiedChurn => {
                if structural_hits > 0 && thrash_hits == 0 && sanitized_mag <= 60.0 {
                    (0.45 + (structural_hits as f32 * 0.05)).clamp(0.35, 0.68)
                } else {
                    (0.25 - (thrash_hits as f32 * 0.04)).clamp(0.08, 0.34)
                }
            }
        };

        (base_eta, invariant_status)
    }
}

impl InstrumentationPlugin for DevCraftPlugin {
    fn plugin_id(&self) -> &'static str {
        "dev_craft_plugin"
    }

    fn rehydrate(
        &self,
        envelope: &IngestEnvelope,
        current_graph: &IntentExecutionGraph,
    ) -> Result<(TelemetrySignal, GraphDelta), IngestError> {
        let parts = EnvelopeParts::from_envelope(envelope)?;
        if parts.raw_magnitude.is_nan() || parts.raw_magnitude < 0.0 {
            return Err(IngestError::InvalidMagnitude(format!(
                "Invalid raw_magnitude: {}",
                parts.raw_magnitude
            )));
        }

        let ignore_globs = default_ignore_globs();
        let sanitized_mag = ArtifactFilter::sanitize_magnitude(envelope, &ignore_globs);
        let (eta, invariant_status) = Self::compute_eta_and_invariant(&parts.body, sanitized_mag);

        let semantic_tag =
            HeuristicFallback::classify(parts.file_paths.as_deref(), &parts.body, &self.goal_index);

        let signal = TelemetrySignal {
            signal_id: parts.signal_id.clone(),
            source_id: parts.channel_id.clone(),
            event_type: TelemetryEventType::from(parts.event_kind),
            timestamp: parts.observed_at_utc as i64,
            raw_magnitude: sanitized_mag,
            convergence_ratio: eta,
            trust_tier: parts.trust_tier,
            invariant_status,
            semantic_classification: Some(semantic_tag),
        };

        let delta = build_graph_delta_from_parts(
            &parts,
            current_graph,
            sanitized_mag as f32,
            eta,
            invariant_status,
            "test_suite_gate",
        );

        Ok((signal, delta))
    }
}

/// Reference Domain Instrumentation Plugin for scholarship, note-taking, and outliner synthesis (`mod-01`).
/// Computes $\eta$ and `InvariantStatus` from markdown/outliner structural completions vs. rewrite churn.
#[derive(Clone, Debug, Default)]
pub struct GeneralKnowledgePlugin {
    pub goal_index: VectorIndex,
}

/// Alias matching the domain-agnostic specification (`ScholarCraftPlugin`).
pub type ScholarCraftPlugin = GeneralKnowledgePlugin;

impl GeneralKnowledgePlugin {
    pub fn new(goal_keywords: Vec<String>) -> Self {
        Self {
            goal_index: VectorIndex::new(goal_keywords),
        }
    }

    fn compute_eta_and_invariant(body: &str) -> (f32, InvariantStatus) {
        let lower = body.to_lowercase();
        let invariant_status = if lower.contains("recall_failed")
            || lower.contains("broken_constraint")
            || lower.contains("contradiction_detected")
        {
            InvariantStatus::BrokenConstraint
        } else if lower.contains("- [x]")
            || lower.contains("recall_passed")
            || lower.contains("milestone_met")
            || lower.contains("verified")
            || lower.contains("citation_verified")
        {
            InvariantStatus::Verified
        } else {
            InvariantStatus::UnverifiedChurn
        };

        if let Some(explicit_eta) = extract_explicit_eta(&lower) {
            return (explicit_eta, invariant_status);
        }

        let completion_markers = [
            "- [x]",
            "## ",
            "### ",
            "@cite",
            "[[",
            "theorem",
            "synthesis:",
        ];
        let churn_markers = [
            "rewrite",
            "rephrase",
            "scratch",
            "wip",
            "draft_loop",
            "thrash",
        ];

        let completions = completion_markers
            .iter()
            .filter(|m| lower.contains(**m))
            .count();
        let churn_hits = churn_markers.iter().filter(|m| lower.contains(**m)).count();

        let eta = match invariant_status {
            InvariantStatus::Verified => {
                (0.75 + (completions as f32 * 0.05) - (churn_hits as f32 * 0.05)).clamp(0.70, 0.96)
            }
            InvariantStatus::BrokenConstraint => {
                (0.20 - (churn_hits as f32 * 0.04)).clamp(0.05, 0.32)
            }
            InvariantStatus::UnverifiedChurn => {
                if completions > churn_hits {
                    (0.48 + (completions as f32 * 0.04)).clamp(0.36, 0.65)
                } else {
                    (0.22 - (churn_hits as f32 * 0.04)).clamp(0.10, 0.34)
                }
            }
        };

        (eta, invariant_status)
    }
}

impl InstrumentationPlugin for GeneralKnowledgePlugin {
    fn plugin_id(&self) -> &'static str {
        "general_knowledge_plugin"
    }

    fn rehydrate(
        &self,
        envelope: &IngestEnvelope,
        current_graph: &IntentExecutionGraph,
    ) -> Result<(TelemetrySignal, GraphDelta), IngestError> {
        let parts = EnvelopeParts::from_envelope(envelope)?;
        if parts.raw_magnitude.is_nan() || parts.raw_magnitude < 0.0 {
            return Err(IngestError::InvalidMagnitude(format!(
                "Invalid raw_magnitude: {}",
                parts.raw_magnitude
            )));
        }

        let ignore_globs = default_ignore_globs();
        let sanitized_mag = ArtifactFilter::sanitize_magnitude(envelope, &ignore_globs);
        let (raw_eta, invariant_status) = Self::compute_eta_and_invariant(&parts.body);
        let eta = if parts.trust_tier == SourceTrustTier::SubjectiveSelfReport {
            raw_eta.min(0.90)
        } else {
            raw_eta
        };

        let mut semantic_tag =
            HeuristicFallback::classify(parts.file_paths.as_deref(), &parts.body, &self.goal_index);
        if parts.file_paths.is_none() {
            semantic_tag.domain_id = DomainId::Research;
        }

        let signal = TelemetrySignal {
            signal_id: parts.signal_id.clone(),
            source_id: parts.channel_id.clone(),
            event_type: TelemetryEventType::from(parts.event_kind),
            timestamp: parts.observed_at_utc as i64,
            raw_magnitude: sanitized_mag,
            convergence_ratio: eta,
            trust_tier: parts.trust_tier,
            invariant_status,
            semantic_classification: Some(semantic_tag),
        };

        let delta = build_graph_delta_from_parts(
            &parts,
            current_graph,
            sanitized_mag as f32,
            eta,
            invariant_status,
            "recall_milestone_gate",
        );

        Ok((signal, delta))
    }
}

fn extract_explicit_eta(lower_body: &str) -> Option<f32> {
    for token in lower_body.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| c == ',' || c == ';' || c == ')' || c == '(');
        if let Some(rest) = cleaned.strip_prefix("eta=") {
            if let Ok(val) = rest.parse::<f32>() {
                return Some(val.clamp(0.0, 1.0));
            }
        }
    }
    None
}

fn build_graph_delta_from_parts(
    parts: &EnvelopeParts,
    current_graph: &IntentExecutionGraph,
    churn_delta: f32,
    eta: f32,
    invariant_status: InvariantStatus,
    default_verification_suffix: &str,
) -> GraphDelta {
    let raw_label = parts
        .file_paths
        .as_ref()
        .and_then(|paths| paths.first())
        .map(|s| {
            s.rsplit_once(':')
                .map(|(p, _)| p.trim())
                .unwrap_or(s.as_str())
                .to_string()
        })
        .unwrap_or_else(|| format!("{}:artifact", parts.channel_id));

    let artifact_id = if raw_label.starts_with("art:") {
        raw_label.clone()
    } else {
        format!("art:{raw_label}")
    };

    let existing_art = current_graph
        .artifacts
        .iter()
        .find(|a| a.artifact_id == artifact_id || a.label == raw_label);

    let resolved_artifact_id = existing_art
        .map(|a| a.artifact_id.clone())
        .unwrap_or(artifact_id);

    let linked_intent_ids = existing_art
        .map(|a| a.linked_intent_ids.clone())
        .unwrap_or_else(|| {
            current_graph
                .intents
                .first()
                .map(|i| vec![i.intent_id.clone()])
                .unwrap_or_default()
        });

    let mut upserted_artifacts = Vec::new();
    let mut upserted_verifications = Vec::new();

    if existing_art.is_none() {
        upserted_artifacts.push(ArtifactNode {
            artifact_id: resolved_artifact_id.clone(),
            label: raw_label.clone(),
            linked_intent_ids,
            accumulated_churn: 0.0,
            last_touched_at: parts.observed_at_utc,
            mean_convergence_eta: eta,
            ..Default::default()
        });
        upserted_verifications.push(VerificationNode {
            verification_id: format!("ver:{raw_label}:{default_verification_suffix}"),
            label: format!("{raw_label}:{default_verification_suffix}"),
            linked_artifact_id: resolved_artifact_id.clone(),
            status: VerificationStatus::Untested,
            last_run_at: 0,
            ..Default::default()
        });
    }

    let mut verification_status_updates = Vec::new();
    match invariant_status {
        InvariantStatus::Verified => {
            verification_status_updates.push((
                resolved_artifact_id.clone(),
                VerificationStatus::Passing,
                parts.observed_at_utc,
            ));
        }
        InvariantStatus::BrokenConstraint => {
            verification_status_updates.push((
                resolved_artifact_id.clone(),
                VerificationStatus::Failing,
                parts.observed_at_utc,
            ));
        }
        InvariantStatus::UnverifiedChurn => {}
    }

    GraphDelta {
        upserted_intents: Vec::new(),
        upserted_artifacts,
        upserted_verifications,
        artifact_churn_updates: vec![(
            resolved_artifact_id,
            churn_delta.max(0.0),
            eta,
            parts.observed_at_utc,
        )],
        verification_status_updates,
        ..Default::default()
    }
}
