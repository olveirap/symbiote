use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

/// Epistemic discipline gating tier determining whether objective proof is required (`symbiote_core`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisciplineTier {
    /// Restorative or low-risk coordination actions where proof is not required (effective tau = 1.0).
    IntrinsicExempt,
    /// Standard daily engineering and exploration. Self-report receives tau = 0.85; proof boosts to 1.0.
    ModerateCraft,
    /// High-discipline claims (RigorousVerification, StructuralDesign, KineticHighIntensity, or ActiveCrucible goals).
    /// Uncorroborated self-report is gated at tau = 0.50; requires objective proof to unlock tau = 1.0.
    HighDisciplineGated,
}

/// Universal sensory categories emitted by Mod-01 (`Sensory & Semantic Ingest`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CanonicalActivityCategory {
    /// Foundational planning, architecture, specification, or contract design.
    #[serde(alias = "SystemArchitecture")]
    StructuralDesign,
    /// Hands-on engineering, implementation, refactoring, and scripting.
    #[serde(alias = "ScriptingAutomation")]
    TacticalExecution,
    /// Reading documentation, papers, logs, and codebase exploration.
    #[serde(alias = "LiteratureResearch")]
    KnowledgeExploration,
    /// Testing, static analysis, auditing, and code review.
    #[serde(alias = "FormalVerification")]
    RigorousVerification,
    /// High-intensity sprint execution or sustained deep-focus delivery.
    KineticHighIntensity,
    /// Steady maintenance, CI triage, and operational conditioning.
    SomaticEndurance,
    /// Team alignment, design reviews, and cross-project coordination.
    #[serde(alias = "CoordinationTriage")]
    SocialAlignment,
    /// Scheduled recovery windows, breaks, and non-blocking rest.
    #[serde(alias = "RestorativeSanctuary")]
    LeisureAndSanctuary,
    /// Late-night crunching or pushing past scheduled recovery boundaries.
    #[serde(alias = "NocturnalCrunch")]
    BoundaryOverdrive,
}

impl CanonicalActivityCategory {
    #[allow(non_upper_case_globals)]
    pub const SystemArchitecture: Self = Self::StructuralDesign;
    #[allow(non_upper_case_globals)]
    pub const ScriptingAutomation: Self = Self::TacticalExecution;
    #[allow(non_upper_case_globals)]
    pub const LiteratureResearch: Self = Self::KnowledgeExploration;
    #[allow(non_upper_case_globals)]
    pub const FormalVerification: Self = Self::RigorousVerification;
    #[allow(non_upper_case_globals)]
    pub const CoordinationTriage: Self = Self::SocialAlignment;
    #[allow(non_upper_case_globals)]
    pub const RestorativeSanctuary: Self = Self::LeisureAndSanctuary;
    #[allow(non_upper_case_globals)]
    pub const NocturnalCrunch: Self = Self::BoundaryOverdrive;

    pub const ALL: [CanonicalActivityCategory; 9] = [
        CanonicalActivityCategory::StructuralDesign,
        CanonicalActivityCategory::TacticalExecution,
        CanonicalActivityCategory::KnowledgeExploration,
        CanonicalActivityCategory::RigorousVerification,
        CanonicalActivityCategory::KineticHighIntensity,
        CanonicalActivityCategory::SomaticEndurance,
        CanonicalActivityCategory::SocialAlignment,
        CanonicalActivityCategory::LeisureAndSanctuary,
        CanonicalActivityCategory::BoundaryOverdrive,
    ];

    /// Canonical universal display name for this action mode.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            CanonicalActivityCategory::StructuralDesign => "StructuralDesign",
            CanonicalActivityCategory::TacticalExecution => "TacticalExecution",
            CanonicalActivityCategory::KnowledgeExploration => "KnowledgeExploration",
            CanonicalActivityCategory::RigorousVerification => "RigorousVerification",
            CanonicalActivityCategory::KineticHighIntensity => "KineticHighIntensity",
            CanonicalActivityCategory::SomaticEndurance => "SomaticEndurance",
            CanonicalActivityCategory::SocialAlignment => "SocialAlignment",
            CanonicalActivityCategory::LeisureAndSanctuary => "LeisureAndSanctuary",
            CanonicalActivityCategory::BoundaryOverdrive => "BoundaryOverdrive",
        }
    }

    /// Deterministic proof-discipline gating tier for this action mode.
    pub fn discipline_tier(&self, is_active_crucible: bool) -> DisciplineTier {
        if is_active_crucible {
            return DisciplineTier::HighDisciplineGated;
        }
        match self {
            Self::LeisureAndSanctuary | Self::SocialAlignment => DisciplineTier::IntrinsicExempt,
            Self::KnowledgeExploration
            | Self::TacticalExecution
            | Self::SomaticEndurance
            | Self::BoundaryOverdrive => DisciplineTier::ModerateCraft,
            Self::StructuralDesign | Self::RigorousVerification | Self::KineticHighIntensity => {
                DisciplineTier::HighDisciplineGated
            }
        }
    }

    /// Compact wire discriminant (`0..=8`) for fixed-width continuity frames.
    #[inline]
    pub const fn code(self) -> u8 {
        match self {
            CanonicalActivityCategory::StructuralDesign => 0,
            CanonicalActivityCategory::TacticalExecution => 1,
            CanonicalActivityCategory::KnowledgeExploration => 2,
            CanonicalActivityCategory::RigorousVerification => 3,
            CanonicalActivityCategory::KineticHighIntensity => 4,
            CanonicalActivityCategory::SomaticEndurance => 5,
            CanonicalActivityCategory::SocialAlignment => 6,
            CanonicalActivityCategory::LeisureAndSanctuary => 7,
            CanonicalActivityCategory::BoundaryOverdrive => 8,
        }
    }

    /// Decodes a compact wire discriminant (`0..=8`) back into [`CanonicalActivityCategory`].
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(CanonicalActivityCategory::StructuralDesign),
            1 => Some(CanonicalActivityCategory::TacticalExecution),
            2 => Some(CanonicalActivityCategory::KnowledgeExploration),
            3 => Some(CanonicalActivityCategory::RigorousVerification),
            4 => Some(CanonicalActivityCategory::KineticHighIntensity),
            5 => Some(CanonicalActivityCategory::SomaticEndurance),
            6 => Some(CanonicalActivityCategory::SocialAlignment),
            7 => Some(CanonicalActivityCategory::LeisureAndSanctuary),
            8 => Some(CanonicalActivityCategory::BoundaryOverdrive),
            _ => None,
        }
    }
}

/// Epistemic reliability tier attached to every ingested claim or boundary event.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum SourceTrustTier {
    /// Uncorroborated freeform journal/note claim. Trust multiplier \tau = 0.50 (caps effective \eta <= 0.50).
    #[default]
    SubjectiveSelfReport,
    /// Note claim paired with passive timer/window duration or partial metadata. Trust multiplier \tau = 0.80.
    CorroboratedClaim,
    /// Objective hardware sensor, diff/check pass, or cryptographic/multi-modal proof artifact. \tau = 1.00.
    VerifiedObjectiveProof,
}

impl SourceTrustTier {
    /// Biographical-proof alias for [`SourceTrustTier::VerifiedObjectiveProof`] ($\tau = 1.00$).
    #[allow(non_upper_case_globals)]
    pub const VerifiedProof: Self = Self::VerifiedObjectiveProof;

    /// Scalar trust multiplier $\tau$ applied to raw `convergence_ratio` ($\eta$).
    pub const fn trust_multiplier(&self) -> f32 {
        match self {
            Self::SubjectiveSelfReport => 0.50,
            Self::CorroboratedClaim => 0.80,
            Self::VerifiedObjectiveProof => 1.00,
        }
    }
}

/// Normalized discrete boundary action emitted by passive channels and IPC hooks (`mod-01-sensory-ingest`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoundaryEventKind {
    Start,
    Complete,
    Abort,
    Commit,
    Override,
    IdleTick,
}

impl From<BoundaryEventKind> for TelemetryEventType {
    fn from(kind: BoundaryEventKind) -> Self {
        match kind {
            BoundaryEventKind::Start => TelemetryEventType::SessionStarted,
            BoundaryEventKind::Complete => TelemetryEventType::SessionCompleted,
            BoundaryEventKind::Abort => TelemetryEventType::SessionAborted,
            BoundaryEventKind::Commit => TelemetryEventType::ArtifactCommitted,
            BoundaryEventKind::Override => TelemetryEventType::BoundaryOverridden,
            BoundaryEventKind::IdleTick => TelemetryEventType::WindowIdle,
        }
    }
}

/// Multi-modal verification proof categories accepted by Layer 1B (`ProofVerifier`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProofKind {
    /// Image hash paired with verified EXIF timestamp/metadata.
    PhotoExifReceipt,
    /// Uploaded PDF/Markdown/binary deliverable content digest.
    DocumentArtifactHash,
    /// GPX/location coordinate trace within an active window.
    GpsTraceLog,
    /// Passing test runner / static check / CI attestation receipt.
    AutomatedTestReceipt,
}

/// Source-agnostic Layer 1A <-> Layer 1B envelope payload variants.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum EnvelopePayload {
    /// Freeform daily notes (Logseq, Obsidian, plain `.md`) or voice dumps.
    FreeformNoteBatch {
        document_uri: String,
        raw_markdown: String,
    },
    /// Passive boundary telemetry from background hooks or focus timers.
    PassiveTelemetryEvent {
        event_kind: BoundaryEventKind,
        raw_magnitude: f32,
        category_hint: Option<CanonicalActivityCategory>,
        metadata_json: String,
    },
    /// Multi-modal proof dropped to elevate a `VerificationNode` in Graph $C$.
    VerificationProofAttachment {
        target_intent_or_artifact_hint: String,
        proof_kind: ProofKind,
        content_sha256: [u8; 32],
        extracted_metadata: BTreeMap<String, String>,
    },
}

/// Universal source-agnostic contract crossing between Layer 1A channels and Layer 1B extractors (`mod-01`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IngestEnvelope {
    pub envelope_id: Uuid,
    pub channel_id: String,
    pub observed_at_utc: u64,
    pub trust_tier: SourceTrustTier,
    pub payload: EnvelopePayload,
}

/// Normalized discrete boundary action in `TelemetrySignal` (`ARCHITECTURE.md` Section 3).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TelemetryEventType {
    SessionStarted,
    SessionCompleted,
    SessionAborted,
    ArtifactCommitted,
    BoundaryOverridden,
    WindowIdle,
}

/// Canonical engineering & work-rhythm domain slots (`0..=8`).
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum DomainId {
    #[default]
    #[serde(rename = "architecture", alias = "elem_steel")]
    Architecture,
    #[serde(rename = "implementation", alias = "elem_electric")]
    Implementation,
    #[serde(rename = "research", alias = "elem_water")]
    Research,
    #[serde(rename = "verification", alias = "elem_ice")]
    Verification,
    #[serde(rename = "delivery", alias = "elem_fire")]
    Delivery,
    #[serde(rename = "maintenance", alias = "elem_earth")]
    Maintenance,
    #[serde(rename = "coordination", alias = "elem_wind")]
    Coordination,
    #[serde(rename = "recovery", alias = "elem_light")]
    Recovery,
    #[serde(rename = "overdrive", alias = "elem_dark")]
    Overdrive,
}

impl DomainId {
    /// Canonical 9 engineering domain slots (`0..=8`).
    pub const ALL: [DomainId; 9] = [
        DomainId::Architecture,
        DomainId::Implementation,
        DomainId::Research,
        DomainId::Verification,
        DomainId::Delivery,
        DomainId::Maintenance,
        DomainId::Coordination,
        DomainId::Recovery,
        DomainId::Overdrive,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            DomainId::Architecture => "architecture",
            DomainId::Implementation => "implementation",
            DomainId::Research => "research",
            DomainId::Verification => "verification",
            DomainId::Delivery => "delivery",
            DomainId::Maintenance => "maintenance",
            DomainId::Coordination => "coordination",
            DomainId::Recovery => "recovery",
            DomainId::Overdrive => "overdrive",
        }
    }

    #[inline]
    pub const fn slot_index(&self) -> u8 {
        match self {
            DomainId::Architecture => 0,
            DomainId::Implementation => 1,
            DomainId::Research => 2,
            DomainId::Verification => 3,
            DomainId::Delivery => 4,
            DomainId::Maintenance => 5,
            DomainId::Coordination => 6,
            DomainId::Recovery => 7,
            DomainId::Overdrive => 8,
        }
    }

    #[inline]
    pub const fn from_slot(slot: u8) -> Option<Self> {
        match slot {
            0 => Some(DomainId::Architecture),
            1 => Some(DomainId::Implementation),
            2 => Some(DomainId::Research),
            3 => Some(DomainId::Verification),
            4 => Some(DomainId::Delivery),
            5 => Some(DomainId::Maintenance),
            6 => Some(DomainId::Coordination),
            7 => Some(DomainId::Recovery),
            8 => Some(DomainId::Overdrive),
            _ => None,
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "architecture" | "elem_steel" => Some(DomainId::Architecture),
            "implementation" | "elem_electric" => Some(DomainId::Implementation),
            "research" | "elem_water" => Some(DomainId::Research),
            "verification" | "elem_ice" => Some(DomainId::Verification),
            "delivery" | "elem_fire" => Some(DomainId::Delivery),
            "maintenance" | "elem_earth" => Some(DomainId::Maintenance),
            "coordination" | "elem_wind" => Some(DomainId::Coordination),
            "recovery" | "elem_light" => Some(DomainId::Recovery),
            "overdrive" | "elem_dark" => Some(DomainId::Overdrive),
            _ => None,
        }
    }
}

