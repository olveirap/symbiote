//! Module 06: Abstract Exocortex Manifold & Arena Governance (`mod-06-exocortex-manifold`).
//!
//! - **Layer 6A (`kernel`)**: Domain-agnostic [`ExocortexKernel`] synthesizing [`ExocortexDirective`]
//!   from `IntentExecutionGraph` ($C$) and optional read-only [`SymbioteLeaseView`].
//! - **Layer 6B (`drivers`)**: Pluggable [`ExocortexDriver`] implementations for Workstation MCP,
//!   Comms Cloud, and Embodied Hardware rigs.
//! - **Host (`host`)**: [`ExocortexHost`] multiplexer and [`ExocortexInspectionReport`].

//! - **Continuity Bridge (`continuity_bridge` & `visual_codec`)**: Cryptographic Workstation
//!   Pacing Calibration & Session Lease Migration (`mod-06b-session-continuity`).

pub mod continuity_bridge;
pub mod drivers;
pub mod federation;
pub mod fs_locks;
pub mod host;
pub mod kernel;
pub mod visual_codec;

pub use continuity_bridge::SessionContinuityBridge;
pub use drivers::{
    ArtifactLease, CommsCloudArenaDriver, DriverInspectionSummary, EmbodiedHardwareArenaDriver,
    ExocortexDriver, ExocortexError, KinematicSafetyEnvelope, McpRequest, McpResponse,
    OutboundMessageProposal, RealizeReceipt, WorkstationArenaDriver, RESOURCE_ACTIVE_LENS,
    RESOURCE_COMPONENT_THEORIES, RESOURCE_FEDERATED_ALIGNMENT, RESOURCE_GRAPH_BOTTLENECK,
};
pub use federation::*;
pub use fs_locks::*;
pub use host::{ExocortexHost, ExocortexInspectionReport};
pub use kernel::{
    ActionKind, ActionVerdict, ActorActionProposal, ClearanceGate, ExocortexConfig,
    ExocortexDirective, ExocortexKernel, HaltReason, OperatingMode, PacingEnvelope,
    SymbioteLeaseView,
};
pub use visual_codec::{
    VisualContinuityCodec, CALIBRATION_BADGE_GRID_DIM, CALIBRATION_BADGE_PNG_DIM,
    CONTINUITY_BASE64URL_LEN, CONTINUITY_URI_PREFIX,
};
