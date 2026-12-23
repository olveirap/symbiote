//! Module 06: Abstract Exocortex Manifold & Arena Governance (`mod-06-exocortex-manifold`).
//!
//! - **Layer 6A (`kernel`)**: Domain-agnostic [`ExocortexKernel`] synthesizing [`ExocortexDirective`]
//!   from `IntentExecutionGraph` ($C$) and optional read-only [`SymbioteLeaseView`].
//! - **Layer 6B (`drivers`)**: Pluggable [`ExocortexDriver`] implementation for Workstation MCP.
//! - **3-Ring Interposer (`interposer`)**: [`EnvInterposer`] unifying Ring 1 (MCP + `active_lens.md`),
//!   Ring 2 (`$PATH` shims with `[EXOCORTEX GATE]` stderr, `git commit` veto, and auto-unlock on passing tests),
//!   and Ring 3 (passive `notify` FS watcher + OS read-only locks with `.symbiote/permission_lease.json`).
//! - **Host (`host`)**: [`ExocortexHost`] multiplexer and [`ExocortexInspectionReport`].

//! - **Continuity Bridge (`continuity_bridge` & `visual_codec`)**: Cryptographic Workstation
//!   Pacing Calibration & Session Lease Migration (`mod-06b-session-continuity`).

pub mod continuity_bridge;
pub mod drivers;
pub mod federation;
pub mod fs_locks;
pub mod host;
pub mod interposer;
pub mod ipc;
pub mod kernel;
pub mod theory_projection;
pub mod projections_bridge;
pub mod visual_codec;

pub use continuity_bridge::SessionContinuityBridge;
pub use drivers::{
    ArtifactLease, DriverInspectionSummary, ExocortexDriver, ExocortexError, McpRequest,
    McpResponse, RealizeReceipt, WorkstationArenaDriver, RESOURCE_ACTIVE_LENS,
    RESOURCE_COMPONENT_THEORIES, RESOURCE_FEDERATED_ALIGNMENT, RESOURCE_GRAPH_BOTTLENECK,
};
pub use federation::*;
pub use fs_locks::*;
pub use host::{ExocortexHost, ExocortexInspectionReport};
pub use interposer::{
    execute_shim, install_path_shims, EnvInterposer, PassiveFsWatcher, ShimExecutionResult,
    EXOCORTEX_GATE_PREFIX, SHIM_VETO_EXIT_CODE,
};
pub use ipc::*;
pub use kernel::{
    ActionKind, ActionVerdict, ActorActionProposal, ClearanceGate, ExocortexConfig,
    ExocortexDirective, ExocortexKernel, HaltReason, OperatingMode, PacingEnvelope,
    SymbioteLeaseView,
};
pub use theory_projection::{
    find_violated_company_thesis, project_agent_delta, project_agent_delta_with_profile,
    synthesize_tension_card, PrimitiveTensionCard, ProjectionSummary, TheoryProjectionCoords,
    TheoryProjectionSidecar, DEFAULT_PROJECTION_MODEL_VERSION,
};
pub use projections_bridge::{ingest_projection_report_into_graph, ProjectionIngestOutcome};
pub use visual_codec::{
    VisualContinuityCodec, CALIBRATION_BADGE_GRID_DIM, CALIBRATION_BADGE_PNG_DIM,
    CONTINUITY_BASE64URL_LEN, CONTINUITY_URI_PREFIX,
};

/// Proposes, verifies via [`symbiote_core::CommitAuthority`], and commits a [`symbiote_core::GraphDelta`].
pub fn commit_graph_delta(
    graph: &mut symbiote_core::IntentExecutionGraph,
    proposer_id: &str,
    now_utc: u64,
    delta: symbiote_core::GraphDelta,
) -> Result<[u8; 32], ExocortexError> {
    let candidate = symbiote_core::CandidateGraphDelta::new(proposer_id, now_utc, delta)
        .with_expected_parent(graph.canonical_symbolic_digest());
    let verified = symbiote_core::CommitAuthority::verify(graph, candidate, now_utc)
        .map_err(|e| ExocortexError::IoError(format!("CommitAuthority rejected delta: {e:?}")))?;
    graph
        .commit(verified)
        .map_err(|e| ExocortexError::IoError(format!("Graph commit rejected delta: {e:?}")))
}