/// Output from local SLM/embedding sensor (`mod-01-sensory-ingest` Section 3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SemanticTag {
    pub domain_id: DomainId,
    /// Bounded scalar in `[0.1, 1.0]` representing cognitive complexity.
    pub depth_weight: f64,
    /// True if artifact indicates frantic hotfixing, revert churn, or fragmented venting.
    pub is_high_entropy: bool,
    /// `[0.0, 2.0]` cosine distance from nearest active planned goal embedding (`> 0.65` flags avoidance).
    pub goal_cosine_distance: f64,
    /// Max 120-character verbatim quote extracted for `ArtifactEcho` storage.
    pub salient_excerpt: Option<String>,
}

/// Objective invariant verification status (`mod-01-sensory-ingest` & `mod-02-kinetic-baseline`).
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum InvariantStatus {
    /// Action satisfied an external objective check (e.g., test suite passed, recall deck completed, milestone criteria met).
    #[default]
    Verified,
    /// High activity volume with zero verification executions.
    UnverifiedChurn,
    /// Action actively broke a previously passing verification gate or declared boundary.
    BrokenConstraint,
}

const fn default_convergence_ratio() -> f32 {
    1.0
}

const fn default_half_eta() -> f32 {
    0.5
}

const fn default_churn_threshold() -> f32 {
    50.0
}

/// Normalized ingest payload consumed by `KineticReducer` (`ARCHITECTURE.md` Section 3).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TelemetrySignal {
    pub signal_id: String,
    pub source_id: String,
    pub event_type: TelemetryEventType,
    /// Exact UTC occurrence timestamp (epoch seconds).
    pub timestamp: i64,
    pub raw_magnitude: f64,
    /// Ratio of net structural/essential progress to raw edit/activity churn ($\eta \in [0.0, 1.0]$).
    #[serde(default = "default_convergence_ratio")]
    pub convergence_ratio: f32,
    /// Epistemic source trust tier multiplying $\eta$ ($\tau \in \{0.50, 0.80, 1.00\}$).
    #[serde(default)]
    pub trust_tier: SourceTrustTier,
    /// External objective verification gate status.
    #[serde(default)]
    pub invariant_status: InvariantStatus,
    pub semantic_classification: Option<SemanticTag>,
}

/// Lifecycle promotion state for an `IntentNode` in Graph $C$ (`symbiote_core`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IntentLifecycleState {
    /// Inferred from freeform daily notes; does NOT accrue ValorVsAvoidance penalties until promoted.
    Candidate {
        inferred_at_utc: u64,
        mention_count: u8,
    },
    /// Explicitly confirmed by user or promoted via 1-click boundary prompt.
    #[default]
    ActiveCrucible,
    /// Completed and verified via VerificationNode.
    Fulfilled,
    /// Discarded by user as a passing thought.
    Pruned,
}

/// Verification gate status for a `VerificationNode` in Graph $C$ (`symbiote_core`).
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum VerificationStatus {
    #[default]
    Untested,
    Passing,
    Failing,
}

const fn default_initial_theta() -> f32 {
    0.50
}

/// Architectural boundary classification for an `ArtifactNode` (`mod-06-exocortex-manifold`).
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum ArtifactRole {
    /// Public API, schema, trait signature, or cross-project contract.
    BoundaryContract,
    /// Private module logic or leaf implementation.
    #[default]
    InternalImplementation,
}

/// Layer 0/Scope container for multi-project contract dependency tracking (`mod-06-exocortex-manifold`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ProjectScopeNode {
    pub scope_id: String,
    #[serde(default)]
    pub upstream_contract_dependencies: Vec<String>,
}

/// Layer 4 of Intent-Execution Graph $C$: Shared component theory or behavioral invariant (`mod-06-exocortex-manifold`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThesisNode {
    pub thesis_id: String,
    pub scope_id: String,
    pub statement: String,
    #[serde(default)]
    pub linked_intent_ids: Vec<String>,
    #[serde(default)]
    pub linked_artifact_ids: Vec<String>,
    #[serde(default)]
    pub contradiction_count: u32,
    #[serde(default = "default_initial_theta")]
    pub crystallization_score: f32,
}

impl Default for ThesisNode {
    fn default() -> Self {
        Self {
            thesis_id: String::new(),
            scope_id: String::new(),
            statement: String::new(),
            linked_intent_ids: Vec::new(),
            linked_artifact_ids: Vec::new(),
            contradiction_count: 0,
            crystallization_score: default_initial_theta(),
        }
    }
}

/// Per-session or commit-batch trajectory step appended to `IntentExecutionGraph` (`mod-06-exocortex-manifold`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionTrajectoryDelta {
    pub session_id: String,
    pub timestamp_utc: u64,
    pub active_intent_id: String,
    #[serde(default)]
    pub touched_artifact_ids: Vec<String>,
    #[serde(default)]
    pub boundary_churn: f32,
    #[serde(default)]
    pub leaf_churn: f32,
    #[serde(default)]
    pub verification_outcome: InvariantStatus,
    #[serde(default = "default_half_eta")]
    pub session_eta: f32,
}

impl Default for SessionTrajectoryDelta {
    fn default() -> Self {
        Self {
            session_id: String::new(),
            timestamp_utc: 0,
            active_intent_id: String::new(),
            touched_artifact_ids: Vec::new(),
            boundary_churn: 0.0,
            leaf_churn: 0.0,
            verification_outcome: InvariantStatus::default(),
            session_eta: default_half_eta(),
        }
    }
}

/// Topological root-cause classification of recent trajectory churn (`mod-06-exocortex-manifold`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum ChurnSignature {
    /// High `leaf_churn` with stable `BoundaryContract`s and passing verifications ($\Theta$ increasing).
    #[default]
    LeafRefinement,
    /// Two or more features/intents repeatedly mutating the same artifact across alternating sessions.
    OscillatingConflict {
        conflicting_intent_a: String,
        conflicting_intent_b: String,
        contested_artifact_id: String,
    },
    /// Mutation to a `BoundaryContract` or upstream dependency triggering cascading failures/churn.
    BoundaryShockwave {
        source_contract_id: String,
        impacted_downstream_ids: Vec<String>,
    },
    /// High `accumulated_churn` with missing `ThesisNode` invariants or unrun `VerificationNode`s.
    BlindDrift,
}

impl ChurnSignature {
    /// Compact wire discriminant (`0..=3`) for fixed-width continuity frames.
    #[inline]
    pub const fn code(&self) -> u8 {
        match self {
            ChurnSignature::LeafRefinement => 0,
            ChurnSignature::OscillatingConflict { .. } => 1,
            ChurnSignature::BoundaryShockwave { .. } => 2,
            ChurnSignature::BlindDrift => 3,
        }
    }

    /// Canonical label for a compact wire `churn_signature_code` (`0..=3`).
    #[inline]
    pub const fn label_from_code(code: u8) -> Option<&'static str> {
        match code {
            0 => Some("LeafRefinement"),
            1 => Some("OscillatingConflict"),
            2 => Some("BoundaryShockwave"),
            3 => Some("BlindDrift"),
            _ => None,
        }
    }
}

/// Layer 1 of Epistemic Intent-Execution Graph $C$: Declared goal, specification requirement, study topic, or scheduled block.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IntentNode {
    pub intent_id: String,
    pub label: String,
    pub domain_slot: DomainId,
    #[serde(default)]
    pub deadline_window_active: bool,
    #[serde(default)]
    pub lifecycle_state: IntentLifecycleState,
    #[serde(default)]
    pub verified_proof_hashes: BTreeSet<[u8; 32]>,
    #[serde(default)]
    pub is_proof_satisfied: bool,
}

impl Default for IntentNode {
    fn default() -> Self {
        Self {
            intent_id: String::new(),
            label: String::new(),
            domain_slot: DomainId::Architecture,
            deadline_window_active: false,
            lifecycle_state: IntentLifecycleState::default(),
            verified_proof_hashes: BTreeSet::new(),
            is_proof_satisfied: false,
        }
    }
}

/// Layer 2 of Epistemic Intent-Execution Graph $C$: Concrete work unit linked to one or more `IntentNode`s.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ArtifactNode {
    pub artifact_id: String,
    pub label: String,
    #[serde(default)]
    pub linked_intent_ids: Vec<String>,
    #[serde(default)]
    pub role: ArtifactRole,
    #[serde(default)]
    pub scope_id: Option<String>,
    #[serde(default)]
    pub accumulated_churn: f32,
    #[serde(default = "default_half_eta")]
    pub mean_convergence_eta: f32,
    #[serde(default)]
    pub last_touched_at: u64,
    #[serde(default)]
    pub touch_history_by_intent: BTreeMap<String, u32>,
    #[serde(default)]
    pub verified_proof_hashes: BTreeSet<[u8; 32]>,
    #[serde(default)]
    pub is_proof_satisfied: bool,
}

impl Default for ArtifactNode {
    fn default() -> Self {
        Self {
            artifact_id: String::new(),
            label: String::new(),
            linked_intent_ids: Vec::new(),
            role: ArtifactRole::default(),
            scope_id: None,
            accumulated_churn: 0.0,
            mean_convergence_eta: default_half_eta(),
            last_touched_at: 0,
            touch_history_by_intent: BTreeMap::new(),
            verified_proof_hashes: BTreeSet::new(),
            is_proof_satisfied: false,
        }
    }
}

/// Layer 3 of Epistemic Intent-Execution Graph $C$: Objective check linked to an `ArtifactNode`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct VerificationNode {
    pub verification_id: String,
    pub label: String,
    pub linked_artifact_id: String,
    #[serde(default)]
    pub status: VerificationStatus,
    #[serde(default)]
    pub last_run_at: u64,
    #[serde(default)]
    pub verified_proof_hashes: BTreeSet<[u8; 32]>,
    #[serde(default)]
    pub is_proof_satisfied: bool,
}

/// High-friction stall slice extracted from `IntentExecutionGraph` (`mod-01`, `mod-02`, `mod-03`, `mod-06`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct BottleneckSlice {
    /// The high-level goal being blocked.
    pub intent_label: String,
    /// The specific work unit absorbing churn.
    pub artifact_label: String,
    /// Magnitude spent without verification.
    pub unverified_hours_or_churn: f32,
    /// Name of the neglected check/gate.
    pub broken_or_unrun_verification: String,
    /// Recent $\eta$ convergence score.
    pub mean_convergence_eta: f32,
    /// Topological root-cause classification of recent trajectory churn.
    #[serde(default)]
    pub churn_signature: ChurnSignature,
    /// Stability score $\Theta \in [0.0, 1.0]$ of the implicated `ThesisNode` (or `0.0` if absent).
    #[serde(default)]
    pub thesis_crystallization_theta: f32,
    /// Identifier of the implicated `ThesisNode`, if any.
    #[serde(default)]
    pub implicated_thesis_id: Option<String>,
}

/// Mutation delta produced by `InstrumentationPlugin::rehydrate` and applied to `IntentExecutionGraph` via `realize`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct GraphDelta {
    #[serde(default)]
    pub upserted_scopes: Vec<ProjectScopeNode>,
    #[serde(default)]
    pub upserted_theses: Vec<ThesisNode>,
    pub upserted_intents: Vec<IntentNode>,
    pub upserted_artifacts: Vec<ArtifactNode>,
    pub upserted_verifications: Vec<VerificationNode>,
    /// `(artifact_id, churn_delta, convergence_eta, timestamp)`
    pub artifact_churn_updates: Vec<(String, f32, f32, u64)>,
    /// `(verification_id_or_artifact_id, status, timestamp)`
    pub verification_status_updates: Vec<(String, VerificationStatus, u64)>,
}

/// Maximum number of recent [`SessionTrajectoryDelta`] entries retained in Graph $C$.
pub const MAX_TRAJECTORY_HISTORY: usize = 64;

/// Canonical shared boundary contract identifier in a Level-3 `ArenaScope::WorkEnvironment` graph.
pub const ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID: &str = "contract:environment_equilibrium";

