//! Cryptographic Session Lease & Physics Rate Validator (`mod-06b-session-continuity`).
//!
//! Manages asymmetric peer terminal pairing (`PairedTerminalKey`), monotonic
//! anti-replay custody transitions (`LeaseCustodyState`), wall-clock rate-cap
//! physics validation, and zero-text [`TelemetrySignal`] synthesis without
//! mutating external persistence directly (preserving the Read-Only Lease Isolation Diode).

use std::collections::BTreeMap;

use ed25519_dalek::SigningKey;
use symbiote_core::{
    build_signed_checkout_frame, record_stateless_pulse, register_paired_key_entry,
    synthesize_abandoned_lease_signal, synthesize_telemetry_signal_from_frame, terminal_id_short,
    validate_continuity_inbound, verify_frame_against_paired_bucket, CanonicalActivityCategory,
    ContinuityError, ContinuityFrameInput, ContinuityFrameKind, IntentExecutionGraph,
    LeaseCustodyState, MirrorState, PairedTerminalKey, PostureAxis, TelemetrySignal,
    TrajectoryContinuityFrame, VerificationStatus, CONTINUITY_CLOCK_SLACK_SECS,
    FLAG_BOTTLENECK_ACTIVE, FLAG_BOUNDARY_OVERRIDDEN, FLAG_BROKEN_CONSTRAINT, FLAG_HALT_ACTIVE,
    FLAG_INVARIANT_VERIFIED, MAX_CONTINUITY_DURATION_MINS,
};

use crate::kernel::{ExocortexConfig, ExocortexDirective, ExocortexKernel, SymbioteLeaseView};

/// Workstation Trajectory & Pacing Continuity Bridge (`mod-06b-session-continuity`).
#[derive(Clone, Debug)]
pub struct SessionContinuityBridge {
    local_signing_key: SigningKey,
    paired_terminal_pubkeys: BTreeMap<u32, Vec<[u8; 32]>>,
    stateless_pulse_last_seq: BTreeMap<[u8; 32], u64>,
    custody_state: LeaseCustodyState,
    kernel: ExocortexKernel,
    local_category: CanonicalActivityCategory,
    local_churn_signature_code: u8,
    local_mirror_state: MirrorState,
    local_eta: f32,
    local_theta: f32,
    local_strain: f32,
    sandbox_session_started_utc: Option<u64>,
    sandbox_override_duration_mins: Option<u16>,
    sandbox_boundary_override_count: u8,
    sandbox_verified_gate_count: u8,
    stateless_pulse_history: Vec<(u64, u16)>,
}

impl SessionContinuityBridge {
    /// Initializes a bridge with an explicit 32-byte Ed25519 signing seed at `seq = 1`.
    pub fn new(signing_seed: [u8; 32]) -> Self {
        Self::with_initial_seq(signing_seed, 1)
    }

    /// Initializes a bridge at an explicit starting monotonic sequence number.
    pub fn with_initial_seq(signing_seed: [u8; 32], initial_seq: u64) -> Self {
        Self::from_signing_key(SigningKey::from_bytes(&signing_seed), initial_seq)
    }

    /// Initializes a bridge from an existing Ed25519 [`SigningKey`].
    pub fn from_signing_key(signing_key: SigningKey, initial_seq: u64) -> Self {
        Self {
            local_signing_key: signing_key,
            paired_terminal_pubkeys: BTreeMap::new(),
            stateless_pulse_last_seq: BTreeMap::new(),
            custody_state: LeaseCustodyState::ActiveLocal { seq: initial_seq },
            kernel: ExocortexKernel::new(ExocortexConfig::default()),
            local_category: CanonicalActivityCategory::StructuralDesign,
            local_churn_signature_code: 0,
            local_mirror_state: MirrorState::Idle,
            local_eta: 0.75,
            local_theta: 0.50,
            local_strain: 0.15,
            sandbox_session_started_utc: None,
            sandbox_override_duration_mins: None,
            sandbox_boundary_override_count: 0,
            sandbox_verified_gate_count: 0,
            stateless_pulse_history: Vec::new(),
        }
    }

