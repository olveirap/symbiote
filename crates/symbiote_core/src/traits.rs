use alloc::string::String;
use serde::{Deserialize, Serialize};

use crate::schemas::{GraphDelta, IngestEnvelope, IntentExecutionGraph, SemanticTag, TelemetrySignal};

/// Errors emitted by `InstrumentationPlugin` and `IpcIngestServer` (`mod-01-sensory-ingest`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum IngestError {
    MalformedPayload(String),
    InvalidMagnitude(String),
    EmptyArtifactId,
    ProofAlreadySatisfied,
    PluginFailure {
        plugin_id: String,
        reason: String,
    },
}

/// Module 01: Domain Instrumentation Plugin boundary (`mod-01-sensory-ingest`).
/// Translates raw adapter payloads into universal convergence metrics ($\eta$)
/// and Intent-Execution Graph ($C$) mutations via `rehydrate(A) -> (TelemetrySignal, GraphDelta)`.
pub trait InstrumentationPlugin: Send + Sync {
    fn plugin_id(&self) -> &'static str;

    /// Operator `rehydrate(A) -> (TelemetrySignal, GraphDelta)` translating source-agnostic
    /// `IngestEnvelope` payloads into universal convergence metrics and Graph $C$ mutations.
    fn rehydrate(
        &self,
        envelope: &IngestEnvelope,
        current_graph: &IntentExecutionGraph,
    ) -> Result<(TelemetrySignal, GraphDelta), IngestError>;
}

/// Abstract vector index lookup contract for `SemanticEnricher` (`mod-01-sensory-ingest`).
pub trait GoalVectorIndex {
    /// Returns the nearest planned goal cosine distance in `[0.0, 2.0]` for the given text artifact.
    fn nearest_cosine_distance(&self, artifact_text: &str) -> f64;
}

/// Module 01: Semantic enrichment boundary (`mod-01-sensory-ingest`).
pub trait SemanticEnricher {
    fn enrich(&self, body: &str, goal_index: &dyn GoalVectorIndex, timeout_ms: u64) -> SemanticTag;
}

/// Module 01: Artifact magnitude sanitizer boundary (`mod-01-sensory-ingest`).
pub trait ArtifactSanitizer {
    fn sanitize_magnitude(&self, envelope: &IngestEnvelope, ignore_globs: &[&str]) -> f64;
}
