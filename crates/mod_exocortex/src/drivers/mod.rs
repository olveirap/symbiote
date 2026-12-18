//! Layer 6B: Pluggable Arena Drivers (`mod-06-exocortex-manifold`).
//!
//! Each [`ExocortexDriver`] translates abstract Layer 6A [`ExocortexDirective`]s into
//! arena-native physics/protocols ($\text{realize}(C) \to A$) and drains corroborated
//! [`IngestEnvelope`] observations back into `Mod-01` ($\text{rehydrate}(A) \to C$).

pub mod comms_cloud;
pub mod embodied_rig;
pub mod workstation_mcp;

pub use comms_cloud::{CommsCloudArenaDriver, OutboundMessageProposal};
pub use embodied_rig::{EmbodiedHardwareArenaDriver, KinematicSafetyEnvelope};
pub use workstation_mcp::{
    ArtifactLease, McpRequest, McpResponse, WorkstationArenaDriver, RESOURCE_ACTIVE_LENS,
    RESOURCE_COMPONENT_THEORIES, RESOURCE_FEDERATED_ALIGNMENT, RESOURCE_GRAPH_BOTTLENECK,
};

use serde::{Deserialize, Serialize};
use symbiote_core::{IngestEnvelope, IntentExecutionGraph};

use crate::kernel::{ActionVerdict, ActorActionProposal, ExocortexDirective};

/// Receipt returned after a driver realizes a directive into its arena.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RealizeReceipt {
    pub driver_id: String,
    pub directive_seq: u64,
    pub summary: String,
}

/// Read-only status snapshot of a driver for [`crate::host::ExocortexInspectionReport`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DriverInspectionSummary {
    pub driver_id: String,
    pub status_line: String,
    pub pending_envelopes: usize,
}

/// Errors emitted by Layer 6B arena drivers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExocortexError {
    IoError(String),
}

impl std::fmt::Display for ExocortexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExocortexError::IoError(msg) => write!(f, "Exocortex I/O error: {msg}"),
        }
    }
}

impl std::error::Error for ExocortexError {}

/// Pluggable Layer 6B Arena Driver contract.
pub trait ExocortexDriver: Send + Sync {
    fn driver_id(&self) -> &'static str;

    /// Projects the active [`ExocortexDirective`] into the external arena ($\text{realize}(C) \to A$).
    fn realize_directive(
        &mut self,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> Result<RealizeReceipt, ExocortexError>;

    /// Intercepts an actor's pre-execution proposal against the active directive.
    fn on_actor_proposal(
        &mut self,
        proposal: &ActorActionProposal,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> ActionVerdict;

    /// Drains corroborated observations and proofs back toward `Mod-01` ($\text{rehydrate}(A) \to C$).
    fn drain_ingest_envelopes(&mut self, now_utc: u64) -> Vec<IngestEnvelope>;

    /// Returns a read-only summary for the CLI/host inspector.
    fn inspection_summary(&self) -> DriverInspectionSummary;
}