    /// Returns this workstation's 32-byte Ed25519 verifying public key.
    pub fn local_pubkey(&self) -> [u8; 32] {
        self.local_signing_key.verifying_key().to_bytes()
    }

    /// Returns a reference to this workstation's Ed25519 signing key.
    pub fn signing_key(&self) -> &SigningKey {
        &self.local_signing_key
    }

    /// Synchronizes an `ActiveLocal` bridge sequence with an external hardware counter.
    pub fn sync_local_seq(&mut self, seq: u64) {
        if matches!(self.custody_state, LeaseCustodyState::ActiveLocal { .. }) {
            self.custody_state = LeaseCustodyState::ActiveLocal { seq };
        }
    }

    /// Restores explicit custody state when rolling timeline state back or forward.
    pub fn restore_custody_state(&mut self, state: LeaseCustodyState) {
        self.custody_state = state;
    }

    /// Returns the CRC32 short identifier of this workstation's public key.
    pub fn local_terminal_id_short(&self) -> u32 {
        terminal_id_short(&self.local_pubkey())
    }

    /// Returns a [`PairedTerminalKey`] descriptor for registering on a peer workstation.
    pub fn paired_terminal_key(&self) -> PairedTerminalKey {
        PairedTerminalKey::from_pubkey(self.local_pubkey())
    }

    /// Registers an authorized peer workstation's 32-byte Ed25519 public key.
    pub fn register_paired_terminal(&mut self, pubkey: [u8; 32]) -> PairedTerminalKey {
        let key = PairedTerminalKey::from_pubkey(pubkey);
        register_paired_key_entry(&mut self.paired_terminal_pubkeys, key);
        key
    }

    /// Registers a pre-built [`PairedTerminalKey`] without overwriting CRC32 collisions.
    pub fn register_paired_terminal_key(&mut self, key: PairedTerminalKey) {
        register_paired_key_entry(&mut self.paired_terminal_pubkeys, key);
    }

    /// Returns the active [`LeaseCustodyState`] (`ActiveLocal` vs. `CheckedOutToPeer`).
    pub fn custody_state(&self) -> LeaseCustodyState {
        self.custody_state
    }

    /// Returns the current hardware/bridge monotonic sequence counter.
    pub fn monotonic_seq(&self) -> u64 {
        self.custody_state.seq()
    }

    /// Updates the local numeric pacing snapshot packed on the next emitted continuity frame.
    pub fn set_local_pacing_snapshot(
        &mut self,
        category: CanonicalActivityCategory,
        churn_signature_code: u8,
        mirror_state: MirrorState,
        eta: f32,
        theta: f32,
        strain: f32,
    ) {
        self.local_category = category;
        self.local_churn_signature_code = churn_signature_code.min(3);
        self.local_mirror_state = mirror_state;
        self.local_eta = eta.clamp(0.0, 1.0);
        self.local_theta = theta.clamp(0.0, 1.0);
        self.local_strain = strain.clamp(0.0, 1.0);
    }

    /// Configures sandbox session duration and verification counters for check-in packing.
    pub fn set_sandbox_counters(
        &mut self,
        active_duration_mins: Option<u16>,
        boundary_override_count: u8,
        verified_gate_count: u8,
    ) {
        self.sandbox_override_duration_mins =
            active_duration_mins.map(|d| d.min(MAX_CONTINUITY_DURATION_MINS));
        self.sandbox_boundary_override_count = boundary_override_count;
        self.sandbox_verified_gate_count = verified_gate_count;
    }

    /// Checks out a pacing calibration lease from Primary Host to Target Sandbox.
    ///
    /// Increments `monotonic_seq` to $N$, locks local custody into
    /// [`LeaseCustodyState::CheckedOutToPeer`], and emits a signed 96-byte
    /// [`ContinuityFrameKind::LeaseCheckout`] frame.
    pub fn checkout_lease(
        &mut self,
        now_utc: u64,
    ) -> Result<TrajectoryContinuityFrame, ContinuityError> {
        let LeaseCustodyState::ActiveLocal { seq } = self.custody_state else {
            return Err(ContinuityError::CustodyAlreadyCheckedOut);
        };
        let next_seq = seq
            .checked_add(1)
            .ok_or(ContinuityError::SequenceOverflow)?;

        let frame = build_signed_checkout_frame(
            &self.local_signing_key,
            self.local_category,
            self.local_churn_signature_code,
            self.local_mirror_state,
            self.local_eta,
            self.local_theta,
            self.local_strain,
            next_seq,
            now_utc,
        )?;

        self.custody_state = LeaseCustodyState::CheckedOutToPeer {
            seq: next_seq,
            checkout_utc: now_utc,
        };
        Ok(frame)
    }

