//! `ExocortexHost` multiplexer and read-only `ExocortexInspectionReport`.

use mod_sensory_ingest::{
    default_ignore_globs, DailyClaimLedger, IpcIngestServer, ProofVerifier,
    DEFAULT_PROOF_MAX_AGE_SECS,
};
use serde::{Deserialize, Serialize};
use symbiote_core::{
    BottleneckSlice, ChurnSignature, EnvelopePayload, IngestEnvelope, IngestError,
    IntentExecutionGraph, TelemetrySignal,
};

use crate::drivers::{
    CommsCloudArenaDriver, DriverInspectionSummary, EmbodiedHardwareArenaDriver, ExocortexDriver,
    ExocortexError, McpRequest, McpResponse, RealizeReceipt, WorkstationArenaDriver,
};
use crate::federation::{FederatedAlignmentReport, FederatedConsensusEngine};
use crate::kernel::{
    ActionVerdict, ActorActionProposal, ClearanceGate, ExocortexConfig, ExocortexDirective,
    ExocortexKernel, OperatingMode, PacingEnvelope, SymbioteLeaseView,
};

/// Read-only inspection snapshot emitted by `ExocortexHost`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExocortexInspectionReport {
    pub directive_seq: u64,
    pub operating_mode: OperatingMode,
    pub clearance_gate: ClearanceGate,
    pub pacing: PacingEnvelope,
    pub convergence_ema: f32,
    #[serde(default)]
    pub mean_crystallization_theta: f32,
    #[serde(default)]
    pub dominant_churn_signature: ChurnSignature,
    #[serde(default)]
    pub active_bottleneck: Option<BottleneckSlice>,
    pub projected_context_markdown: String,
    pub drivers: Vec<DriverInspectionSummary>,
    #[serde(default)]
    pub federated_report: Option<FederatedAlignmentReport>,
}

/// Multiplexes Layer 6A (`ExocortexKernel`) across all Layer 6B Arena Drivers.
pub struct ExocortexHost {
    pub kernel: ExocortexKernel,
    pub workstation: WorkstationArenaDriver,
    pub comms: CommsCloudArenaDriver,
    pub embodied: EmbodiedHardwareArenaDriver,
    pub federation: FederatedConsensusEngine,
    pub last_directive: Option<ExocortexDirective>,
    pub last_federated_report: Option<FederatedAlignmentReport>,
}

impl Default for ExocortexHost {
    fn default() -> Self {
        Self::new(ExocortexConfig::default(), WorkstationArenaDriver::in_memory())
    }
}

impl ExocortexHost {
    pub fn new(config: ExocortexConfig, workstation: WorkstationArenaDriver) -> Self {
        Self {
            kernel: ExocortexKernel::new(config),
            workstation,
            comms: CommsCloudArenaDriver::new(),
            embodied: EmbodiedHardwareArenaDriver::new(),
            federation: FederatedConsensusEngine::new(),
            last_directive: None,
            last_federated_report: None,
        }
    }

    /// Computes a Layer 6A directive, synchronizes any mounted federated arenas,
    /// and realizes the directive across all 3 Arena Drivers ($\text{realize}(C) \to A$).
    pub fn tick_and_realize(
        &mut self,
        now_utc: u64,
        graph: &IntentExecutionGraph,
        recent_eta: f32,
        symbiote_view: Option<&SymbioteLeaseView>,
    ) -> Result<(ExocortexDirective, Vec<RealizeReceipt>), ExocortexError> {
        let mut directive = self
            .kernel
            .compute_directive(now_utc, graph, recent_eta, symbiote_view);
        if self.federation.mounted_arena_count() > 0 {
            let fed_report = self.federation.synchronize_and_evaluate();
            Self::apply_federation_overlay(&mut directive, &fed_report);
            self.workstation
                .set_federated_report(Some(fed_report.clone()));
            self.last_federated_report = Some(fed_report);
        } else {
            self.workstation.set_federated_report(None);
            self.last_federated_report = None;
        }
        let mut receipts = Vec::with_capacity(3);
        for driver in [
            &mut self.workstation as &mut dyn ExocortexDriver,
            &mut self.comms as &mut dyn ExocortexDriver,
            &mut self.embodied as &mut dyn ExocortexDriver,
        ] {
            receipts.push(driver.realize_directive(&directive, graph)?);
        }
        self.last_directive = Some(directive.clone());
        Ok((directive, receipts))
    }