/// Hierarchical scope level of a recursive [`IntentExecutionGraph`] (`Session -> Repository -> Project -> WorkEnvironment`).
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
)]
pub enum ArenaScope {
    /// Level 0: Ephemeral or persisted working session inside a repository.
    #[serde(rename = "session", alias = "Session")]
    Session,
    /// Level 1: Self-contained repository or codebase workspace.
    #[default]
    #[serde(rename = "repository", alias = "Repository", alias = "LocalProject")]
    Repository,
    /// Level 2: Multi-repository project or domain cluster aggregating repositories.
    #[serde(rename = "project", alias = "Project", alias = "DomainCategory")]
    Project,
    /// Level 3: Root work environment rolling up project trajectories and cross-project equilibrium.
    #[serde(
        rename = "work_environment",
        alias = "WorkEnvironment",
        alias = "LifelongMeta"
    )]
    WorkEnvironment,
}

impl ArenaScope {
    /// Numeric depth (`0..=3`) in the recursive hierarchy.
    #[inline]
    pub const fn level(self) -> u8 {
        match self {
            Self::Session => 0,
            Self::Repository => 1,
            Self::Project => 2,
            Self::WorkEnvironment => 3,
        }
    }

    /// Parent scope tier in `Session -> Repository -> Project -> WorkEnvironment`.
    #[inline]
    pub const fn parent_scope(self) -> Option<Self> {
        match self {
            Self::Session => Some(Self::Repository),
            Self::Repository => Some(Self::Project),
            Self::Project => Some(Self::WorkEnvironment),
            Self::WorkEnvironment => None,
        }
    }

    /// Immediate child scope tier in `Session -> Repository -> Project -> WorkEnvironment`.
    #[inline]
    pub const fn child_scope(self) -> Option<Self> {
        match self {
            Self::Session => None,
            Self::Repository => Some(Self::Session),
            Self::Project => Some(Self::Repository),
            Self::WorkEnvironment => Some(Self::Project),
        }
    }

    /// Canonical snake_case label.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Repository => "repository",
            Self::Project => "project",
            Self::WorkEnvironment => "work_environment",
        }
    }

    /// Parses a scope string (`session`, `repository`, `project`, `work_environment`).
    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim() {
            "session" | "Session" => Some(Self::Session),
            "repository" | "Repository" | "repo" => Some(Self::Repository),
            "project" | "Project" => Some(Self::Project),
            "work_environment" | "WorkEnvironment" | "environment" => Some(Self::WorkEnvironment),
            _ => None,
        }
    }
}

/// Rolled-up trajectory distillation produced by [`IntentExecutionGraph::distill_summary`],
/// preserving full detail at `Session -> Repository` and stripping leaf `InternalImplementation`
/// noise for `Repository -> Project -> WorkEnvironment` consensus federation.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ArenaTrajectorySummary {
    pub arena_id: String,
    pub arena_scope: ArenaScope,
    #[serde(default)]
    pub parent_arena_id: Option<String>,
    pub domain_category: Option<DomainId>,
    #[serde(default)]
    pub scopes: Vec<ProjectScopeNode>,
    #[serde(default)]
    pub active_intents: Vec<IntentNode>,
    #[serde(default)]
    pub exported_theses: Vec<ThesisNode>,
    #[serde(default)]
    pub exported_contracts: Vec<ArtifactNode>,
    #[serde(default)]
    pub exported_verifications: Vec<VerificationNode>,
    #[serde(default)]
    pub recent_trajectories: Vec<SessionTrajectoryDelta>,
    pub mean_convergence_eta: f32,
    pub mean_crystallization_theta: f32,
    #[serde(default)]
    pub dominant_churn_signature: ChurnSignature,
    #[serde(default)]
    pub active_bottleneck: Option<BottleneckSlice>,
    #[serde(default)]
    pub unverified_churn_total: f32,
    #[serde(default)]
    pub has_failing_verification: bool,
    #[serde(default)]
    pub last_timestamp_utc: u64,
}

/// 4-layer Epistemic & Recursive Multi-Arena Intent-Execution Consensus Graph $C$ (`symbiote_core`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IntentExecutionGraph {
    #[serde(default = "default_churn_threshold")]
    pub churn_threshold: f32,
    #[serde(default)]
    pub arena_scope: ArenaScope,
    #[serde(default)]
    pub arena_id: String,
    #[serde(default)]
    pub parent_arena_id: Option<String>,
    #[serde(default)]
    pub domain_category: Option<DomainId>,
    #[serde(default)]
    pub scopes: Vec<ProjectScopeNode>,
    #[serde(default)]
    pub theses: Vec<ThesisNode>,
    #[serde(default)]
    pub intents: Vec<IntentNode>,
    #[serde(default)]
    pub artifacts: Vec<ArtifactNode>,
    #[serde(default)]
    pub verifications: Vec<VerificationNode>,
    #[serde(default)]
    pub trajectory_history: Vec<SessionTrajectoryDelta>,
    #[serde(default)]
    pub thesis_reconciled_at: BTreeMap<String, u64>,
}

impl Default for IntentExecutionGraph {
    fn default() -> Self {
        Self {
            churn_threshold: default_churn_threshold(),
            arena_scope: ArenaScope::Repository,
            arena_id: String::new(),
            parent_arena_id: None,
            domain_category: None,
            scopes: Vec::new(),
            theses: Vec::new(),
            intents: Vec::new(),
            artifacts: Vec::new(),
            verifications: Vec::new(),
            trajectory_history: Vec::new(),
            thesis_reconciled_at: BTreeMap::new(),
        }
    }
}

impl IntentExecutionGraph {
    pub fn new(churn_threshold: f32) -> Self {
        Self {
            churn_threshold,
            arena_scope: ArenaScope::Repository,
            arena_id: String::new(),
            parent_arena_id: None,
            domain_category: None,
            scopes: Vec::new(),
            theses: Vec::new(),
            intents: Vec::new(),
            artifacts: Vec::new(),
            verifications: Vec::new(),
            trajectory_history: Vec::new(),
            thesis_reconciled_at: BTreeMap::new(),
        }
    }

    /// Creates a recursive [`IntentExecutionGraph`] tagged with an explicit arena ID, scope level,
    /// and optional primary domain category.
    pub fn with_arena(
        arena_id: impl Into<String>,
        arena_scope: ArenaScope,
        domain_category: Option<DomainId>,
        churn_threshold: f32,
    ) -> Self {
        Self {
            churn_threshold,
            arena_scope,
            arena_id: arena_id.into(),
            domain_category,
            ..Self::default()
        }
    }

    /// Associates this arena graph with a parent arena identifier in the recursive hierarchy.
    pub fn with_parent(mut self, parent_arena_id: impl Into<String>) -> Self {
        let parent = parent_arena_id.into();
        if !parent.trim().is_empty() {
            self.parent_arena_id = Some(parent);
        }
        self
    }

    /// Resolves the canonical identifier for this arena, falling back to the first declared
    /// `ProjectScopeNode` or `"local_arena"`.
    pub fn resolved_arena_id(&self) -> String {
        if !self.arena_id.trim().is_empty() {
            self.arena_id.clone()
        } else if let Some(first) = self.scopes.first() {
            first.scope_id.clone()
        } else {
            "local_arena".to_string()
        }
    }

    /// Computes rolling mean convergence ($\eta \in [0.0, 1.0]$) from recent trajectory sessions
    /// or touched artifacts (defaulting to `1.0` for empty graphs).
    pub fn mean_convergence_eta(&self) -> f32 {
        if !self.trajectory_history.is_empty() {
            let sum: f32 = self.trajectory_history.iter().map(|d| d.session_eta).sum();
            return (sum / self.trajectory_history.len() as f32).clamp(0.0, 1.0);
        }
        if !self.artifacts.is_empty() {
            let touched: Vec<&ArtifactNode> = self
                .artifacts
                .iter()
                .filter(|a| a.last_touched_at > 0 || a.accumulated_churn > 0.0)
                .collect();
            let slice: Vec<&ArtifactNode> = if touched.is_empty() {
                self.artifacts.iter().collect()
            } else {
                touched
            };
            let sum: f32 = slice.iter().map(|a| a.mean_convergence_eta).sum();
            return (sum / slice.len() as f32).clamp(0.0, 1.0);
        }
        1.0
    }

    /// Operator `realize(delta)` mutating Graph $C$ with rehydrated domain telemetry.
    pub fn realize(&mut self, delta: &GraphDelta) {
        for scope in &delta.upserted_scopes {
            if let Some(existing) = self
                .scopes
                .iter_mut()
                .find(|s| s.scope_id == scope.scope_id)
            {
                for dep in &scope.upstream_contract_dependencies {
                    if !existing.upstream_contract_dependencies.contains(dep) {
                        existing.upstream_contract_dependencies.push(dep.clone());
                    }
                }
            } else {
                self.scopes.push(scope.clone());
            }
        }

        for thesis in &delta.upserted_theses {
            if let Some(existing) = self
                .theses
                .iter_mut()
                .find(|t| t.thesis_id == thesis.thesis_id)
            {
                existing.scope_id = thesis.scope_id.clone();
                existing.statement = thesis.statement.clone();
                for iid in &thesis.linked_intent_ids {
                    if !existing.linked_intent_ids.contains(iid) {
                        existing.linked_intent_ids.push(iid.clone());
                    }
                }
                for aid in &thesis.linked_artifact_ids {
                    if !existing.linked_artifact_ids.contains(aid) {
                        existing.linked_artifact_ids.push(aid.clone());
                    }
                }
                existing.contradiction_count =
                    existing.contradiction_count.max(thesis.contradiction_count);
                existing.crystallization_score = thesis.crystallization_score.clamp(0.0, 1.0);
            } else {
                let mut cloned = thesis.clone();
                cloned.crystallization_score = cloned.crystallization_score.clamp(0.0, 1.0);
                self.theses.push(cloned);
            }
        }

        for intent in &delta.upserted_intents {
            if let Some(existing) = self
                .intents
                .iter_mut()
                .find(|i| i.intent_id == intent.intent_id)
            {
                existing.label = intent.label.clone();
                existing.domain_slot = intent.domain_slot;
                existing.deadline_window_active = intent.deadline_window_active;
                existing
                    .verified_proof_hashes
                    .extend(intent.verified_proof_hashes.iter().copied());
                existing.is_proof_satisfied |= intent.is_proof_satisfied;
                match (existing.lifecycle_state, intent.lifecycle_state) {
                    (
                        IntentLifecycleState::ActiveCrucible
                        | IntentLifecycleState::Fulfilled
                        | IntentLifecycleState::Pruned,
                        IntentLifecycleState::Candidate { .. },
                    ) => {}
                    _ => existing.lifecycle_state = intent.lifecycle_state,
                }
            } else {
                self.intents.push(intent.clone());
            }
        }

        for artifact in &delta.upserted_artifacts {
            if let Some(existing) = self
                .artifacts
                .iter_mut()
                .find(|a| a.artifact_id == artifact.artifact_id)
            {
                existing.label = artifact.label.clone();
                for iid in &artifact.linked_intent_ids {
                    if !existing.linked_intent_ids.contains(iid) {
                        existing.linked_intent_ids.push(iid.clone());
                    }
                }
                if artifact.role == ArtifactRole::BoundaryContract {
                    existing.role = ArtifactRole::BoundaryContract;
                }
                if existing.scope_id.is_none() && artifact.scope_id.is_some() {
                    existing.scope_id = artifact.scope_id.clone();
                }
                for (iid, count) in &artifact.touch_history_by_intent {
                    let entry = existing
                        .touch_history_by_intent
                        .entry(iid.clone())
                        .or_insert(0);
                    *entry = entry.saturating_add(*count);
                }
                existing.accumulated_churn += artifact.accumulated_churn;
                existing.mean_convergence_eta = artifact.mean_convergence_eta;
                existing.last_touched_at = existing.last_touched_at.max(artifact.last_touched_at);
                existing
                    .verified_proof_hashes
                    .extend(artifact.verified_proof_hashes.iter().copied());
                existing.is_proof_satisfied |= artifact.is_proof_satisfied;
            } else {
                self.artifacts.push(artifact.clone());
            }
        }

        for ver in &delta.upserted_verifications {
            if let Some(existing) = self
                .verifications
                .iter_mut()
                .find(|v| v.verification_id == ver.verification_id)
            {
                existing.label = ver.label.clone();
                existing.linked_artifact_id = ver.linked_artifact_id.clone();
                existing.status = ver.status;
                existing.last_run_at = existing.last_run_at.max(ver.last_run_at);
                existing
                    .verified_proof_hashes
                    .extend(ver.verified_proof_hashes.iter().copied());
                existing.is_proof_satisfied |= ver.is_proof_satisfied;
            } else {
                self.verifications.push(ver.clone());
            }
        }

        for &(ref art_id, churn_delta, eta, ts) in &delta.artifact_churn_updates {
            if let Some(art) = self.artifacts.iter_mut().find(|a| &a.artifact_id == art_id) {
                Self::apply_artifact_churn(art, churn_delta.max(0.0), eta.clamp(0.0, 1.0), ts);
            }
        }

        for &(ref target_id, status, ts) in &delta.verification_status_updates {
            let mut cleared_artifacts: Vec<String> = Vec::new();
            for ver in &mut self.verifications {
                if &ver.verification_id == target_id || &ver.linked_artifact_id == target_id {
                    ver.status = status;
                    ver.last_run_at = ver.last_run_at.max(ts);
                    if status == VerificationStatus::Passing {
                        ver.is_proof_satisfied = true;
                        cleared_artifacts.push(ver.linked_artifact_id.clone());
                    }
                }
            }
            for cleared_id in cleared_artifacts {
                if let Some(art) = self
                    .artifacts
                    .iter_mut()
                    .find(|a| a.artifact_id == cleared_id)
                {
                    art.accumulated_churn = 0.0;
                    art.is_proof_satisfied = true;
                }
            }
        }
    }