    /// Imports an authenticated `LeaseCheckout` frame onto a sandboxed workstation,
    /// initializing the local pacing envelope and returning an [`ExocortexDirective`].
    pub fn import_checkout_on_sandbox(
        &mut self,
        now_utc: u64,
        frame: &TrajectoryContinuityFrame,
    ) -> Result<ExocortexDirective, ContinuityError> {
        if frame.frame_kind != ContinuityFrameKind::LeaseCheckout {
            return Err(ContinuityError::InvalidAttestation);
        }
        let _ = verify_frame_against_paired_bucket(frame, &self.paired_terminal_pubkeys)?;

        let frame_seq = frame.monotonic_seq_u64();
        if frame_seq <= self.custody_state.seq() {
            return Err(ContinuityError::StaleSequenceReplay);
        }
        if frame.issued_at_utc_u64() > now_utc.saturating_add(CONTINUITY_CLOCK_SLACK_SECS) {
            return Err(ContinuityError::PhysicsEnvelopeViolation);
        }

        self.custody_state = LeaseCustodyState::ActiveLocal { seq: frame_seq };
        self.sandbox_session_started_utc = Some(frame.issued_at_utc_u64().min(now_utc));
        self.sandbox_override_duration_mins = None;
        self.sandbox_boundary_override_count = frame.boundary_override_count;
        self.sandbox_verified_gate_count = frame.verified_gate_count;

        let category = frame
            .category()
            .unwrap_or(CanonicalActivityCategory::StructuralDesign);
        let mirror_state = frame.mirror_state().unwrap_or(MirrorState::Idle);
        let eta = frame.convergence_eta();
        let theta = frame.crystallization_theta();
        let strain = frame.strain_level();
        self.set_local_pacing_snapshot(
            category,
            frame.churn_signature_code,
            mirror_state,
            eta,
            theta,
            strain,
        );

        let lease_view = SymbioteLeaseView {
            lease_timestamp_utc: now_utc,
            ttl_seconds: 3600,
            mirror_state,
            dominant_posture: if strain >= 0.75 {
                PostureAxis::Override
            } else {
                PostureAxis::Preservation
            },
            strain_score: strain,
            active_strict_focus: None,
        };
        let empty_graph = IntentExecutionGraph::default();
        let mut directive =
            self.kernel
                .compute_directive(now_utc, &empty_graph, eta, Some(&lease_view));
        if empty_graph.theses.is_empty() {
            directive.mean_crystallization_theta = theta;
        }
        Ok(directive)
    }

    fn graph_calibration_metrics(&self, graph: &IntentExecutionGraph) -> (f32, f32, u8, u8) {
        let eta = graph
            .trajectory_history
            .last()
            .map(|d| d.session_eta)
            .unwrap_or(self.local_eta)
            .clamp(0.0, 1.0);
        let theta = if graph.theses.is_empty() {
            self.local_theta
        } else {
            graph.mean_crystallization_theta()
        };
        let churn_code = graph.dominant_churn_signature().code();
        let passing_gates = graph
            .verifications
            .iter()
            .filter(|v| v.status == VerificationStatus::Passing)
            .count()
            .min(u8::MAX as usize) as u8;
        (eta, theta, churn_code, passing_gates)
    }

