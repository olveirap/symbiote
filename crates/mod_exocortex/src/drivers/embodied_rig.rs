//! `EmbodiedHardwareArenaDriver`: Kinematic velocity/torque modulation,
//! `SANCTUARY` hardware e-stop/park interlock, and camera-to-`VerificationArtifact`
//! proof rehydration for robotic arms and physical camera rigs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use symbiote_core::{
    BoundaryEventKind, CanonicalActivityCategory, EnvelopePayload, IngestEnvelope,
    IntentExecutionGraph, ProofKind, SourceTrustTier,
};
use uuid::Uuid;

use super::{DriverInspectionSummary, ExocortexDriver, ExocortexError, RealizeReceipt};
use crate::kernel::{
    evaluate_proposal_with_directive, ActionKind, ActionVerdict, ActorActionProposal,
    ClearanceGate, ExocortexDirective,
};

/// Hardware kinematic command bounds enforced by [`EmbodiedHardwareArenaDriver`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct KinematicSafetyEnvelope {
    pub max_velocity_ratio: f32,
    pub max_torque_ratio: f32,
    pub e_stop_engaged: bool,
}

impl Default for KinematicSafetyEnvelope {
    fn default() -> Self {
        Self {
            max_velocity_ratio: 1.0,
            max_torque_ratio: 1.0,
            e_stop_engaged: false,
        }
    }
}

/// Layer 6B Arena Driver bridging Graph $C$ to robotic arms, cameras, and ROS2/Zenoh rigs.
pub struct EmbodiedHardwareArenaDriver {
    pub safety_envelope: KinematicSafetyEnvelope,
    pub missed_heartbeats: u32,
    queued_envelopes: Vec<IngestEnvelope>,
    last_status: String,
}

impl Default for EmbodiedHardwareArenaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl EmbodiedHardwareArenaDriver {
    pub fn new() -> Self {
        Self {
            safety_envelope: KinematicSafetyEnvelope::default(),
            missed_heartbeats: 0,
            queued_envelopes: Vec::new(),
            last_status: "Hardware rig armed".to_string(),
        }
    }

    /// Records a camera frame verification proof and queues an [`IngestEnvelope`] for `Mod-01`.
    pub fn record_camera_verification(
        &mut self,
        now_utc: u64,
        verification_id: &str,
        frame_sha256: [u8; 32],
        passed: bool,
    ) {
        if passed {
            self.missed_heartbeats = 0;
            let mut metadata = BTreeMap::new();
            metadata.insert("verification_id".to_string(), verification_id.to_string());
            metadata.insert("passed".to_string(), "true".to_string());
            metadata.insert("sensor".to_string(), "embodied_camera_rig".to_string());

            self.queued_envelopes.push(IngestEnvelope {
                envelope_id: Uuid::new_v4(),
                channel_id: self.driver_id().to_string(),
                observed_at_utc: now_utc,
                trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                payload: EnvelopePayload::VerificationProofAttachment {
                    target_intent_or_artifact_hint: verification_id.to_string(),
                    proof_kind: ProofKind::PhotoExifReceipt,
                    content_sha256: frame_sha256,
                    extracted_metadata: metadata,
                },
            });
        } else {
            self.queued_envelopes.push(IngestEnvelope {
                envelope_id: Uuid::new_v4(),
                channel_id: self.driver_id().to_string(),
                observed_at_utc: now_utc,
                trust_tier: SourceTrustTier::CorroboratedClaim,
                payload: EnvelopePayload::PassiveTelemetryEvent {
                    event_kind: BoundaryEventKind::Abort,
                    raw_magnitude: 1.0,
                    category_hint: Some(CanonicalActivityCategory::RigorousVerification),
                    metadata_json: serde_json::json!({
                        "verification_id": verification_id,
                        "passed": false,
                        "sensor": "embodied_camera_rig",
                    })
                    .to_string(),
                },
            });
        }
        self.last_status = format!("Camera proof '{verification_id}' (passed={passed})");
    }