    fn apply_artifact_churn(art: &mut ArtifactNode, churn_delta: f32, eta: f32, ts: u64) {
        let prev_churn = art.accumulated_churn;
        let new_churn = prev_churn + churn_delta;
        if new_churn > 1e-6 {
            art.mean_convergence_eta =
                ((art.mean_convergence_eta * prev_churn + eta * churn_delta) / new_churn)
                    .clamp(0.0, 1.0);
        } else {
            art.mean_convergence_eta = eta;
        }
        art.accumulated_churn = new_churn;
        art.last_touched_at = art.last_touched_at.max(ts);
    }

    /// Reconciles a shared `ThesisNode` contract at explicit timestamp `now_utc`,
    /// updating its statement and marking active oscillation/shockwave conflicts addressed.
    pub fn reconcile_thesis(
        &mut self,
        thesis_id: &str,
        updated_statement: &str,
        now_utc: u64,
    ) -> bool {
        let trimmed = updated_statement.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(thesis) = self.theses.iter_mut().find(|t| t.thesis_id == thesis_id) else {
            return false;
        };
        thesis.statement = trimmed.to_string();
        self.thesis_reconciled_at
            .insert(thesis_id.to_string(), now_utc);
        true
    }

    /// Records a multi-session trajectory delta, updating artifact touch history,
    /// `ThesisNode` crystallization ($\Theta$) and contradictions, and verification states.
    pub fn record_session_delta(&mut self, delta: SessionTrajectoryDelta) {
        let boundary_churn = delta.boundary_churn.max(0.0);
        let leaf_churn = delta.leaf_churn.max(0.0);
        let session_eta = delta.session_eta.clamp(0.0, 1.0);

        let mut n_boundary = 0usize;
        let mut n_leaf = 0usize;
        for art_id in &delta.touched_artifact_ids {
            if let Some(art) = self.artifacts.iter().find(|a| &a.artifact_id == art_id) {
                match art.role {
                    ArtifactRole::BoundaryContract => n_boundary += 1,
                    ArtifactRole::InternalImplementation => n_leaf += 1,
                }
            }
        }

        for art_id in &delta.touched_artifact_ids {
            if let Some(art) = self.artifacts.iter_mut().find(|a| &a.artifact_id == art_id) {
                if !delta.active_intent_id.is_empty() {
                    let count = art
                        .touch_history_by_intent
                        .entry(delta.active_intent_id.clone())
                        .or_insert(0);
                    *count = count.saturating_add(1);
                    if !art.linked_intent_ids.contains(&delta.active_intent_id) {
                        art.linked_intent_ids.push(delta.active_intent_id.clone());
                    }
                }

                let churn_share = match art.role {
                    ArtifactRole::BoundaryContract => {
                        if n_boundary > 0 && n_leaf > 0 {
                            boundary_churn / n_boundary as f32
                        } else if n_boundary > 0 {
                            (boundary_churn + leaf_churn) / n_boundary as f32
                        } else {
                            0.0
                        }
                    }
                    ArtifactRole::InternalImplementation => {
                        if n_boundary > 0 && n_leaf > 0 {
                            leaf_churn / n_leaf as f32
                        } else if n_leaf > 0 {
                            (boundary_churn + leaf_churn) / n_leaf as f32
                        } else {
                            0.0
                        }
                    }
                };

                Self::apply_artifact_churn(art, churn_share, session_eta, delta.timestamp_utc);
            }

            match delta.verification_outcome {
                InvariantStatus::Verified => {
                    for ver in &mut self.verifications {
                        if &ver.linked_artifact_id == art_id {
                            ver.status = VerificationStatus::Passing;
                            ver.last_run_at = ver.last_run_at.max(delta.timestamp_utc);
                        }
                    }
                    if boundary_churn <= 0.2 * leaf_churn {
                        if let Some(art) =
                            self.artifacts.iter_mut().find(|a| &a.artifact_id == art_id)
                        {
                            art.accumulated_churn = 0.0;
                        }
                    }
                }
                InvariantStatus::BrokenConstraint => {
                    for ver in &mut self.verifications {
                        if &ver.linked_artifact_id == art_id {
                            ver.status = VerificationStatus::Failing;
                            ver.last_run_at = ver.last_run_at.max(delta.timestamp_utc);
                        }
                    }
                }
                InvariantStatus::UnverifiedChurn => {}
            }
        }

        for thesis in &mut self.theses {
            let linked_by_intent = !delta.active_intent_id.is_empty()
                && thesis.linked_intent_ids.contains(&delta.active_intent_id);
            let linked_by_artifact = delta
                .touched_artifact_ids
                .iter()
                .any(|aid| thesis.linked_artifact_ids.contains(aid));
            if linked_by_intent || linked_by_artifact {
                if delta.verification_outcome == InvariantStatus::Verified
                    && boundary_churn <= 0.2 * leaf_churn
                {
                    thesis.crystallization_score = (thesis.crystallization_score + 0.12).min(1.0);
                } else if delta.verification_outcome == InvariantStatus::BrokenConstraint
                    || boundary_churn > leaf_churn
                {
                    thesis.crystallization_score = (thesis.crystallization_score - 0.18).max(0.0);
                    thesis.contradiction_count = thesis.contradiction_count.saturating_add(1);
                }
            }
        }

        let mut recorded = delta;
        recorded.boundary_churn = boundary_churn;
        recorded.leaf_churn = leaf_churn;
        recorded.session_eta = session_eta;
        self.trajectory_history.push(recorded);
        if self.trajectory_history.len() > MAX_TRAJECTORY_HISTORY {
            let excess = self.trajectory_history.len() - MAX_TRAJECTORY_HISTORY;
            self.trajectory_history.drain(..excess);
        }
    }

    /// Mean crystallization score ($\Theta$) across declared `ThesisNode`s (or `0.0` if none exist).
    pub fn mean_crystallization_theta(&self) -> f32 {
        if self.theses.is_empty() {
            return 0.0;
        }
        let sum: f32 = self.theses.iter().map(|t| t.crystallization_score).sum();
        (sum / self.theses.len() as f32).clamp(0.0, 1.0)
    }

    /// Dominant topological [`ChurnSignature`] across Graph $C$.
    pub fn dominant_churn_signature(&self) -> ChurnSignature {
        if let Some(slice) = self.slice_bottleneck() {
            return slice.churn_signature;
        }
        ChurnSignature::LeafRefinement
    }

    /// Convenience helper recording an artifact activity event directly into Graph $C$.
    pub fn record_artifact_activity(
        &mut self,
        artifact_id: &str,
        churn_delta: f32,
        eta: f32,
        invariant_status: InvariantStatus,
        timestamp: u64,
    ) {
        let mut verification_status_updates = Vec::new();
        match invariant_status {
            InvariantStatus::Verified => {
                verification_status_updates.push((
                    artifact_id.to_string(),
                    VerificationStatus::Passing,
                    timestamp,
                ));
            }
            InvariantStatus::BrokenConstraint => {
                verification_status_updates.push((
                    artifact_id.to_string(),
                    VerificationStatus::Failing,
                    timestamp,
                ));
            }
            InvariantStatus::UnverifiedChurn => {}
        }
        let delta = GraphDelta {
            artifact_churn_updates: vec![(artifact_id.to_string(), churn_delta, eta, timestamp)],
            verification_status_updates,
            ..Default::default()
        };
        self.realize(&delta);
    }

    /// Mutates Graph $C$ constraints when the user selects a concrete Turn-3 operational commitment.
    pub fn realize_commitment(
        &mut self,
        commitment: TrialCommitmentType,
        slice: Option<&BottleneckSlice>,
    ) {
        let Some(sl) = slice else {
            return;
        };
        if commitment == TrialCommitmentType::Cut_Scope_Intent {
            for intent in &mut self.intents {
                if intent.label == sl.intent_label {
                    intent.deadline_window_active = false;
                }
            }
            for art in &mut self.artifacts {
                if art.label == sl.artifact_label {
                    art.accumulated_churn = 0.0;
                }
            }
        }
    }

    fn artifact_scopes(&self, art_id: &str) -> Vec<&str> {
        let mut scopes = Vec::new();
        if let Some(art) = self.artifacts.iter().find(|a| a.artifact_id == art_id) {
            if let Some(ref sid) = art.scope_id {
                if !scopes.contains(&sid.as_str()) {
                    scopes.push(sid.as_str());
                }
            }
            for thesis in &self.theses {
                let matches_art = thesis.linked_artifact_ids.iter().any(|id| id == art_id);
                let matches_intent = art
                    .linked_intent_ids
                    .iter()
                    .any(|iid| thesis.linked_intent_ids.contains(iid));
                if (matches_art || matches_intent) && !scopes.contains(&thesis.scope_id.as_str()) {
                    scopes.push(thesis.scope_id.as_str());
                }
            }
        }
        scopes
    }