    /// Packs local numeric convergence ($\eta$), crystallization ($\Theta$), dominant
    /// `ChurnSignature`, and active session minutes into a signed 96-byte `LeaseCheckin` frame.
    pub fn export_checkin_from_sandbox(
        &mut self,
        now_utc: u64,
        graph: &IntentExecutionGraph,
    ) -> Result<TrajectoryContinuityFrame, ContinuityError> {
        let LeaseCustodyState::ActiveLocal { seq } = self.custody_state else {
            return Err(ContinuityError::CustodyAlreadyCheckedOut);
        };
        let next_seq = seq
            .checked_add(1)
            .ok_or(ContinuityError::SequenceOverflow)?;

        let active_duration_mins = match self.sandbox_override_duration_mins {
            Some(mins) => mins.min(MAX_CONTINUITY_DURATION_MINS),
            None => {
                let started = self.sandbox_session_started_utc.unwrap_or(now_utc);
                ((now_utc.saturating_sub(started)) / 60).min(MAX_CONTINUITY_DURATION_MINS as u64)
                    as u16
            }
        };

        let (eta, theta, churn_code, passing_gates) = self.graph_calibration_metrics(graph);
        let bottleneck = graph.slice_bottleneck();
        let verified_gate_count = passing_gates.max(self.sandbox_verified_gate_count);
        let has_failing_gate = graph
            .verifications
            .iter()
            .any(|v| v.status == VerificationStatus::Failing);

        let mut flags = 0u16;
        if verified_gate_count > 0 && bottleneck.is_none() && !has_failing_gate {
            flags |= FLAG_INVARIANT_VERIFIED;
        }
        if has_failing_gate {
            flags |= FLAG_BROKEN_CONSTRAINT;
        }
        if bottleneck.is_some() {
            flags |= FLAG_BOTTLENECK_ACTIVE;
        }
        if self.sandbox_boundary_override_count > 0 {
            flags |= FLAG_BOUNDARY_OVERRIDDEN;
        }
        if matches!(
            self.local_mirror_state,
            MirrorState::RecoveryHalt | MirrorState::Resting
        ) {
            flags |= FLAG_HALT_ACTIVE;
        }

        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::LeaseCheckin,
            dominant_category: self.local_category,
            churn_signature_code: churn_code,
            mirror_state: self.local_mirror_state,
            reserved_flags: flags,
            terminal_id_short: self.local_terminal_id_short(),
            active_duration_mins,
            convergence_eta: eta,
            crystallization_theta: theta,
            strain_level: self.local_strain,
            boundary_override_count: self.sandbox_boundary_override_count,
            verified_gate_count,
            monotonic_seq: next_seq,
            issued_at_utc: now_utc,
        })?;
        frame.sign_with_key(&self.local_signing_key);

        self.custody_state = LeaseCustodyState::ActiveLocal { seq: next_seq };
        self.local_eta = eta;
        self.local_theta = theta;
        self.local_churn_signature_code = churn_code;
        Ok(frame)
    }

    /// Emits a one-way signed `StatelessPulse` frame for non-custody pacing checkpoints.
    pub fn emit_stateless_pulse(
        &mut self,
        now_utc: u64,
        active_duration_mins: u16,
        graph: &IntentExecutionGraph,
    ) -> Result<TrajectoryContinuityFrame, ContinuityError> {
        let LeaseCustodyState::ActiveLocal { seq } = self.custody_state else {
            return Err(ContinuityError::CustodyAlreadyCheckedOut);
        };
        let next_seq = seq
            .checked_add(1)
            .ok_or(ContinuityError::SequenceOverflow)?;
        let (eta, theta, churn_code, passing_gates) = self.graph_calibration_metrics(graph);
        let flags = if passing_gates > 0 && graph.slice_bottleneck().is_none() {
            FLAG_INVARIANT_VERIFIED
        } else {
            0
        };

        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::StatelessPulse,
            dominant_category: self.local_category,
            churn_signature_code: churn_code,
            mirror_state: self.local_mirror_state,
            reserved_flags: flags,
            terminal_id_short: self.local_terminal_id_short(),
            active_duration_mins: active_duration_mins.min(MAX_CONTINUITY_DURATION_MINS),
            convergence_eta: eta,
            crystallization_theta: theta,
            strain_level: self.local_strain,
            boundary_override_count: 0,
            verified_gate_count: passing_gates,
            monotonic_seq: next_seq,
            issued_at_utc: now_utc,
        })?;
        frame.sign_with_key(&self.local_signing_key);
        self.custody_state = LeaseCustodyState::ActiveLocal { seq: next_seq };
        Ok(frame)
    }

    /// Verifies an incoming `LeaseCheckin` (or `StatelessPulse`) frame against registered peer
    /// Ed25519 keys, monotonic anti-replay counter, and wall-clock rate bounds, restoring host
    /// custody and returning a verified [`TelemetrySignal`].
    pub fn reconcile_checkin_on_host(
        &mut self,
        now_utc: u64,
        frame: &TrajectoryContinuityFrame,
    ) -> Result<TelemetrySignal, ContinuityError> {
        let signer_pubkey = validate_continuity_inbound(
            now_utc,
            frame,
            self.custody_state,
            &self.paired_terminal_pubkeys,
            &self.stateless_pulse_last_seq,
            &self.stateless_pulse_history,
        )?;

        if frame.frame_kind == ContinuityFrameKind::StatelessPulse {
            record_stateless_pulse(
                now_utc,
                frame,
                signer_pubkey,
                &mut self.stateless_pulse_last_seq,
                &mut self.stateless_pulse_history,
            );
        } else {
            let new_seq = frame.monotonic_seq_u64();
            self.custody_state = LeaseCustodyState::ActiveLocal { seq: new_seq };
        }
        if let Some(cat) = frame.category() {
            self.local_category = cat;
        }
        if let Some(ms) = frame.mirror_state() {
            self.local_mirror_state = ms;
        }
        self.local_churn_signature_code = frame.churn_signature_code;
        self.local_eta = frame.convergence_eta();
        self.local_theta = frame.crystallization_theta();
        self.local_strain = frame.strain_level();

        Ok(synthesize_telemetry_signal_from_frame(frame))
    }

    /// Reclaims an abandoned peer lease by jumping the monotonic counter past the unreturned
    /// token (`seq + 2`), permanently invalidating it while emitting an `UnverifiedChurn` gap
    /// penalty [`TelemetrySignal`].
    pub fn force_reclaim_lease(
        &mut self,
        now_utc: u64,
    ) -> Result<TelemetrySignal, ContinuityError> {
        let LeaseCustodyState::CheckedOutToPeer { seq, checkout_utc } = self.custody_state else {
            return Err(ContinuityError::NoActiveCheckoutLease);
        };
        let reclaimed_seq = seq
            .checked_add(2)
            .ok_or(ContinuityError::SequenceOverflow)?;
        self.custody_state = LeaseCustodyState::ActiveLocal { seq: reclaimed_seq };
        Ok(synthesize_abandoned_lease_signal(
            now_utc,
            checkout_utc,
            reclaimed_seq,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbiote_core::{
        ArtifactNode, ArtifactRole, DomainId, GraphDelta, InvariantStatus, ProjectScopeNode,
        SessionTrajectoryDelta, SourceTrustTier, ThesisNode, VerificationNode,
    };

    fn paired_host_and_sandbox() -> (SessionContinuityBridge, SessionContinuityBridge) {
        let mut host = SessionContinuityBridge::new([0x11; 32]);
        let mut sandbox = SessionContinuityBridge::new([0x22; 32]);
        let host_key = host.paired_terminal_key();
        let sandbox_key = sandbox.paired_terminal_key();
        host.register_paired_terminal_key(sandbox_key);
        sandbox.register_paired_terminal_key(host_key);
        (host, sandbox)
    }

    fn verified_sandbox_graph() -> IntentExecutionGraph {
        let mut graph = IntentExecutionGraph::new(50.0);
        crate::commit_graph_delta(
            &mut graph,
            "continuity_bridge_test",
            1_763_051_800,
            GraphDelta {
                upserted_scopes: vec![ProjectScopeNode {
                    scope_id: "scope_work".to_string(),
                    upstream_contract_dependencies: vec![],
                }],
                upserted_theses: vec![ThesisNode {
                    thesis_id: "thesis_work".to_string(),
                    scope_id: "scope_work".to_string(),
                    statement: "Fixed-width numeric calibration preserves boundary isolation"
                        .to_string(),
                    linked_intent_ids: vec!["intent_1".to_string()],
                    linked_artifact_ids: vec!["art_1".to_string()],
                    contradiction_count: 0,
                    crystallization_score: 0.72,
                    baseline_scope: Default::default(),
                    inherits_from_thesis_id: None,
                    ..Default::default()
                }],
                upserted_artifacts: vec![ArtifactNode {
                    artifact_id: "art_1".to_string(),
                    label: "module.rs".to_string(),
                    role: ArtifactRole::InternalImplementation,
                    scope_id: Some("scope_work".to_string()),
                    ..Default::default()
                }],
                upserted_verifications: vec![VerificationNode {
                    verification_id: "ver_1".to_string(),
                    label: "cargo test".to_string(),
                    linked_artifact_id: "art_1".to_string(),
                    status: VerificationStatus::Passing,
                    last_run_at: 1_763_051_800,
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .expect("commit sandbox graph");
        graph.record_session_delta(SessionTrajectoryDelta {
            session_id: "sb_1".to_string(),
            timestamp_utc: 1_763_051_800,
            active_intent_id: "intent_1".to_string(),
            touched_artifact_ids: vec!["art_1".to_string()],
            boundary_churn: 0.0,
            leaf_churn: 10.0,
            verification_outcome: InvariantStatus::Verified,
            session_eta: 0.88,
            ..Default::default()
        });
        graph
    }

    #[test]
    fn test_tampered_eta_or_duration_rejected_by_signature() {
        let (mut host, mut sandbox) = paired_host_and_sandbox();
        let checkout_utc = 1_763_050_000;
        let checkout = host.checkout_lease(checkout_utc).expect("checkout");
        let _directive = sandbox
            .import_checkout_on_sandbox(checkout_utc + 5, &checkout)
            .expect("import checkout");

        let graph = verified_sandbox_graph();
        let checkin_utc = checkout_utc + 45 * 60;
        let checkin = sandbox
            .export_checkin_from_sandbox(checkin_utc, &graph)
            .expect("export checkin");

        // Mutating 1 bit of convergence_eta_q16 -> InvalidSignature
        let mut tampered_eta = checkin;
        tampered_eta.convergence_eta_q16 ^= 1;
        assert_eq!(
            host.reconcile_checkin_on_host(checkin_utc + 5, &tampered_eta),
            Err(ContinuityError::InvalidSignature)
        );

        // Mutating 1 bit of active_duration_mins -> InvalidSignature
        let mut tampered_duration = checkin;
        tampered_duration.active_duration_mins ^= 1;
        assert_eq!(
            host.reconcile_checkin_on_host(checkin_utc + 5, &tampered_duration),
            Err(ContinuityError::InvalidSignature)
        );

        // Unmodified signed checkin succeeds cleanly
        let signal = host
            .reconcile_checkin_on_host(checkin_utc + 5, &checkin)
            .expect("valid checkin reconciled");
        assert_eq!(signal.trust_tier, SourceTrustTier::VerifiedObjectiveProof);
        assert_eq!(signal.invariant_status, InvariantStatus::Verified);
        assert!((signal.raw_magnitude - 44.0).abs() < 2.0);
        assert!(matches!(
            host.custody_state(),
            LeaseCustodyState::ActiveLocal { seq: 3 }
        ));
    }

    #[test]
    fn test_replay_and_wall_clock_rate_limit_enforcement() {
        let (mut host, mut sandbox) = paired_host_and_sandbox();
        let checkout_utc = 1_763_050_000;
        let checkout = host.checkout_lease(checkout_utc).expect("checkout");
        assert_eq!(checkout.monotonic_seq, 2);

        sandbox
            .import_checkout_on_sandbox(checkout_utc + 5, &checkout)
            .expect("sandbox import");
        let graph = verified_sandbox_graph();

        // Attempt to claim 240 active minutes only 30 minutes after checkout_utc -> PhysicsEnvelopeViolation
        sandbox.set_sandbox_counters(Some(240), 0, 1);
        let inflated = sandbox
            .export_checkin_from_sandbox(checkout_utc + 30 * 60, &graph)
            .expect("sign inflated checkin");
        assert_eq!(
            host.reconcile_checkin_on_host(checkout_utc + 30 * 60, &inflated),
            Err(ContinuityError::PhysicsEnvelopeViolation)
        );

        // Re-sync a valid sandbox at seq=2 and export a valid 25-minute checkin at +30m
        let mut valid_sandbox = SessionContinuityBridge::with_initial_seq([0x22; 32], 1);
        valid_sandbox.register_paired_terminal_key(host.paired_terminal_key());
        valid_sandbox
            .import_checkout_on_sandbox(checkout_utc + 5, &checkout)
            .expect("import checkout");
        valid_sandbox.set_sandbox_counters(Some(25), 0, 1);
        let valid_checkin = valid_sandbox
            .export_checkin_from_sandbox(checkout_utc + 30 * 60, &graph)
            .expect("export valid checkin");

        let sig = host
            .reconcile_checkin_on_host(checkout_utc + 30 * 60 + 2, &valid_checkin)
            .expect("first checkin succeeds");
        assert_eq!(sig.raw_magnitude, 25.0);

        // Re-importing the exact same valid LeaseCheckin frame a second time -> StaleSequenceReplay
        assert_eq!(
            host.reconcile_checkin_on_host(checkout_utc + 30 * 60 + 10, &valid_checkin),
            Err(ContinuityError::StaleSequenceReplay)
        );
    }

    #[test]
    fn test_stateless_pulse_24h_cap_and_force_reclaim_invalidation() {
        let (mut host, mut sandbox) = paired_host_and_sandbox();
        let mut pulse_sender = SessionContinuityBridge::with_initial_seq([0x33; 32], 1);
        host.register_paired_terminal_key(pulse_sender.paired_terminal_key());
        let graph = verified_sandbox_graph();

        let t0 = 1_763_050_000;
        let pulse1 = pulse_sender
            .emit_stateless_pulse(t0 + 60, 400, &graph)
            .expect("pulse 1");
        host.reconcile_checkin_on_host(t0 + 65, &pulse1)
            .expect("400 mins accepted");

        // Second pulse claiming 250 more minutes (total 650 > 600 in 24h) -> PhysicsEnvelopeViolation
        let pulse2 = pulse_sender
            .emit_stateless_pulse(t0 + 120, 250, &graph)
            .expect("pulse 2");
        assert_eq!(
            host.reconcile_checkin_on_host(t0 + 125, &pulse2),
            Err(ContinuityError::PhysicsEnvelopeViolation)
        );

        // Checkout + abandoned lease force reclaim jumps monotonic_seq past unreturned checkin
        let checkout = host.checkout_lease(t0 + 200).expect("checkout");
        let checkout_seq = checkout.monotonic_seq;
        sandbox
            .import_checkout_on_sandbox(t0 + 205, &checkout)
            .expect("import checkout");
        let unreturned_checkin = sandbox
            .export_checkin_from_sandbox(t0 + 1_200, &graph)
            .expect("sandbox checkin");
        assert_eq!(unreturned_checkin.monotonic_seq, checkout_seq + 1);

        let gap_sig = host
            .force_reclaim_lease(t0 + 1_800)
            .expect("reclaim abandoned lease");
        assert_eq!(gap_sig.invariant_status, InvariantStatus::UnverifiedChurn);
        assert_eq!(host.monotonic_seq(), (checkout_seq as u64) + 2);

        // Late arrival of the reclaimed lease checkin must be rejected as StaleSequenceReplay
        assert_eq!(
            host.reconcile_checkin_on_host(t0 + 1_810, &unreturned_checkin),
            Err(ContinuityError::StaleSequenceReplay)
        );

        let _ = DomainId::Architecture;
    }

    #[test]
    fn test_import_checkout_on_sandbox_rejections() {
        let (mut host, mut sandbox) = paired_host_and_sandbox();
        let t0 = 1_763_050_000;
        let graph = verified_sandbox_graph();

        // Unknown peer key
        let rogue = SessionContinuityBridge::new([0x77; 32]);
        let mut rogue_checkout = rogue.clone();
        let rogue_frame = rogue_checkout.checkout_lease(t0).expect("rogue checkout");
        assert_eq!(
            sandbox.import_checkout_on_sandbox(t0 + 5, &rogue_frame),
            Err(ContinuityError::UnknownTerminalKey(
                rogue.local_terminal_id_short()
            ))
        );

        // Wrong frame kind (StatelessPulse rejected by import_checkout_on_sandbox)
        let pulse = host
            .emit_stateless_pulse(t0 + 10, 10, &graph)
            .expect("pulse");
        assert_eq!(
            sandbox.import_checkout_on_sandbox(t0 + 12, &pulse),
            Err(ContinuityError::InvalidAttestation)
        );

        // Future timestamp beyond slack rejected
        let future_checkout = host.checkout_lease(t0 + 5_000).expect("future checkout");
        assert_eq!(
            sandbox.import_checkout_on_sandbox(t0 + 10, &future_checkout),
            Err(ContinuityError::PhysicsEnvelopeViolation)
        );

        // Valid checkout succeeds, then replaying same checkout is StaleSequenceReplay
        sandbox
            .import_checkout_on_sandbox(t0 + 5_010, &future_checkout)
            .expect("valid checkout");
        assert_eq!(
            sandbox.import_checkout_on_sandbox(t0 + 5_020, &future_checkout),
            Err(ContinuityError::StaleSequenceReplay)
        );
    }

    #[test]
    fn test_repro_audit_stateless_pulse_backdate_secondary_seq_and_crc32_collision() {
        let t0 = 1_763_200_000u64;
        let graph = verified_sandbox_graph();

        // 1. Secondary terminal with lower pulse seq=2 must NOT be locked out when host is at seq=10
        let mut host = SessionContinuityBridge::with_initial_seq([0x11; 32], 10);
        let mut secondary = SessionContinuityBridge::with_initial_seq([0x44; 32], 1);
        host.register_paired_terminal_key(secondary.paired_terminal_key());
        let pulse_seq2 = secondary
            .emit_stateless_pulse(t0, 30, &graph)
            .expect("secondary pulse");
        assert_eq!(pulse_seq2.monotonic_seq, 2);
        host.reconcile_checkin_on_host(t0 + 5, &pulse_seq2)
            .expect("secondary terminal pulse seq=2 should not be rejected by host seq=10");

        // 2. Backdated StatelessPulse outside 24h window must be rejected (not bypass 600-min cap)
        let backdated = secondary
            .emit_stateless_pulse(t0 - 86_500, 600, &graph)
            .expect("sign backdated pulse");
        assert_eq!(
            host.reconcile_checkin_on_host(t0 + 10, &backdated),
            Err(ContinuityError::PhysicsEnvelopeViolation),
            "backdated StatelessPulse must not bypass rolling 24h cap"
        );

        // 3. Real Ed25519 keys with colliding 32-bit CRC32 (0xb5fd97fc) must NOT overwrite each other
        let mut seed_a = [0u8; 32];
        seed_a[..8].copy_from_slice(&129_400u64.to_le_bytes());
        let mut seed_b = [0u8; 32];
        seed_b[..8].copy_from_slice(&143_963u64.to_le_bytes());
        let mut peer_a = SessionContinuityBridge::with_initial_seq(seed_a, 1);
        let peer_b = SessionContinuityBridge::with_initial_seq(seed_b, 1);
        assert_eq!(
            peer_a.local_terminal_id_short(),
            peer_b.local_terminal_id_short(),
            "expected CRC32 collision between seeds 129400 and 143963"
        );
        host.register_paired_terminal_key(peer_a.paired_terminal_key());
        host.register_paired_terminal_key(peer_b.paired_terminal_key());

        let pulse_a = peer_a
            .emit_stateless_pulse(t0 + 20, 20, &graph)
            .expect("peer_a pulse");
        host.reconcile_checkin_on_host(t0 + 25, &pulse_a)
            .expect("colliding terminal_id_short must not overwrite peer_a public key");

        // 4. Huge StatelessPulse seq (u32::MAX) must NOT pollute host checkout seq into SequenceOverflow
        let mut max_sender =
            SessionContinuityBridge::with_initial_seq([0x55; 32], (u32::MAX as u64) - 1);
        host.register_paired_terminal_key(max_sender.paired_terminal_key());
        let max_pulse = max_sender
            .emit_stateless_pulse(t0 + 30, 10, &graph)
            .expect("emit max pulse");
        host.reconcile_checkin_on_host(t0 + 35, &max_pulse)
            .expect("accept max stateless pulse");
        host.checkout_lease(t0 + 40)
            .expect("host checkout seq must stay independent from peer stateless pulse seq");
    }
}