    /// Failure Mode 3: 3 consecutive missed camera verification heartbeats engage e-stop
    /// and emit a `BrokenConstraint` telemetry envelope.
    pub fn record_missed_heartbeat(&mut self, now_utc: u64) {
        self.missed_heartbeats = self.missed_heartbeats.saturating_add(1);
        if self.missed_heartbeats >= 3 {
            self.safety_envelope.max_velocity_ratio = 0.0;
            self.safety_envelope.max_torque_ratio = 0.0;
            self.safety_envelope.e_stop_engaged = true;
            self.last_status = "E-STOP: 3 missed camera heartbeats".to_string();

            self.queued_envelopes.push(IngestEnvelope {
                envelope_id: Uuid::new_v4(),
                channel_id: self.driver_id().to_string(),
                observed_at_utc: now_utc,
                trust_tier: SourceTrustTier::VerifiedObjectiveProof,
                payload: EnvelopePayload::PassiveTelemetryEvent {
                    event_kind: BoundaryEventKind::Abort,
                    raw_magnitude: 1.0,
                    category_hint: Some(CanonicalActivityCategory::StructuralDesign),
                    metadata_json: serde_json::json!({
                        "fault": "BrokenConstraint",
                        "reason": "missed_camera_heartbeats",
                        "count": self.missed_heartbeats,
                    })
                    .to_string(),
                },
            });
        }
    }
}