    fn theses_for_artifact_or_intents<'a>(
        &'a self,
        art_id: &str,
        intent_ids: &[String],
    ) -> Vec<&'a ThesisNode> {
        self.theses
            .iter()
            .filter(|t| {
                t.linked_artifact_ids.iter().any(|id| id == art_id)
                    || intent_ids
                        .iter()
                        .any(|iid| t.linked_intent_ids.contains(iid))
            })
            .collect()
    }

    fn summarize_theses(theses: &[&ThesisNode]) -> (Option<String>, f32) {
        if theses.is_empty() {
            return (None, 0.0);
        }
        let mut worst = theses[0];
        let mut sum = 0.0_f32;
        for t in theses {
            sum += t.crystallization_score;
            if t.crystallization_score < worst.crystallization_score {
                worst = t;
            }
        }
        (
            Some(worst.thesis_id.clone()),
            (sum / theses.len() as f32).clamp(0.0, 1.0),
        )
    }

    fn intent_label_or_id(&self, intent_id: &str) -> String {
        self.intents
            .iter()
            .find(|i| i.intent_id == intent_id)
            .map(|i| i.label.clone())
            .unwrap_or_else(|| intent_id.to_string())
    }

    fn detect_boundary_shockwave(
        &self,
        window: &[SessionTrajectoryDelta],
    ) -> Option<BottleneckSlice> {
        for idx in (0..window.len()).rev() {
            let contract_sess = &window[idx];
            for contract_id in &contract_sess.touched_artifact_ids {
                let Some(contract_art) = self
                    .artifacts
                    .iter()
                    .find(|a| &a.artifact_id == contract_id)
                else {
                    continue;
                };
                if contract_art.role != ArtifactRole::BoundaryContract {
                    continue;
                }
                let has_leaf_in_sess = contract_sess.touched_artifact_ids.iter().any(|aid| {
                    self.artifacts.iter().any(|a| {
                        &a.artifact_id == aid && a.role == ArtifactRole::InternalImplementation
                    })
                });
                let contract_churned = contract_sess.boundary_churn > 0.0
                    || (!has_leaf_in_sess && contract_sess.leaf_churn > 0.0);
                if !contract_churned {
                    continue;
                }

                let contract_theses = self
                    .theses_for_artifact_or_intents(contract_id, &contract_art.linked_intent_ids);
                let contract_thesis_ids: Vec<&str> = contract_theses
                    .iter()
                    .map(|t| t.thesis_id.as_str())
                    .collect();

                let downstream_scopes: Vec<&str> = self
                    .scopes
                    .iter()
                    .filter(|s| {
                        s.upstream_contract_dependencies.iter().any(|dep| {
                            dep == contract_id || contract_thesis_ids.contains(&dep.as_str())
                        })
                    })
                    .map(|s| s.scope_id.as_str())
                    .collect();

                if downstream_scopes.is_empty() {
                    continue;
                }

                let mut impacted_downstream_ids: Vec<String> = Vec::new();
                let mut impacted_scopes_seen: Vec<String> = Vec::new();
                let mut latest_failure_ts = contract_sess.timestamp_utc;
                let mut failing_ver_label: Option<String> = None;
                let mut downstream_churn_sum = 0.0_f32;

                for down_art in &self.artifacts {
                    if &down_art.artifact_id == contract_id {
                        continue;
                    }
                    let art_scopes = self.artifact_scopes(&down_art.artifact_id);
                    let matched_scope = art_scopes
                        .iter()
                        .copied()
                        .find(|sc| downstream_scopes.contains(sc));
                    let Some(scope_name) = matched_scope else {
                        continue;
                    };

                    let latest_down_sess = window[idx..]
                        .iter()
                        .rev()
                        .find(|s| s.touched_artifact_ids.contains(&down_art.artifact_id));

                    let linked_vers: Vec<&VerificationNode> = self
                        .verifications
                        .iter()
                        .filter(|v| v.linked_artifact_id == down_art.artifact_id)
                        .collect();

                    let mut is_impacted = false;
                    if let Some(ds) = latest_down_sess {
                        let passed_after = linked_vers.iter().any(|v| {
                            v.status == VerificationStatus::Passing
                                && v.last_run_at > ds.timestamp_utc
                        });
                        if !passed_after
                            && (ds.verification_outcome == InvariantStatus::BrokenConstraint
                                || (ds.verification_outcome == InvariantStatus::UnverifiedChurn
                                    && (ds.boundary_churn + ds.leaf_churn >= self.churn_threshold
                                        || ds.session_eta < 0.35)))
                        {
                            is_impacted = true;
                            latest_failure_ts = latest_failure_ts.max(ds.timestamp_utc);
                            downstream_churn_sum += ds.boundary_churn + ds.leaf_churn;
                        }
                    }

                    if !is_impacted {
                        let fail_ts = linked_vers
                            .iter()
                            .filter(|v| {
                                v.status == VerificationStatus::Failing
                                    && v.last_run_at >= contract_sess.timestamp_utc
                            })
                            .map(|v| v.last_run_at)
                            .max();
                        let has_high_churn = down_art.accumulated_churn >= self.churn_threshold
                            && down_art.last_touched_at >= contract_sess.timestamp_utc
                            && (linked_vers.is_empty()
                                || linked_vers
                                    .iter()
                                    .any(|v| v.status != VerificationStatus::Passing));
                        if fail_ts.is_some() || has_high_churn {
                            is_impacted = true;
                            downstream_churn_sum += down_art.accumulated_churn;
                            if let Some(ts) = fail_ts {
                                latest_failure_ts = latest_failure_ts.max(ts);
                            }
                            if has_high_churn {
                                latest_failure_ts = latest_failure_ts.max(down_art.last_touched_at);
                            }
                        }
                    }

                    if is_impacted {
                        if !impacted_downstream_ids.contains(&down_art.artifact_id) {
                            impacted_downstream_ids.push(down_art.artifact_id.clone());
                        }
                        let scope_owned = scope_name.to_string();
                        if !impacted_scopes_seen.contains(&scope_owned) {
                            impacted_scopes_seen.push(scope_owned);
                        }
                        if failing_ver_label.is_none() {
                            failing_ver_label = linked_vers
                                .iter()
                                .find(|v| v.status != VerificationStatus::Passing)
                                .map(|v| v.label.clone());
                        }
                    }
                }

                if impacted_downstream_ids.len() < 2 && impacted_scopes_seen.len() < 2 {
                    continue;
                }

                let reconciled_after = !contract_theses.is_empty()
                    && contract_theses.iter().all(|t| {
                        self.thesis_reconciled_at
                            .get(&t.thesis_id)
                            .is_some_and(|&ts| ts > latest_failure_ts)
                    });
                if reconciled_after {
                    continue;
                }

                let (implicated_thesis_id, thesis_crystallization_theta) =
                    Self::summarize_theses(&contract_theses);
                let intent_label = contract_art
                    .linked_intent_ids
                    .first()
                    .map(|iid| self.intent_label_or_id(iid))
                    .unwrap_or_else(|| {
                        if contract_sess.active_intent_id.is_empty() {
                            alloc::format!("Contract Stability: {}", contract_art.label)
                        } else {
                            self.intent_label_or_id(&contract_sess.active_intent_id)
                        }
                    });

                return Some(BottleneckSlice {
                    intent_label,
                    artifact_label: contract_art.label.clone(),
                    unverified_hours_or_churn: contract_art
                        .accumulated_churn
                        .max(contract_sess.boundary_churn + downstream_churn_sum),
                    broken_or_unrun_verification: failing_ver_label
                        .unwrap_or_else(|| "downstream_contract_verification".to_string()),
                    mean_convergence_eta: contract_art.mean_convergence_eta,
                    churn_signature: ChurnSignature::BoundaryShockwave {
                        source_contract_id: contract_id.clone(),
                        impacted_downstream_ids,
                    },
                    thesis_crystallization_theta,
                    implicated_thesis_id,
                });
            }
        }
        None
    }

    fn detect_oscillating_conflict(
        &self,
        window: &[SessionTrajectoryDelta],
    ) -> Option<BottleneckSlice> {
        let mut best: Option<(f32, &str, BottleneckSlice)> = None;

        for art in &self.artifacts {
            let touches: Vec<&SessionTrajectoryDelta> = window
                .iter()
                .filter(|s| {
                    !s.active_intent_id.is_empty()
                        && s.touched_artifact_ids.contains(&art.artifact_id)
                })
                .collect();
            if touches.len() < 3 {
                continue;
            }

            struct IntentRun<'a> {
                intent_id: &'a str,
                start_idx: usize,
                end_idx: usize,
            }
            let mut runs: Vec<IntentRun<'_>> = Vec::new();
            for (idx, s) in touches.iter().enumerate() {
                match runs.last_mut() {
                    Some(last) if last.intent_id == s.active_intent_id.as_str() => {
                        last.end_idx = idx;
                    }
                    _ => runs.push(IntentRun {
                        intent_id: s.active_intent_id.as_str(),
                        start_idx: idx,
                        end_idx: idx,
                    }),
                }
            }
            let Some(triple) = runs
                .windows(3)
                .rfind(|w| w[0].intent_id == w[2].intent_id && w[0].intent_id != w[1].intent_id)
            else {
                continue;
            };
            let intent_a = triple[0].intent_id;
            let intent_b = triple[1].intent_id;
            let triple_touches = &touches[triple[0].start_idx..=triple[2].end_idx];

            let has_boundary_churn = triple_touches.iter().any(|s| s.boundary_churn > 0.0);
            let has_verif_flip = triple_touches
                .windows(2)
                .any(|w| w[0].verification_outcome != w[1].verification_outcome);
            if !has_boundary_churn && !has_verif_flip {
                continue;
            }

            let (conflict_idx, conflict_ts) = touches
                .iter()
                .enumerate()
                .skip(triple[0].start_idx)
                .rfind(|(_, s)| {
                    s.boundary_churn > 0.0 || s.verification_outcome != InvariantStatus::Verified
                })
                .map(|(idx, s)| (idx, s.timestamp_utc))
                .unwrap_or_else(|| {
                    let idx = triple[2].start_idx;
                    (idx, touches[idx].timestamp_utc)
                });
            let linked_vers: Vec<&VerificationNode> = self
                .verifications
                .iter()
                .filter(|v| v.linked_artifact_id == art.artifact_id)
                .collect();
            let verified_by_later_delta = !linked_vers
                .iter()
                .any(|v| v.status == VerificationStatus::Failing)
                && touches[conflict_idx + 1..].iter().any(|s| {
                    s.verification_outcome == InvariantStatus::Verified && s.boundary_churn <= 0.0
                });
            if verified_by_later_delta
                || linked_vers
                    .iter()
                    .any(|v| v.status == VerificationStatus::Passing && v.last_run_at > conflict_ts)
            {
                continue;
            }

            let mut intent_ids_for_theses = art.linked_intent_ids.clone();
            for iid in [intent_a, intent_b] {
                if !intent_ids_for_theses.iter().any(|existing| existing == iid) {
                    intent_ids_for_theses.push(iid.to_string());
                }
            }
            let linked_theses =
                self.theses_for_artifact_or_intents(&art.artifact_id, &intent_ids_for_theses);
            if !linked_theses.is_empty()
                && linked_theses.iter().any(|t| {
                    self.thesis_reconciled_at
                        .get(&t.thesis_id)
                        .is_some_and(|&ts| ts > conflict_ts)
                })
            {
                continue;
            }

            let total_window_churn: f32 = touches
                .iter()
                .map(|s| s.boundary_churn + s.leaf_churn)
                .sum();
            let ver_label = linked_vers
                .iter()
                .find(|v| v.status != VerificationStatus::Passing)
                .map(|v| v.label.clone())
                .unwrap_or_else(|| "reconcile_shared_thesis_contract".to_string());
            let (implicated_thesis_id, thesis_crystallization_theta) =
                Self::summarize_theses(&linked_theses);

            let candidate = BottleneckSlice {
                intent_label: alloc::format!(
                    "{} <-> {}",
                    self.intent_label_or_id(intent_a),
                    self.intent_label_or_id(intent_b)
                ),
                artifact_label: art.label.clone(),
                unverified_hours_or_churn: art.accumulated_churn.max(total_window_churn),
                broken_or_unrun_verification: ver_label,
                mean_convergence_eta: art.mean_convergence_eta,
                churn_signature: ChurnSignature::OscillatingConflict {
                    conflicting_intent_a: intent_a.to_string(),
                    conflicting_intent_b: intent_b.to_string(),
                    contested_artifact_id: art.artifact_id.clone(),
                },
                thesis_crystallization_theta,
                implicated_thesis_id,
            };

            let score = candidate.unverified_hours_or_churn;
            match &best {
                Some((best_score, best_id, _))
                    if *best_score > score
                        || ((*best_score - score).abs() <= 1e-6
                            && *best_id >= art.artifact_id.as_str()) => {}
                _ => best = Some((score, art.artifact_id.as_str(), candidate)),
            }
        }

        best.map(|(_, _, slice)| slice)
    }

    /// Deterministically locates the highest-friction stall or epistemic conflict in Graph $C$:
    /// 1. Cross-project / upstream `ChurnSignature::BoundaryShockwave` across recent sessions;
    /// 2. Multi-feature alternating `ChurnSignature::OscillatingConflict` across recent sessions;
    /// 3. Unverified `ArtifactNode` churn exceeding $T_{\text{churn}}$ (`BlindDrift` or `LeafRefinement`);
    /// 4. Active deadline `IntentNode` with zero `ArtifactNode` convergence.
    pub fn slice_bottleneck(&self) -> Option<BottleneckSlice> {
        let window_start = self.trajectory_history.len().saturating_sub(16);
        let window = &self.trajectory_history[window_start..];

        if !window.is_empty() {
            if let Some(shockwave) = self.detect_boundary_shockwave(window) {
                return Some(shockwave);
            }
            if let Some(oscillation) = self.detect_oscillating_conflict(window) {
                return Some(oscillation);
            }
        }

        let mut best: Option<(f32, &str, BottleneckSlice)> = None;

        for art in &self.artifacts {
            if art.accumulated_churn < self.churn_threshold {
                continue;
            }
            if !art.linked_intent_ids.is_empty() {
                let resolved_intents: Vec<&IntentNode> = art
                    .linked_intent_ids
                    .iter()
                    .filter_map(|iid| self.intents.iter().find(|i| &i.intent_id == iid))
                    .collect();
                if !resolved_intents.is_empty()
                    && !resolved_intents
                        .iter()
                        .any(|i| i.lifecycle_state == IntentLifecycleState::ActiveCrucible)
                {
                    continue;
                }
            }
            let linked_vers: Vec<&VerificationNode> = self
                .verifications
                .iter()
                .filter(|v| v.linked_artifact_id == art.artifact_id)
                .collect();

            let unverified_ver = linked_vers.iter().copied().find(|v| {
                matches!(
                    v.status,
                    VerificationStatus::Untested | VerificationStatus::Failing
                )
            });

            if unverified_ver.is_none() && !linked_vers.is_empty() {
                continue;
            }

            let ver_label = unverified_ver
                .map(|v| v.label.clone())
                .unwrap_or_else(|| "unregistered_verification".to_string());

            let intent_label = art
                .linked_intent_ids
                .first()
                .map(|iid| {
                    self.intents
                        .iter()
                        .find(|i| &i.intent_id == iid)
                        .map(|i| i.label.clone())
                        .unwrap_or_else(|| iid.clone())
                })
                .unwrap_or_else(|| "Unlinked Intent".to_string());

            let linked_theses =
                self.theses_for_artifact_or_intents(&art.artifact_id, &art.linked_intent_ids);
            let has_verif_run = linked_vers
                .iter()
                .any(|v| v.last_run_at > 0 || v.status != VerificationStatus::Untested);
            let churn_signature = if !has_verif_run || linked_theses.is_empty() {
                ChurnSignature::BlindDrift
            } else {
                ChurnSignature::LeafRefinement
            };
            let (implicated_thesis_id, thesis_crystallization_theta) =
                Self::summarize_theses(&linked_theses);

            let friction_score = art.accumulated_churn * (1.0 - art.mean_convergence_eta + 0.1);
            let candidate = BottleneckSlice {
                intent_label,
                artifact_label: art.label.clone(),
                unverified_hours_or_churn: art.accumulated_churn,
                broken_or_unrun_verification: ver_label,
                mean_convergence_eta: art.mean_convergence_eta,
                churn_signature,
                thesis_crystallization_theta,
                implicated_thesis_id,
            };

            match &best {
                Some((best_score, best_id, _))
                    if *best_score > friction_score
                        || ((*best_score - friction_score).abs() <= 1e-6
                            && *best_id >= art.artifact_id.as_str()) => {}
                _ => best = Some((friction_score, art.artifact_id.as_str(), candidate)),
            }
        }

        if let Some((_, _, slice)) = best {
            return Some(slice);
        }

        // Check for an ActiveCrucible IntentNode whose deadline window is active with zero ArtifactNode convergence
        for intent in &self.intents {
            if !intent.deadline_window_active
                || intent.lifecycle_state != IntentLifecycleState::ActiveCrucible
            {
                continue;
            }
            let linked_arts: Vec<&ArtifactNode> = self
                .artifacts
                .iter()
                .filter(|a| a.linked_intent_ids.contains(&intent.intent_id))
                .collect();

            if linked_arts.is_empty() || linked_arts.iter().all(|a| a.mean_convergence_eta <= 1e-5)
            {
                let artifact_label = linked_arts
                    .first()
                    .map(|a| a.label.clone())
                    .unwrap_or_else(|| "unstarted_artifact".to_string());
                let linked_theses = self.theses_for_artifact_or_intents(
                    linked_arts
                        .first()
                        .map(|a| a.artifact_id.as_str())
                        .unwrap_or(""),
                    core::slice::from_ref(&intent.intent_id),
                );
                let (implicated_thesis_id, thesis_crystallization_theta) =
                    Self::summarize_theses(&linked_theses);
                return Some(BottleneckSlice {
                    intent_label: intent.label.clone(),
                    artifact_label,
                    unverified_hours_or_churn: 0.0,
                    broken_or_unrun_verification: "deadline_convergence_gate".to_string(),
                    mean_convergence_eta: 0.0,
                    churn_signature: ChurnSignature::BlindDrift,
                    thesis_crystallization_theta,
                    implicated_thesis_id,
                });
            }
        }

        None
    }

    /// Promotes a `Candidate` intent into `ActiveCrucible` via explicit user or Mod-03 action.
    pub fn promote_candidate(&mut self, intent_id: &str) -> bool {
        if let Some(intent) = self.intents.iter_mut().find(|i| i.intent_id == intent_id) {
            if matches!(
                intent.lifecycle_state,
                IntentLifecycleState::Candidate { .. }
            ) {
                intent.lifecycle_state = IntentLifecycleState::ActiveCrucible;
                return true;
            }
        }
        false
    }

    /// Discards a `Candidate` thought into `Pruned` so it never clutters active bottlenecks.
    pub fn prune_candidate(&mut self, intent_id: &str) -> bool {
        if let Some(intent) = self.intents.iter_mut().find(|i| i.intent_id == intent_id) {
            if matches!(
                intent.lifecycle_state,
                IntentLifecycleState::Candidate { .. }
            ) {
                intent.lifecycle_state = IntentLifecycleState::Pruned;
                return true;
            }
        }
        false
    }

    /// Returns unpromoted `Candidate` intents whose inferred age is at least `stale_after_secs`.
    pub fn stale_candidate_goals(&self, now_utc: u64, stale_after_secs: u64) -> Vec<&IntentNode> {
        self.intents
            .iter()
            .filter(|intent| match intent.lifecycle_state {
                IntentLifecycleState::Candidate {
                    inferred_at_utc, ..
                } => now_utc.saturating_sub(inferred_at_utc) >= stale_after_secs,
                _ => false,
            })
            .collect()
    }

    /// Distillation operator (`project_graph.distill_summary() -> ArenaTrajectorySummary`).
    ///
    /// - `Session` preserves all session artifacts and verifications so `Repository` tracks exact file churn.
    /// - `Repository`, `Project`, and `WorkEnvironment` strip leaf `InternalImplementation` artifacts
    ///   and export only active `IntentNode`s, `ThesisNode` invariants, `BoundaryContract`s, $\eta$,
    ///   $\Theta$, and dominant `ChurnSignature`.
    pub fn distill_summary(&self) -> ArenaTrajectorySummary {
        let arena_id = self.resolved_arena_id();
        let proxy_art_id = alloc::format!("arena:{arena_id}");
        let strip_leaf_artifacts = self.arena_scope != ArenaScope::Session;

        let leaf_ids: BTreeSet<&str> = if strip_leaf_artifacts {
            self.artifacts
                .iter()
                .filter(|a| a.role == ArtifactRole::InternalImplementation)
                .map(|a| a.artifact_id.as_str())
                .collect()
        } else {
            BTreeSet::new()
        };

        let exported_contracts: Vec<ArtifactNode> = if strip_leaf_artifacts {
            self.artifacts
                .iter()
                .filter(|a| a.role == ArtifactRole::BoundaryContract)
                .cloned()
                .collect()
        } else {
            self.artifacts.clone()
        };

        let exported_verifications: Vec<VerificationNode> = if strip_leaf_artifacts {
            Vec::new()
        } else {
            self.verifications.clone()
        };

        let active_intents: Vec<IntentNode> = self
            .intents
            .iter()
            .filter(|i| i.lifecycle_state == IntentLifecycleState::ActiveCrucible)
            .cloned()
            .collect();

        let exported_theses: Vec<ThesisNode> = self
            .theses
            .iter()
            .map(|t| {
                let mut cloned = t.clone();
                if strip_leaf_artifacts {
                    cloned
                        .linked_artifact_ids
                        .retain(|id| !leaf_ids.contains(id.as_str()));
                }
                cloned
            })
            .collect();

        let recent_trajectories: Vec<SessionTrajectoryDelta> = self
            .trajectory_history
            .iter()
            .map(|delta| {
                let mut mapped = delta.clone();
                if strip_leaf_artifacts {
                    let touched_leaf = mapped
                        .touched_artifact_ids
                        .iter()
                        .any(|id| leaf_ids.contains(id.as_str()));
                    mapped
                        .touched_artifact_ids
                        .retain(|id| !leaf_ids.contains(id.as_str()));
                    if (touched_leaf || mapped.touched_artifact_ids.is_empty())
                        && !mapped.touched_artifact_ids.contains(&proxy_art_id)
                    {
                        mapped.touched_artifact_ids.push(proxy_art_id.clone());
                    }
                }
                mapped
            })
            .collect();

        let unverified_churn_total = {
            let art_sum: f32 = self
                .artifacts
                .iter()
                .filter(|art| {
                    let linked_vers: Vec<&VerificationNode> = self
                        .verifications
                        .iter()
                        .filter(|v| v.linked_artifact_id == art.artifact_id)
                        .collect();
                    linked_vers.is_empty()
                        || linked_vers
                            .iter()
                            .any(|v| v.status != VerificationStatus::Passing)
                })
                .map(|art| art.accumulated_churn)
                .sum();
            if art_sum > 0.0 {
                art_sum
            } else {
                self.trajectory_history
                    .iter()
                    .filter(|d| d.verification_outcome != InvariantStatus::Verified)
                    .map(|d| d.boundary_churn + d.leaf_churn)
                    .sum()
            }
        };

        let has_failing_verification = self
            .verifications
            .iter()
            .any(|v| v.status == VerificationStatus::Failing)
            || self
                .trajectory_history
                .last()
                .is_some_and(|d| d.verification_outcome == InvariantStatus::BrokenConstraint);

        let last_timestamp_utc = self
            .trajectory_history
            .iter()
            .map(|d| d.timestamp_utc)
            .chain(self.artifacts.iter().map(|a| a.last_touched_at))
            .chain(self.verifications.iter().map(|v| v.last_run_at))
            .max()
            .unwrap_or(0);

        let active_bottleneck = self.slice_bottleneck();
        let dominant_churn_signature = active_bottleneck
            .as_ref()
            .map_or(ChurnSignature::LeafRefinement, |b| {
                b.churn_signature.clone()
            });

        let domain_category = self
            .domain_category
            .or_else(|| active_intents.first().map(|i| i.domain_slot));

        ArenaTrajectorySummary {
            arena_id,
            arena_scope: self.arena_scope,
            parent_arena_id: self.parent_arena_id.clone(),
            domain_category,
            scopes: self.scopes.clone(),
            active_intents,
            exported_theses,
            exported_contracts,
            exported_verifications,
            recent_trajectories,
            mean_convergence_eta: self.mean_convergence_eta(),
            mean_crystallization_theta: self.mean_crystallization_theta(),
            dominant_churn_signature,
            active_bottleneck,
            unverified_churn_total,
            has_failing_verification,
            last_timestamp_utc,
        }
    }

    /// Ingests an [`ArenaTrajectorySummary`] from a lower-level arena across the recursive
    /// `Session -> Repository -> Project -> WorkEnvironment` hierarchy.
    pub fn ingest_summary(&mut self, summary: &ArenaTrajectorySummary) {
        if self.arena_scope == ArenaScope::WorkEnvironment {
            self.ingest_summary_into_work_environment(summary);
            return;
        }

        if self.arena_scope == ArenaScope::Repository && summary.arena_scope == ArenaScope::Session
        {
            self.realize(&GraphDelta {
                upserted_scopes: summary.scopes.clone(),
                upserted_theses: summary.exported_theses.clone(),
                upserted_intents: summary.active_intents.clone(),
                upserted_artifacts: summary.exported_contracts.clone(),
                upserted_verifications: summary.exported_verifications.clone(),
                ..Default::default()
            });

            for delta in &summary.recent_trajectories {
                if self.trajectory_history.iter().any(|d| {
                    d.session_id == delta.session_id && d.timestamp_utc == delta.timestamp_utc
                }) {
                    continue;
                }
                self.record_session_delta(delta.clone());
            }

            for exported in &summary.exported_theses {
                if let Some(local) = self
                    .theses
                    .iter_mut()
                    .find(|t| t.thesis_id == exported.thesis_id)
                {
                    local.crystallization_score = exported.crystallization_score.clamp(0.0, 1.0);
                    local.contradiction_count = exported.contradiction_count;
                }
            }
            self.sort_and_trim_trajectory_history();
            return;
        }

        let proxy_art_id = alloc::format!("arena:{}", summary.arena_id);
        let proxy_ver_id = alloc::format!("ver:arena:{}", summary.arena_id);

        let mut upserted_scopes = summary.scopes.clone();
        if !upserted_scopes
            .iter()
            .any(|s| s.scope_id == summary.arena_id)
        {
            upserted_scopes.push(ProjectScopeNode {
                scope_id: summary.arena_id.clone(),
                upstream_contract_dependencies: Vec::new(),
            });
        }

        let mut upserted_artifacts = summary.exported_contracts.clone();
        let has_existing_proxy = self.artifacts.iter().any(|a| a.artifact_id == proxy_art_id);
        upserted_artifacts.push(ArtifactNode {
            artifact_id: proxy_art_id.clone(),
            label: summary.arena_id.clone(),
            linked_intent_ids: summary
                .active_intents
                .iter()
                .map(|i| i.intent_id.clone())
                .collect(),
            role: ArtifactRole::InternalImplementation,
            scope_id: Some(summary.arena_id.clone()),
            accumulated_churn: if !has_existing_proxy && summary.recent_trajectories.is_empty() {
                summary.unverified_churn_total
            } else {
                0.0
            },
            mean_convergence_eta: summary.mean_convergence_eta,
            last_touched_at: summary.last_timestamp_utc,
            ..Default::default()
        });

        let proxy_ver_status = if summary.has_failing_verification {
            VerificationStatus::Failing
        } else if summary.active_bottleneck.is_some() {
            VerificationStatus::Untested
        } else {
            VerificationStatus::Passing
        };

        self.realize(&GraphDelta {
            upserted_scopes,
            upserted_theses: summary.exported_theses.clone(),
            upserted_intents: summary.active_intents.clone(),
            upserted_artifacts,
            upserted_verifications: vec![VerificationNode {
                verification_id: proxy_ver_id,
                label: alloc::format!("{}_verification", summary.arena_id),
                linked_artifact_id: proxy_art_id.clone(),
                status: proxy_ver_status,
                last_run_at: summary.last_timestamp_utc,
                ..Default::default()
            }],
            ..Default::default()
        });

        if summary.recent_trajectories.is_empty() {
            if let Some(proxy) = self
                .artifacts
                .iter_mut()
                .find(|a| a.artifact_id == proxy_art_id)
            {
                proxy.accumulated_churn = summary.unverified_churn_total;
            }
        }

        let contract_ids: BTreeSet<String> = self
            .artifacts
            .iter()
            .filter(|a| a.role == ArtifactRole::BoundaryContract)
            .map(|a| a.artifact_id.clone())
            .collect();

        for delta in &summary.recent_trajectories {
            if self
                .trajectory_history
                .iter()
                .any(|d| d.session_id == delta.session_id && d.timestamp_utc == delta.timestamp_utc)
            {
                continue;
            }
            let mut mapped = delta.clone();
            let mut normalized_ids = Vec::new();
            for aid in &mapped.touched_artifact_ids {
                if contract_ids.contains(aid) {
                    if !normalized_ids.contains(aid) {
                        normalized_ids.push(aid.clone());
                    }
                } else if !normalized_ids.contains(&proxy_art_id) {
                    normalized_ids.push(proxy_art_id.clone());
                }
            }
            if normalized_ids.is_empty() {
                normalized_ids.push(proxy_art_id.clone());
            }
            mapped.touched_artifact_ids = normalized_ids;
            self.record_session_delta(mapped);
        }

        // Preserve child Theta / contradiction counts for theses owned by the ingested arena
        // so replaying recent_trajectories for shockwave detection does not double-count them.
        for exported in &summary.exported_theses {
            if exported.scope_id == summary.arena_id {
                if let Some(local) = self
                    .theses
                    .iter_mut()
                    .find(|t| t.thesis_id == exported.thesis_id)
                {
                    local.crystallization_score = exported.crystallization_score.clamp(0.0, 1.0);
                    local.contradiction_count = exported.contradiction_count;
                }
            }
        }

        self.sort_and_trim_trajectory_history();
    }

    fn ingest_summary_into_work_environment(&mut self, summary: &ArenaTrajectorySummary) {
        let proj_scope_id = summary.arena_id.clone();
        let proj_intent_id = alloc::format!("intent:{proj_scope_id}");
        let proj_art_id = alloc::format!("arena:{proj_scope_id}");
        let domain_slot = summary.domain_category.unwrap_or(DomainId::Architecture);

        let sanitized_theses: Vec<ThesisNode> = summary
            .exported_theses
            .iter()
            .map(|t| ThesisNode {
                thesis_id: t.thesis_id.clone(),
                scope_id: proj_scope_id.clone(),
                statement: t.statement.clone(),
                linked_intent_ids: vec![proj_intent_id.clone()],
                linked_artifact_ids: vec![
                    ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID.to_string(),
                    proj_art_id.clone(),
                ],
                contradiction_count: t.contradiction_count,
                crystallization_score: t.crystallization_score.clamp(0.0, 1.0),
            })
            .collect();

        let is_boundary_strain = summary.has_failing_verification
            || summary.unverified_churn_total >= self.churn_threshold
            || summary.domain_category == Some(DomainId::Overdrive)
            || matches!(
                summary.dominant_churn_signature,
                ChurnSignature::OscillatingConflict { .. }
                    | ChurnSignature::BoundaryShockwave { .. }
            );

        let theses_to_preserve: Vec<(String, f32, u32)> = if !is_boundary_strain {
            sanitized_theses
                .iter()
                .map(|t| {
                    (
                        t.thesis_id.clone(),
                        t.crystallization_score,
                        t.contradiction_count,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut upserted_artifacts = Vec::new();
        if !self
            .artifacts
            .iter()
            .any(|a| a.artifact_id == ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID)
        {
            upserted_artifacts.push(ArtifactNode {
                artifact_id: ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID.to_string(),
                label: "Work Environment Equilibrium".to_string(),
                role: ArtifactRole::BoundaryContract,
                scope_id: Some(self.resolved_arena_id()),
                ..Default::default()
            });
        }
        if !self.artifacts.iter().any(|a| a.artifact_id == proj_art_id) {
            upserted_artifacts.push(ArtifactNode {
                artifact_id: proj_art_id.clone(),
                label: proj_scope_id.clone(),
                linked_intent_ids: vec![proj_intent_id.clone()],
                role: ArtifactRole::BoundaryContract,
                scope_id: Some(proj_scope_id.clone()),
                ..Default::default()
            });
        }

        self.realize(&GraphDelta {
            upserted_scopes: vec![ProjectScopeNode {
                scope_id: proj_scope_id.clone(),
                upstream_contract_dependencies: Vec::new(),
            }],
            upserted_theses: sanitized_theses,
            upserted_intents: vec![IntentNode {
                intent_id: proj_intent_id.clone(),
                label: proj_scope_id.clone(),
                domain_slot,
                deadline_window_active: true,
                lifecycle_state: IntentLifecycleState::ActiveCrucible,
                ..Default::default()
            }],
            upserted_artifacts,
            ..Default::default()
        });

        if is_boundary_strain {
            for thesis in &mut self.theses {
                if !thesis
                    .linked_artifact_ids
                    .iter()
                    .any(|id| id == ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID)
                {
                    thesis
                        .linked_artifact_ids
                        .push(ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID.to_string());
                }
            }
        }

        let ts = if summary.last_timestamp_utc > 0 {
            summary.last_timestamp_utc
        } else {
            self.trajectory_history.len() as u64 + 1
        };
        let session_id = alloc::format!("env_rollup:{proj_scope_id}:{ts}");

        if !self
            .trajectory_history
            .iter()
            .any(|d| d.session_id == session_id)
        {
            let verification_outcome = if summary.has_failing_verification {
                InvariantStatus::BrokenConstraint
            } else if is_boundary_strain || summary.active_bottleneck.is_some() {
                InvariantStatus::UnverifiedChurn
            } else {
                InvariantStatus::Verified
            };

            self.record_session_delta(SessionTrajectoryDelta {
                session_id,
                timestamp_utc: ts,
                active_intent_id: proj_intent_id,
                touched_artifact_ids: vec![ENVIRONMENT_EQUILIBRIUM_CONTRACT_ID.to_string()],
                boundary_churn: if is_boundary_strain {
                    summary.unverified_churn_total.max(12.0)
                } else {
                    0.0
                },
                leaf_churn: if is_boundary_strain {
                    2.0
                } else {
                    summary.unverified_churn_total.max(8.0)
                },
                verification_outcome,
                session_eta: summary.mean_convergence_eta,
            });

            for (tid, score, contradictions) in theses_to_preserve {
                if let Some(t) = self.theses.iter_mut().find(|t| t.thesis_id == tid) {
                    t.crystallization_score = score;
                    t.contradiction_count = contradictions;
                }
            }
            self.sort_and_trim_trajectory_history();
        }
    }

    fn sort_and_trim_trajectory_history(&mut self) {
        self.trajectory_history.sort_by_key(|d| d.timestamp_utc);
        if self.trajectory_history.len() > MAX_TRAJECTORY_HISTORY {
            let excess = self.trajectory_history.len() - MAX_TRAJECTORY_HISTORY;
            self.trajectory_history.drain(..excess);
        }
    }

    /// Computes a deterministic 32-byte `#![no_std]` state digest over Graph $C$.
    pub fn compute_state_hash(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let mut h0: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h1: u64 = 0x8422_2325_cbf2_9ce4;
        let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut h3: u64 = 0xbf58_476d_1ce4_e5b9;

        let mut feed = |bytes: &[u8]| {
            for &b in bytes {
                h0 = (h0 ^ (b as u64)).wrapping_mul(0x0000_0100_0000_01b3);
                h1 = (h1 ^ (b as u64).wrapping_add(17)).wrapping_mul(0x0000_0100_0000_01b3);
                h2 = (h2 ^ (b as u64).wrapping_add(31)).wrapping_mul(0x0000_0100_0000_01b3);
                h3 = (h3 ^ (b as u64).wrapping_add(47)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        };

        feed(&[self.arena_scope.level()]);
        feed(self.arena_id.as_bytes());
        if let Some(ref pid) = self.parent_arena_id {
            feed(pid.as_bytes());
        }
        for scope in &self.scopes {
            feed(scope.scope_id.as_bytes());
            for dep in &scope.upstream_contract_dependencies {
                feed(dep.as_bytes());
            }
        }
        for thesis in &self.theses {
            feed(thesis.thesis_id.as_bytes());
            feed(thesis.scope_id.as_bytes());
            feed(thesis.statement.as_bytes());
            feed(&thesis.contradiction_count.to_le_bytes());
            feed(&thesis.crystallization_score.to_bits().to_le_bytes());
        }
        for intent in &self.intents {
            feed(intent.intent_id.as_bytes());
            feed(intent.label.as_bytes());
            feed(intent.domain_slot.as_str().as_bytes());
        }
        for art in &self.artifacts {
            feed(art.artifact_id.as_bytes());
            feed(&[art.role as u8]);
            if let Some(ref sid) = art.scope_id {
                feed(sid.as_bytes());
            }
            feed(&art.accumulated_churn.to_bits().to_le_bytes());
            feed(&art.mean_convergence_eta.to_bits().to_le_bytes());
            feed(&art.last_touched_at.to_le_bytes());
        }
        for ver in &self.verifications {
            feed(ver.verification_id.as_bytes());
            feed(&[ver.status as u8]);
            feed(&ver.last_run_at.to_le_bytes());
        }
        for step in &self.trajectory_history {
            feed(step.session_id.as_bytes());
            feed(&step.timestamp_utc.to_le_bytes());
            feed(step.active_intent_id.as_bytes());
            feed(&[step.verification_outcome as u8]);
        }
        for (thesis_id, reconciled_ts) in &self.thesis_reconciled_at {
            feed(thesis_id.as_bytes());
            feed(&reconciled_ts.to_le_bytes());
        }

        out[0..8].copy_from_slice(&h0.to_le_bytes());
        out[8..16].copy_from_slice(&h1.to_le_bytes());
        out[16..24].copy_from_slice(&h2.to_le_bytes());
        out[24..32].copy_from_slice(&h3.to_le_bytes());
        out
    }
}

/// Active short-term session posture (`ARCHITECTURE.md` & `mod-02-kinetic-baseline`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MirrorState {
    #[serde(rename = "IDLE")]
    Idle,
    #[serde(rename = "WORKING")]
    Working,
    #[serde(rename = "DISTRACTED")]
    Distracted,
    #[serde(rename = "RESTING")]
    Resting,
    #[serde(rename = "SANCTUARY")]
    Sanctuary,
    #[serde(rename = "RESONANCE")]
    Resonance,
    #[serde(rename = "DORMANT_HIBERNATION")]
    DormantHibernation,
}

impl MirrorState {
    /// Compact wire discriminant (`0..=6`) for fixed-width continuity frames.
    #[inline]
    pub const fn code(self) -> u8 {
        match self {
            MirrorState::Idle => 0,
            MirrorState::Working => 1,
            MirrorState::Distracted => 2,
            MirrorState::Resting => 3,
            MirrorState::Sanctuary => 4,
            MirrorState::Resonance => 5,
            MirrorState::DormantHibernation => 6,
        }
    }

    /// Decodes a compact wire discriminant (`0..=6`) back into [`MirrorState`].
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(MirrorState::Idle),
            1 => Some(MirrorState::Working),
            2 => Some(MirrorState::Distracted),
            3 => Some(MirrorState::Resting),
            4 => Some(MirrorState::Sanctuary),
            5 => Some(MirrorState::Resonance),
            6 => Some(MirrorState::DormantHibernation),
            _ => None,
        }
    }
}

/// Normalized behavioral posture axes (`Preservation`, `Adaptation`, `Override`, `Unbound`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PostureAxis {
    Preservation,
    Adaptation,
    Override,
    Unbound,
}

impl PostureAxis {
    pub const ALL: [PostureAxis; 4] = [
        PostureAxis::Preservation,
        PostureAxis::Adaptation,
        PostureAxis::Override,
        PostureAxis::Unbound,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            PostureAxis::Preservation => "Preservation",
            PostureAxis::Adaptation => "Adaptation",
            PostureAxis::Override => "Override",
            PostureAxis::Unbound => "Unbound",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "Preservation" => Some(PostureAxis::Preservation),
            "Adaptation" => Some(PostureAxis::Adaptation),
            "Override" => Some(PostureAxis::Override),
            "Unbound" => Some(PostureAxis::Unbound),
            _ => None,
        }
    }
}