    fn apply_federation_overlay(
        directive: &mut ExocortexDirective,
        fed: &FederatedAlignmentReport,
    ) {
        if directive.active_bottleneck.is_none() {
            let conflict_slice = fed
                .drift_warnings
                .iter()
                .filter_map(|w| w.bottleneck.as_ref())
                .find(|b| {
                    matches!(
                        b.churn_signature,
                        ChurnSignature::BoundaryShockwave { .. }
                            | ChurnSignature::OscillatingConflict { .. }
                    )
                })
                .cloned()
                .or_else(|| {
                    fed.drift_warnings
                        .iter()
                        .find_map(|w| w.bottleneck.clone())
                })
                .or_else(|| fed.environment_bottleneck.clone());

            if let Some(slice) = conflict_slice {
                directive.dominant_churn_signature = slice.churn_signature.clone();
                directive.active_bottleneck = Some(slice.clone());
                if matches!(
                    directive.clearance_gate,
                    ClearanceGate::Unrestricted | ClearanceGate::AdvisoryFriction
                ) && matches!(
                    slice.churn_signature,
                    ChurnSignature::BoundaryShockwave { .. }
                        | ChurnSignature::OscillatingConflict { .. }
                ) {
                    directive.clearance_gate = ClearanceGate::RequireTheoryReconciliation {
                        conflict: slice.churn_signature,
                    };
                }
            }
        }

        directive
            .projected_context_markdown
            .push_str("\n## Federated Recursive Consensus\n");
        directive.projected_context_markdown.push_str(&format!(
            "- **Mounted Arenas**: {} (`sessions={}`, `repositories={}`, `projects={}`) | **Alignment Score**: `{:.2}`\n",
            fed.mounted_arena_count,
            fed.session_count,
            fed.repository_count,
            fed.project_count,
            fed.trajectory_alignment_score
        ));
        for warning in &fed.drift_warnings {
            directive.projected_context_markdown.push_str(&format!(
                "- **Drift Alert ({:?})**: {}\n",
                warning.drift_kind, warning.summary
            ));
        }
    }

    /// Evaluates an actor proposal against the specified driver (or kernel if `driver_id` is unknown).
    pub fn evaluate_for_driver(
        &mut self,
        driver_id: &str,
        proposal: &ActorActionProposal,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> ActionVerdict {
        match driver_id {
            "workstation_mcp" => self.workstation.on_actor_proposal(proposal, directive, graph),
            "comms_cloud" => self.comms.on_actor_proposal(proposal, directive, graph),
            "embodied_rig" => self.embodied.on_actor_proposal(proposal, directive, graph),
            _ => self.kernel.evaluate_proposal(proposal, directive, graph),
        }
    }

    /// Drains all corroborated `IngestEnvelope`s from all Arena Drivers toward `Mod-01`.
    pub fn drain_all_envelopes(&mut self, now_utc: u64) -> Vec<IngestEnvelope> {
        let mut out = Vec::new();
        out.extend(self.workstation.drain_ingest_envelopes(now_utc));
        out.extend(self.comms.drain_ingest_envelopes(now_utc));
        out.extend(self.embodied.drain_ingest_envelopes(now_utc));
        out
    }

    /// Drains pending read-only MCP session deltas into Graph $C$ and routes Arena envelopes
    /// through `Mod-01`: `VerificationProofAttachment` via [`ProofVerifier::attach_proof_at`]
    /// and passive/note payloads via [`IpcIngestServer::into_telemetry_signal`].
    pub fn flush_to_mod01(
        &mut self,
        now_utc: u64,
        graph: &mut IntentExecutionGraph,
        daily_ledger: &mut DailyClaimLedger,
    ) -> Result<Vec<TelemetrySignal>, IngestError> {
        for delta in self.workstation.drain_session_deltas() {
            graph.record_session_delta(delta);
        }
        let globs = default_ignore_globs();
        let mut signals = Vec::new();
        for env in self.drain_all_envelopes(now_utc) {
            match &env.payload {
                EnvelopePayload::VerificationProofAttachment { .. } => {
                    let res = ProofVerifier::attach_proof_at(
                        &env,
                        graph,
                        daily_ledger,
                        DEFAULT_PROOF_MAX_AGE_SECS,
                        now_utc,
                    )?;
                    signals.extend(res.elevation_signals);
                }
                _ => {
                    signals.push(IpcIngestServer::into_telemetry_signal(&env, &globs, None));
                }
            }
        }
        Ok(signals)
    }

    /// Dispatches an embedded MCP request against `workstation` with mutable access to Graph $C$.
    pub fn handle_workstation_mcp_mut(
        &mut self,
        req: McpRequest,
        directive: &ExocortexDirective,
        graph: &mut IntentExecutionGraph,
    ) -> McpResponse {
        self.workstation
            .handle_mcp_request_mut(req, directive, graph)
    }

    /// Produces a read-only [`ExocortexInspectionReport`] for UI or CLI inspection.
    pub fn inspection_report(&self) -> Option<ExocortexInspectionReport> {
        let directive = self.last_directive.as_ref()?;
        Some(ExocortexInspectionReport {
            directive_seq: directive.directive_seq,
            operating_mode: directive.operating_mode,
            clearance_gate: directive.clearance_gate.clone(),
            pacing: directive.pacing.clone(),
            convergence_ema: directive.convergence_ema,
            mean_crystallization_theta: directive.mean_crystallization_theta,
            dominant_churn_signature: directive.dominant_churn_signature.clone(),
            active_bottleneck: directive.active_bottleneck.clone(),
            projected_context_markdown: directive.projected_context_markdown.clone(),
            drivers: vec![
                self.workstation.inspection_summary(),
                self.comms.inspection_summary(),
                self.embodied.inspection_summary(),
            ],
            federated_report: self.last_federated_report.clone(),
        })
    }
}