impl ExocortexDriver for EmbodiedHardwareArenaDriver {
    fn driver_id(&self) -> &'static str {
        "embodied_rig"
    }

    fn realize_directive(
        &mut self,
        directive: &ExocortexDirective,
        _graph: &IntentExecutionGraph,
    ) -> Result<RealizeReceipt, ExocortexError> {
        let should_park = matches!(
            directive.clearance_gate,
            ClearanceGate::ReadOnlySanctuary | ClearanceGate::EmergencyHalt { .. }
        ) || directive.pacing.velocity_scalar <= 0.0
            || self.missed_heartbeats >= 3;

        if should_park {
            self.safety_envelope.max_velocity_ratio = 0.0;
            self.safety_envelope.max_torque_ratio = 0.0;
            self.safety_envelope.e_stop_engaged = true;
            self.last_status = "PARKED (E-STOP engaged)".to_string();
        } else {
            let scalar = directive.pacing.velocity_scalar.clamp(0.0, 1.0);
            self.safety_envelope.max_velocity_ratio = scalar;
            self.safety_envelope.max_torque_ratio = scalar;
            self.safety_envelope.e_stop_engaged = false;
            self.last_status = format!("Armed (vel={:.2}, torque={:.2})", scalar, scalar);
        }

        Ok(RealizeReceipt {
            driver_id: self.driver_id().to_string(),
            directive_seq: directive.directive_seq,
            summary: self.last_status.clone(),
        })
    }

    fn on_actor_proposal(
        &mut self,
        proposal: &ActorActionProposal,
        directive: &ExocortexDirective,
        _graph: &IntentExecutionGraph,
    ) -> ActionVerdict {
        if self.safety_envelope.e_stop_engaged
            && !matches!(
                proposal.action_kind,
                ActionKind::ReadContext
                    | ActionKind::ExecuteVerification
                    | ActionKind::UpdateThesisContract
            )
        {
            return ActionVerdict::Denied {
                reason: "Hardware E-STOP engaged: physical actuation blocked.".to_string(),
                required_verification: None,
                socratic_challenge:
                    "Clear the Sanctuary/safety interlock before commanding joint trajectories."
                        .to_string(),
            };
        }
        evaluate_proposal_with_directive(proposal, directive)
    }

    fn drain_ingest_envelopes(&mut self, _now_utc: u64) -> Vec<IngestEnvelope> {
        std::mem::take(&mut self.queued_envelopes)
    }

    fn inspection_summary(&self) -> DriverInspectionSummary {
        DriverInspectionSummary {
            driver_id: self.driver_id().to_string(),
            status_line: self.last_status.clone(),
            pending_envelopes: self.queued_envelopes.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{ExocortexKernel, SymbioteLeaseView};
    use symbiote_core::{MirrorState, PostureAxis};

    #[test]
    fn sanctuary_parks_hardware_and_camera_proof_rehydrates_envelope() {
        let graph = IntentExecutionGraph::new(50.0);
        let sanctuary_view = SymbioteLeaseView {
            lease_timestamp_utc: 5_000,
            ttl_seconds: 60,
            mirror_state: MirrorState::Sanctuary,
            dominant_posture: PostureAxis::Preservation,
            strain_score: 0.91,
            active_polarity_trial: None,
        };

        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(5_010, &graph, 0.85, Some(&sanctuary_view));

        let mut rig = EmbodiedHardwareArenaDriver::new();
        rig.realize_directive(&directive, &graph).unwrap();
        assert!(rig.safety_envelope.e_stop_engaged);
        assert_eq!(rig.safety_envelope.max_velocity_ratio, 0.0);

        let actuation = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "arm_ik_planner".to_string(),
            action_kind: ActionKind::PhysicalActuation,
            target_artifact_id: Some("arm_joint_trajectory".to_string()),
            target_verification_id: None,
            estimated_magnitude: 0.5,
        };
        assert!(matches!(
            rig.on_actor_proposal(&actuation, &directive, &graph),
            ActionVerdict::Denied { .. }
        ));

        // Invariant 2: ReadContext and ExecuteVerification stay allowed while Sanctuary-parked
        let verify_check = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: "operator".to_string(),
            action_kind: ActionKind::ExecuteVerification,
            target_artifact_id: None,
            target_verification_id: Some("cam_pose_check".to_string()),
            estimated_magnitude: 1.0,
        };
        assert!(matches!(
            rig.on_actor_proposal(&verify_check, &directive, &graph),
            ActionVerdict::Allowed { .. }
        ));

        rig.record_camera_verification(5_020, "cam_pose_check", [0xAB; 32], true);
        let envelopes = rig.drain_ingest_envelopes(5_020);
        assert_eq!(envelopes.len(), 1);
        assert_eq!(
            envelopes[0].trust_tier,
            SourceTrustTier::VerifiedObjectiveProof
        );
        assert!(matches!(
            envelopes[0].payload,
            EnvelopePayload::VerificationProofAttachment {
                proof_kind: ProofKind::PhotoExifReceipt,
                ..
            }
        ));
    }

    #[test]
    fn missed_heartbeats_engage_estop_and_emit_broken_constraint() {
        let mut rig = EmbodiedHardwareArenaDriver::new();
        rig.record_missed_heartbeat(100);
        rig.record_missed_heartbeat(101);
        assert!(!rig.safety_envelope.e_stop_engaged);

        rig.record_missed_heartbeat(102);
        assert!(rig.safety_envelope.e_stop_engaged);
        let envelopes = rig.drain_ingest_envelopes(102);
        assert_eq!(envelopes.len(), 1);
        assert!(matches!(
            envelopes[0].payload,
            EnvelopePayload::PassiveTelemetryEvent {
                event_kind: BoundaryEventKind::Abort,
                ..
            }
        ));

        // A failed camera check must NOT clear missed_heartbeats or emit VerificationProofAttachment
        rig.record_camera_verification(103, "cam_pose_check", [0xCD; 32], false);
        assert!(rig.missed_heartbeats >= 3);
        let failed = rig.drain_ingest_envelopes(103);
        assert_eq!(failed.len(), 1);
        assert!(matches!(
            failed[0].payload,
            EnvelopePayload::PassiveTelemetryEvent {
                event_kind: BoundaryEventKind::Abort,
                ..
            }
        ));

        let mut kernel = ExocortexKernel::default();
        let dir = kernel.compute_directive(104, &IntentExecutionGraph::new(50.0), 0.90, None);
        rig.realize_directive(&dir, &IntentExecutionGraph::new(50.0))
            .unwrap();
        assert!(rig.safety_envelope.e_stop_engaged);
    }
}