/// L1 normalizes a posture vector map so weights across the 4 axes are non-negative and sum to `1.0`.
pub fn normalize_posture_vector(map: &mut BTreeMap<PostureAxis, f64>) {
    for axis in PostureAxis::ALL {
        let entry = map.entry(axis).or_insert(0.0);
        if *entry < 0.0 || entry.is_nan() {
            *entry = 0.0;
        }
    }
    let sum: f64 = PostureAxis::ALL
        .iter()
        .map(|a| map.get(a).copied().unwrap_or(0.0))
        .sum();
    if sum <= f64::EPSILON {
        for axis in PostureAxis::ALL {
            map.insert(axis, 0.25);
        }
    } else {
        for axis in PostureAxis::ALL {
            if let Some(val) = map.get_mut(&axis) {
                *val /= sum;
            }
        }
    }
}

/// Fixed number of canonical behavioral polarity axes (`MAX_POLARITY_AXES = 7`).
pub const MAX_POLARITY_AXES: usize = 7;

/// Threshold below which a polarity score is classified as an active Vice.
pub const POLARITY_ACTIVE_VICE_THRESHOLD: f32 = -0.35;

/// Threshold above which a polarity score indicates Virtue mastery.
pub const POLARITY_VIRTUE_MASTERY_THRESHOLD: f32 = 0.50;

