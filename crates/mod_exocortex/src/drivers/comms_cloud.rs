//! `CommsCloudArenaDriver`: Outbound message/notification gating, DND boundary
//! synchronization, and batch triage envelope emission for Slack, Email, and Cloud Drive.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use symbiote_core::{
    BoundaryEventKind, CanonicalActivityCategory, EnvelopePayload, IngestEnvelope,
    IntentExecutionGraph, SourceTrustTier,
};
use uuid::Uuid;

use super::{DriverInspectionSummary, ExocortexDriver, ExocortexError, RealizeReceipt};
use crate::kernel::{
    evaluate_proposal_with_directive, ActionKind, ActionVerdict, ActorActionProposal,
    ClearanceGate, ExocortexDirective,
};

pub const MAX_HELD_DISPATCHES: usize = 256;

/// Domain-specific outbound message proposal for Slack / Email / Cloud integrations.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OutboundMessageProposal {
    pub channel: String,
    pub recipient_count: usize,
    pub summary: String,
}

/// Layer 6B Arena Driver governing communication queues and DND boundaries.
pub struct CommsCloudArenaDriver {
    pub inbound_hold_active: bool,
    pub outbound_review_required: bool,
    pub held_dispatches: VecDeque<OutboundMessageProposal>,
    queued_envelopes: Vec<IngestEnvelope>,
    last_status: String,
}

impl Default for CommsCloudArenaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl CommsCloudArenaDriver {
    pub fn new() -> Self {
        Self {
            inbound_hold_active: false,
            outbound_review_required: false,
            held_dispatches: VecDeque::new(),
            queued_envelopes: Vec::new(),
            last_status: "Comms nominal".to_string(),
        }
    }

    /// Drains held outbound dispatches for operator review or replay.
    pub fn drain_held_dispatches(&mut self) -> Vec<OutboundMessageProposal> {
        self.held_dispatches.drain(..).collect()
    }

    /// Evaluates an outbound Slack/Email dispatch against the active directive.
    pub fn evaluate_outbound_dispatch(
        &mut self,
        actor_id: &str,
        msg: OutboundMessageProposal,
        directive: &ExocortexDirective,
        graph: &IntentExecutionGraph,
    ) -> ActionVerdict {
        let proposal = ActorActionProposal {
            proposal_id: Uuid::new_v4(),
            actor_id: actor_id.to_string(),
            action_kind: ActionKind::ExternalDispatch,
            target_artifact_id: Some(msg.channel.clone()),
            target_verification_id: None,
            estimated_magnitude: msg.recipient_count as f32,
        };
        let verdict = self.on_actor_proposal(&proposal, directive, graph);
        if matches!(verdict, ActionVerdict::Denied { .. }) {
            if self.held_dispatches.len() >= MAX_HELD_DISPATCHES {
                self.held_dispatches.pop_front();
            }
            self.held_dispatches.push_back(msg);
        } else {
            self.queued_envelopes.push(IngestEnvelope {
                envelope_id: Uuid::new_v4(),
                channel_id: self.driver_id().to_string(),
                observed_at_utc: directive.timestamp_utc,
                trust_tier: SourceTrustTier::CorroboratedClaim,
                payload: EnvelopePayload::PassiveTelemetryEvent {
                    event_kind: BoundaryEventKind::Commit,
                    raw_magnitude: msg.recipient_count as f32,
                    category_hint: Some(CanonicalActivityCategory::SocialAlignment),
                    metadata_json: serde_json::json!({
                        "channel": msg.channel,
                        "summary": msg.summary,
                    })
                    .to_string(),
                },
            });
        }
        verdict
    }
}

impl ExocortexDriver for CommsCloudArenaDriver {
    fn driver_id(&self) -> &'static str {
        "comms_cloud"
    }

    fn realize_directive(
        &mut self,
        directive: &ExocortexDirective,
        _graph: &IntentExecutionGraph,
    ) -> Result<RealizeReceipt, ExocortexError> {
        match &directive.clearance_gate {
            ClearanceGate::ReadOnlySanctuary | ClearanceGate::EmergencyHalt { .. } => {
                self.inbound_hold_active = true;
                self.outbound_review_required = true;
                self.last_status = "Outbound HOLD + DND active".to_string();
            }
            ClearanceGate::RequireVerification { .. } => {
                self.inbound_hold_active = false;
                self.outbound_review_required = true;
                self.last_status = "Outbound gated (verification required)".to_string();
            }
            ClearanceGate::RequireTheoryReconciliation { .. } => {
                self.inbound_hold_active = false;
                self.outbound_review_required = true;
                self.last_status = "Outbound gated (theory reconciliation required)".to_string();
            }
            ClearanceGate::AdvisoryFriction => {
                self.inbound_hold_active = false;
                self.outbound_review_required = true;
                self.last_status = "Advisory review active".to_string();
            }
            ClearanceGate::Unrestricted => {
                self.inbound_hold_active = false;
                self.outbound_review_required = false;
                self.last_status = "Comms unrestricted".to_string();
            }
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
        evaluate_proposal_with_directive(proposal, directive)
    }

    fn drain_ingest_envelopes(&mut self, _now_utc: u64) -> Vec<IngestEnvelope> {
        std::mem::take(&mut self.queued_envelopes)
    }

    fn inspection_summary(&self) -> DriverInspectionSummary {
        DriverInspectionSummary {
            driver_id: self.driver_id().to_string(),
            status_line: format!(
                "{} | hold={} | held={}",
                self.last_status,
                self.inbound_hold_active,
                self.held_dispatches.len()
            ),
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
    fn sanctuary_enables_hold_and_denies_external_dispatch() {
        let graph = IntentExecutionGraph::new(50.0);
        let view = SymbioteLeaseView {
            lease_timestamp_utc: 1_000,
            ttl_seconds: 60,
            mirror_state: MirrorState::Sanctuary,
            dominant_posture: PostureAxis::Preservation,
            strain_score: 0.92,
            active_polarity_trial: None,
        };
        let mut kernel = ExocortexKernel::default();
        let directive = kernel.compute_directive(1_010, &graph, 0.90, Some(&view));

        let mut driver = CommsCloudArenaDriver::new();
        driver.realize_directive(&directive, &graph).unwrap();
        assert!(driver.inbound_hold_active);
        assert!(driver.outbound_review_required);

        let verdict = driver.evaluate_outbound_dispatch(
            "slack_responder",
            OutboundMessageProposal {
                channel: "#eng-general".to_string(),
                recipient_count: 12,
                summary: "Auto-status update".to_string(),
            },
            &directive,
            &graph,
        );
        assert!(matches!(verdict, ActionVerdict::Denied { .. }));
        assert_eq!(driver.held_dispatches.len(), 1);
        assert_eq!(driver.drain_held_dispatches().len(), 1);
        assert!(driver.held_dispatches.is_empty());

        for idx in 0..(MAX_HELD_DISPATCHES + 10) {
            driver.evaluate_outbound_dispatch(
                "slack_responder",
                OutboundMessageProposal {
                    channel: format!("#chan-{idx}"),
                    recipient_count: 1,
                    summary: "retry".to_string(),
                },
                &directive,
                &graph,
            );
        }
        assert_eq!(driver.held_dispatches.len(), MAX_HELD_DISPATCHES);
        assert_eq!(driver.held_dispatches.front().unwrap().channel, "#chan-10");
    }
}