/// Threshold required across a Crucible window to awaken the locked Virtue.
pub const CRUCIBLE_VIRTUE_AWAKENING_THRESHOLD: f32 = 0.40;

/// Universal Virtue <-> Vice behavioral polarities evaluated in [-1.0 (Vice) .. +1.0 (Virtue)].
#[repr(u8)]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BehavioralPolarity {
    /// Confronting high-friction BottleneckSlices vs. semantic avoidance.
    ValorVsAvoidance = 0,
    /// Boundary/recovery preservation vs. high-fatigue nocturnal override.
    TemperanceVsRecklessness = 1,
    /// Essential convergence (high eta + verified) vs. unverified churn.
    DiscernmentVsThrashing = 2,
    /// Honoring Socratic TrialCommitments vs. post-probe drift/excuses.
    IntegrityVsRationalization = 3,
    /// Clean session completions vs. chronic aborts/context-switching.
    ConstancyVsVolatility = 4,
    /// Timely re-engagement after BrokenConstraint vs. multi-day collapse.
    ResilienceVsDespair = 5,
    /// Cross-domain/shadow equilibrium vs. extreme single-domain skew.
    SynergyVsObsession = 6,
}

impl BehavioralPolarity {
    pub const ALL: [BehavioralPolarity; MAX_POLARITY_AXES] = [
        BehavioralPolarity::ValorVsAvoidance,
        BehavioralPolarity::TemperanceVsRecklessness,
        BehavioralPolarity::DiscernmentVsThrashing,
        BehavioralPolarity::IntegrityVsRationalization,
        BehavioralPolarity::ConstancyVsVolatility,
        BehavioralPolarity::ResilienceVsDespair,
        BehavioralPolarity::SynergyVsObsession,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[inline]
    pub const fn bit(self) -> u8 {
        1u8 << (self as u8)
    }

    #[inline]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(BehavioralPolarity::ValorVsAvoidance),
            1 => Some(BehavioralPolarity::TemperanceVsRecklessness),
            2 => Some(BehavioralPolarity::DiscernmentVsThrashing),
            3 => Some(BehavioralPolarity::IntegrityVsRationalization),
            4 => Some(BehavioralPolarity::ConstancyVsVolatility),
            5 => Some(BehavioralPolarity::ResilienceVsDespair),
            6 => Some(BehavioralPolarity::SynergyVsObsession),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            BehavioralPolarity::ValorVsAvoidance => "ValorVsAvoidance",
            BehavioralPolarity::TemperanceVsRecklessness => "TemperanceVsRecklessness",
            BehavioralPolarity::DiscernmentVsThrashing => "DiscernmentVsThrashing",
            BehavioralPolarity::IntegrityVsRationalization => "IntegrityVsRationalization",
            BehavioralPolarity::ConstancyVsVolatility => "ConstancyVsVolatility",
            BehavioralPolarity::ResilienceVsDespair => "ResilienceVsDespair",
            BehavioralPolarity::SynergyVsObsession => "SynergyVsObsession",
        }
    }

    /// Maps a [`BehavioralPolarity`] axis to its canonical fallback [`DomainId`].
    #[inline]
    pub const fn default_domain(self) -> DomainId {
        match self {
            BehavioralPolarity::TemperanceVsRecklessness => DomainId::Overdrive,
            BehavioralPolarity::DiscernmentVsThrashing => DomainId::Verification,
            BehavioralPolarity::ValorVsAvoidance
            | BehavioralPolarity::IntegrityVsRationalization
            | BehavioralPolarity::ConstancyVsVolatility => DomainId::Architecture,
            BehavioralPolarity::ResilienceVsDespair | BehavioralPolarity::SynergyVsObsession => {
                DomainId::Recovery
            }
        }
    }

    /// Resolves `dominant_vice` via deterministic `argmin(polarity_scores)`.
    pub fn argmin(scores: &[f32; MAX_POLARITY_AXES]) -> Self {
        let mut best_axis = BehavioralPolarity::ValorVsAvoidance;
        let mut best_score = scores[0];
        for axis in BehavioralPolarity::ALL.into_iter().skip(1) {
            let val = scores[axis.index()];
            if val < best_score {
                best_score = val;
                best_axis = axis;
            }
        }
        best_axis
    }

    /// Resolves `dominant_virtue` via deterministic `argmax(polarity_scores)`.
    pub fn argmax(scores: &[f32; MAX_POLARITY_AXES]) -> Self {
        let mut best_axis = BehavioralPolarity::ValorVsAvoidance;
        let mut best_score = scores[0];
        for axis in BehavioralPolarity::ALL.into_iter().skip(1) {
            let val = scores[axis.index()];
            if val > best_score {
                best_score = val;
                best_axis = axis;
            }
        }
        best_axis
    }
}

/// Concrete Graph $C$ commitment chosen at Turn 3 of Socratic Communion (`mod-03` & `mod-04`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[allow(non_camel_case_types)]
pub enum TrialCommitmentType {
    #[default]
    Verify_Slice_Now,
    Cut_Scope_Intent,
    Declare_Exploratory_Override,
    Enter_Sanctuary,
}

impl Zeroize for TrialCommitmentType {
    fn zeroize(&mut self) {
        *self = Self::Verify_Slice_Now;
    }
}

impl TrialCommitmentType {
    pub const fn as_str(&self) -> &'static str {
        match self {
            TrialCommitmentType::Verify_Slice_Now => "[Verify_Slice_Now]",
            TrialCommitmentType::Cut_Scope_Intent => "[Cut_Scope_Intent]",
            TrialCommitmentType::Declare_Exploratory_Override => "[Declare_Exploratory_Override]",
            TrialCommitmentType::Enter_Sanctuary => "[Enter_Sanctuary]",
        }
    }
}

/// Origin channel that initialized an [`OathDeclaration`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OathSource {
    /// Parsed from freeform note; awaits 1-click Artifact Echo confirmation.
    LogCandidate,
    /// Parsed with explicit shorthand (e.g., `#oath`, `#crucible`, or `"I swear..."`).
    LogExplicit,
    /// Crystallized directly from `UserInitiated` 3-Turn Communion.
    CommunionTurn3,
    /// Accepted after symbiote challenged a 3-day vice slip.
    EntityProposed,
}

/// Concrete evaluation rule defining how a declared Crucible is won (`Crest_Awakened`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum CrucibleWinCondition {
    /// Concrete milestone: e.g., 3 verified blocks with `eta >= 0.60` and 0 boundary overrides.
    VerifiedBlockQuota {
        required_blocks: u8,
        min_eta: f32,
        max_overrides: u8,
    },
    /// Legacy/sustained polarity check.
    SustainPolarity { min_score: f32 },
}

impl Default for CrucibleWinCondition {
    fn default() -> Self {
        Self::VerifiedBlockQuota {
            required_blocks: 3,
            min_eta: 0.60,
            max_overrides: 0,
        }
    }
}

/// Shared contract emitted by both `Mod-01` (log parsing) and `Mod-03` (Turn-3 crystallization)
/// into deterministic `Mod-02` [`CrucibleWindow`] evaluation.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OathDeclaration {
    pub oath_id: Uuid,
    pub milestone_label: String,
    pub verbatim_excerpt: String,
    pub target_polarity: BehavioralPolarity,
    pub duration_hours: u32,
    pub win_condition: CrucibleWinCondition,
    pub source: OathSource,
    pub declared_at_utc: u64,
}

/// Active declared Crucible trial window (`mod-02-kinetic-baseline`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CrucibleWindow {
    pub crucible_id: String,
    pub target_polarity: BehavioralPolarity,
    pub starts_at: i64,
    pub ends_at: i64,
    pub vice_violations: u32,
    pub completed: bool,
    #[serde(default)]
    pub target_slice: Option<BottleneckSlice>,
    #[serde(default)]
    pub post_commitment_mean_eta: Option<f32>,
    #[serde(default)]
    pub verification_resolved: bool,
    #[serde(default)]
    pub thrash_violations: u32,
    #[serde(default)]
    pub min_polarity_score_observed: Option<f32>,
    #[serde(default)]
    pub oath: Option<OathDeclaration>,
    #[serde(default)]
    pub win_condition: Option<CrucibleWinCondition>,
    #[serde(default)]
    pub verified_blocks_completed: u8,
    #[serde(default)]
    pub vice_or_thrash_violations: u8,
    #[serde(default)]
    pub observed_block_eta_sum: f32,
    #[serde(default)]
    pub observed_block_count: u16,
}

impl Default for CrucibleWindow {
    fn default() -> Self {
        Self {
            crucible_id: String::new(),
            target_polarity: BehavioralPolarity::ValorVsAvoidance,
            starts_at: 0,
            ends_at: 0,
            vice_violations: 0,
            completed: false,
            target_slice: None,
            post_commitment_mean_eta: None,
            verification_resolved: false,
            thrash_violations: 0,
            min_polarity_score_observed: None,
            oath: None,
            win_condition: None,
            verified_blocks_completed: 0,
            vice_or_thrash_violations: 0,
            observed_block_eta_sum: 0.0,
            observed_block_count: 0,
        }
    }
}

impl CrucibleWindow {
    /// Initializes a concrete `CrucibleWindow` from an [`OathDeclaration`].
    pub fn from_oath(oath: OathDeclaration) -> Self {
        let starts_at = oath.declared_at_utc as i64;
        let duration_secs = i64::from(oath.duration_hours.max(1)).saturating_mul(3600);
        let ends_at = starts_at.saturating_add(duration_secs);
        let win_condition = Some(oath.win_condition.clone());
        Self {
            crucible_id: alloc::format!("oath-{}", oath.oath_id),
            target_polarity: oath.target_polarity,
            starts_at,
            ends_at,
            win_condition,
            oath: Some(oath),
            ..Default::default()
        }
    }

    /// Initializes a concrete `CrucibleWindow` from an [`OathDeclaration`], anchoring
    /// `declared_at_utc` to `now_ts` when the oath originated without a wall-clock timestamp.
    pub fn from_oath_at(mut oath: OathDeclaration, now_ts: i64) -> Self {
        if oath.declared_at_utc == 0 && now_ts > 0 {
            oath.declared_at_utc = now_ts as u64;
        }
        Self::from_oath(oath)
    }

    /// Returns the combined violation count used by `Corrupted_Evolution` and proximity warnings.
    pub fn effective_violations(&self) -> u8 {
        let legacy_vice = self.vice_violations.min(u32::from(u8::MAX)) as u8;
        let legacy_thrash = self.thrash_violations.min(u32::from(u8::MAX)) as u8;
        self.vice_or_thrash_violations
            .max(legacy_vice)
            .max(legacy_thrash)
    }

    /// Records a vice/thrash violation inside the active Crucible window.
    pub fn record_violation(&mut self) {
        self.vice_or_thrash_violations = self.vice_or_thrash_violations.saturating_add(1);
        self.vice_violations = self.vice_violations.saturating_add(1);
    }

    /// Records a verified execution block against the Crucible's quota and mean `eta`.
    pub fn record_verified_block(&mut self, effective_eta: f32) {
        self.observed_block_eta_sum += effective_eta;
        self.observed_block_count = self.observed_block_count.saturating_add(1);
        self.post_commitment_mean_eta =
            Some(self.observed_block_eta_sum / (self.observed_block_count as f32));

        let (required_blocks, min_eta) = match &self.win_condition {
            Some(CrucibleWinCondition::VerifiedBlockQuota {
                required_blocks,
                min_eta,
                ..
            }) => (*required_blocks, *min_eta),
            _ => (3, 0.60),
        };
        if effective_eta >= min_eta {
            self.verified_blocks_completed = self.verified_blocks_completed.saturating_add(1);
            if self.verified_blocks_completed >= required_blocks {
                self.verification_resolved = true;
            }
        }
    }

    /// Records an unverified work block into the post-commitment mean `eta` accumulator.
    pub fn record_unverified_block(&mut self, effective_eta: f32) {
        self.observed_block_eta_sum += effective_eta;
        self.observed_block_count = self.observed_block_count.saturating_add(1);
        self.post_commitment_mean_eta =
            Some(self.observed_block_eta_sum / (self.observed_block_count as f32));
    }

    /// Records an observed score along `target_polarity` during the active Crucible window.
    pub fn observe_polarity_score(&mut self, score: f32) {
        self.min_polarity_score_observed = Some(match self.min_polarity_score_observed {
            Some(prev) => prev.min(score),
            None => score,
        });
    }
}

/// Category of ambiguity emitted by Layer 1B reconciliation or candidate aging for `Mod-03` resolution.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum AmbiguityKind {
    PotentialDoubleCountEdit,
    VagueDurationOrDomain,
    StaleCandidateGoal,
    CandidateOathConfirmation(OathDeclaration),
}

/// Pending clarification surface between Layer 1B ingestion (`mod-01`) / aging (`mod-02`) and `Mod-03`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AmbiguityConflict {
    pub conflict_id: Uuid,
    pub existing_claim_summary: String,
    pub incoming_raw_excerpt: String,
    pub candidate_category: CanonicalActivityCategory,
    pub conflict_kind: AmbiguityKind,
}
