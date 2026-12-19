//! Workstation Trajectory & Pacing Continuity Protocol (`mod-06b-session-continuity`).
//!
//! Provides a compile-time zero-string, fixed 96-byte `#[repr(C)]` binary frame
//! (`TrajectoryContinuityFrame`) for cryptographic Session Lease Migration and
//! Workstation Pacing Calibration across isolated workstations without workspace text
//! or repository label representation.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::ToString;
use alloc::vec::Vec;
use core::fmt;

pub use ed25519_dalek;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::de::{SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::schemas::{
    CanonicalActivityCategory, ChurnSignature, DomainId, InvariantStatus, MirrorState, SemanticTag,
    SourceTrustTier, TelemetryEventType, TelemetrySignal,
};

/// Total serialized wire size of [`TrajectoryContinuityFrame`] in bytes.
pub const CONTINUITY_FRAME_SIZE: usize = 96;

/// Length of the signed header/vector section `[0..32]` in bytes.
pub const CONTINUITY_SIGNED_HEADER_LEN: usize = 32;

/// Length of the Ed25519 signature `[32..96]` in bytes.
pub const CONTINUITY_SIGNATURE_LEN: usize = 64;

/// Protocol magic (`'S'`) and wire version (`0x01`).
pub const CONTINUITY_MAGIC_AND_VERSION: [u8; 2] = [0x53, 0x01];

/// Maximum active duration encoded in a single continuity lease frame (24 hours).
pub const MAX_CONTINUITY_DURATION_MINS: u16 = 1440;

/// Maximum wall-clock slack allowed for lease check-in physics validation (5 minutes).
pub const CONTINUITY_CLOCK_SLACK_SECS: u64 = 300;

/// Maximum stateless pulse minutes permitted across any rolling 24-hour window.
pub const MAX_STATELESS_PULSE_MINS_24H: u64 = 600;

/// Rolling window duration (24 hours) for stateless pulse rate capping.
pub const STATELESS_PULSE_WINDOW_SECS: u64 = 86_400;

/// Flag indicating objective verification gates closed cleanly during the lease window.
pub const FLAG_INVARIANT_VERIFIED: u16 = 1 << 0;

/// Flag indicating at least one boundary/schedule override occurred during the lease window.
pub const FLAG_BOUNDARY_OVERRIDDEN: u16 = 1 << 1;

/// Flag indicating RecoveryHalt / Restorative pacing mode was active at emission.
pub const FLAG_HALT_ACTIVE: u16 = 1 << 2;

/// Flag indicating an active unverified bottleneck remained open at emission.
pub const FLAG_BOTTLENECK_ACTIVE: u16 = 1 << 3;

/// Flag indicating a broken verification constraint occurred during the lease window.
pub const FLAG_BROKEN_CONSTRAINT: u16 = 1 << 4;

/// Discriminant classifying a [`TrajectoryContinuityFrame`] (`mod-06b-session-continuity`).
#[repr(u8)]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContinuityFrameKind {
    /// Emitted by Primary Host to initialize pacing calibration on Target Sandbox.
    LeaseCheckout = 0x01,
    /// Emitted by Target Sandbox at session end to return accumulated trajectory vectors.
    LeaseCheckin = 0x02,
    /// One-way signed pacing checkpoint when full custody lock is not used.
    StatelessPulse = 0x03,
}

impl ContinuityFrameKind {
    /// Returns the wire discriminant byte (`0x01..=0x03`).
    #[inline]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Parses a wire discriminant byte into [`ContinuityFrameKind`].
    #[inline]
    pub const fn from_code(raw: u8) -> Result<Self, ContinuityError> {
        match raw {
            0x01 => Ok(Self::LeaseCheckout),
            0x02 => Ok(Self::LeaseCheckin),
            0x03 => Ok(Self::StatelessPulse),
            other => Err(ContinuityError::InvalidFrameKind(other)),
        }
    }
}

/// Registered terminal Ed25519 verification key for Workstation Pacing Calibration.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairedTerminalKey {
    pub terminal_id_short: u32,
    pub public_key: [u8; 32],
}

impl PairedTerminalKey {
    /// Derives a [`PairedTerminalKey`] and its short CRC32 terminal identifier from a 32-byte Ed25519 public key.
    pub const fn from_pubkey(public_key: [u8; 32]) -> Self {
        Self {
            terminal_id_short: terminal_id_short(&public_key),
            public_key,
        }
    }
}

/// Custody state machine tracking active host control vs. checked-out sandbox pacing lease.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseCustodyState {
    ActiveLocal { seq: u64 },
    CheckedOutToPeer { seq: u64, checkout_utc: u64 },
}

impl LeaseCustodyState {
    /// Returns the latest monotonic sequence counter held by this custody state.
    #[inline]
    pub const fn seq(&self) -> u64 {
        match *self {
            Self::ActiveLocal { seq } => seq,
            Self::CheckedOutToPeer { seq, .. } => seq,
        }
    }
}

/// Errors emitted during continuity frame parsing, verification, lease transitions, or visual decoding.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum ContinuityError {
    InvalidMagicOrVersion,
    InvalidFrameKind(u8),
    InvalidCategoryCode(u8),
    InvalidChurnSignatureCode(u8),
    InvalidMirrorModeCode(u8),
    NonZeroPadding,
    InvalidSignature,
    StaleSequenceReplay,
    PhysicsEnvelopeViolation,
    InvalidAttestation,
    UnknownTerminalKey(u32),
    CustodyAlreadyCheckedOut,
    NoActiveCheckoutLease,
    TimestampOutOfRange,
    SequenceOverflow,
    MalformedUri,
    MalformedBadgePng,
    InvalidBadgeChecksum,
}

impl fmt::Display for ContinuityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMagicOrVersion => write!(f, "Invalid continuity frame magic or version"),
            Self::InvalidFrameKind(code) => write!(f, "Invalid continuity frame kind: {code:#04x}"),
            Self::InvalidCategoryCode(code) => write!(f, "Invalid dominant category code: {code}"),
            Self::InvalidChurnSignatureCode(code) => {
                write!(f, "Invalid churn signature code: {code}")
            }
            Self::InvalidMirrorModeCode(code) => write!(f, "Invalid mirror mode code: {code}"),
            Self::NonZeroPadding => write!(f, "Non-zero reserved alignment padding in frame"),
            Self::InvalidSignature => write!(f, "Continuity frame Ed25519 signature rejected"),
            Self::StaleSequenceReplay => write!(f, "Stale monotonic sequence replay rejected"),
            Self::PhysicsEnvelopeViolation => {
                write!(f, "Wall-clock physics or duration rate limit exceeded")
            }
            Self::InvalidAttestation => write!(f, "Invalid continuity lease attestation"),
            Self::UnknownTerminalKey(id) => write!(f, "Unregistered terminal key: {id:#010x}"),
            Self::CustodyAlreadyCheckedOut => {
                write!(
                    f,
                    "Continuity lease is already checked out to a peer terminal"
                )
            }
            Self::NoActiveCheckoutLease => write!(f, "No active checked-out continuity lease"),
            Self::TimestampOutOfRange => write!(f, "Timestamp exceeds u32 UTC wire range"),
            Self::SequenceOverflow => write!(f, "Monotonic sequence exceeds u32 wire range"),
            Self::MalformedUri => write!(f, "Malformed symbiote-cal://v1 continuity URI"),
            Self::MalformedBadgePng => write!(f, "Malformed calibration badge PNG"),
            Self::InvalidBadgeChecksum => {
                write!(f, "Calibration badge CRC32 checksum mismatch")
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ContinuityError {}

/// Encodes a normalized scalar in `[0.0, 1.0]` as a Q16 `u16` (`0..=65535`).
///
/// Guarantees worst-case quantization error `<= 0.5 / 65535 < 0.00001`.
#[inline]
pub fn q16_encode(val: f32) -> u16 {
    if val.is_nan() {
        return 0;
    }
    let clamped = val.clamp(0.0, 1.0);
    (clamped * 65535.0 + 0.5) as u16
}

/// Decodes a Q16 `u16` (`0..=65535`) back into a normalized `f32` in `[0.0, 1.0]`.
#[inline]
pub const fn q16_decode(raw: u16) -> f32 {
    (raw as f32) / 65535.0
}

/// Pure `#![no_std]` IEEE 802.3 CRC32 used for short terminal ID derivation.
pub const fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    let mut i = 0usize;
    while i < bytes.len() {
        crc ^= bytes[i] as u32;
        let mut bit = 0u8;
        while bit < 8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
            bit += 1;
        }
        i += 1;
    }
    !crc
}

/// Derives the 32-bit `terminal_id_short` fingerprint of a 32-byte Ed25519 public key.
#[inline]
pub const fn terminal_id_short(pubkey: &[u8; 32]) -> u32 {
    crc32_ieee(pubkey)
}

mod serde_sig_bytes {
    use super::*;

    pub fn serialize<S: Serializer>(sig: &[u8; 64], serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_tuple(64)?;
        for byte in sig {
            seq.serialize_element(byte)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 64], D::Error> {
        struct SigVisitor;

        impl<'de> Visitor<'de> for SigVisitor {
            type Value = [u8; 64];

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a 64-byte Ed25519 signature array")
            }

            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                v.try_into()
                    .map_err(|_| E::invalid_length(v.len(), &"64 bytes"))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = [0u8; 64];
                for (idx, slot) in out.iter_mut().enumerate() {
                    *slot = seq
                        .next_element()?
                        .ok_or_else(|| serde::de::Error::invalid_length(idx, &"64 bytes"))?;
                }
                Ok(out)
            }
        }

        deserializer.deserialize_tuple(64, SigVisitor)
    }
}

/// Fixed 96-byte `#[repr(C)]` Workstation Pacing Calibration & Trajectory Vector frame.
///
/// Compile-time Zero-String Guarantee: contains strictly primitive numeric scalars,
/// enum discriminants, timestamps, and a 64-byte Ed25519 signature over bytes `[0..32]`.
#[repr(C)]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrajectoryContinuityFrame {
    pub magic_and_version: [u8; 2],
    pub frame_kind: ContinuityFrameKind,
    pub dominant_category: u8,
    pub churn_signature_code: u8,
    pub mirror_mode_code: u8,
    pub reserved_flags: u16,
    pub terminal_id_short: u32,
    pub active_duration_mins: u16,
    pub convergence_eta_q16: u16,
    pub crystallization_theta_q16: u16,
    pub strain_level_q16: u16,
    pub boundary_override_count: u8,
    pub verified_gate_count: u8,
    pub padding: [u8; 2],
    pub monotonic_seq: u32,
    pub issued_at_utc: u32,
    #[serde(with = "serde_sig_bytes")]
    pub signature: [u8; 64],
}

const _: () = assert!(core::mem::size_of::<TrajectoryContinuityFrame>() == CONTINUITY_FRAME_SIZE);
const _: () = assert!(core::mem::align_of::<TrajectoryContinuityFrame>() <= 4);

/// Input parameters for constructing a signed or unsigned [`TrajectoryContinuityFrame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityFrameInput {
    pub frame_kind: ContinuityFrameKind,
    pub dominant_category: CanonicalActivityCategory,
    pub churn_signature_code: u8,
    pub mirror_state: MirrorState,
    pub reserved_flags: u16,
    pub terminal_id_short: u32,
    pub active_duration_mins: u16,
    pub convergence_eta: f32,
    pub crystallization_theta: f32,
    pub strain_level: f32,
    pub boundary_override_count: u8,
    pub verified_gate_count: u8,
    pub monotonic_seq: u64,
    pub issued_at_utc: u64,
}

impl TrajectoryContinuityFrame {
    /// Builds a validated [`TrajectoryContinuityFrame`] with zeroed padding and unsigned signature.
    pub fn build_unsigned(input: ContinuityFrameInput) -> Result<Self, ContinuityError> {
        if input.churn_signature_code > 3 {
            return Err(ContinuityError::InvalidChurnSignatureCode(
                input.churn_signature_code,
            ));
        }
        let seq_u32 =
            u32::try_from(input.monotonic_seq).map_err(|_| ContinuityError::SequenceOverflow)?;
        let ts_u32 =
            u32::try_from(input.issued_at_utc).map_err(|_| ContinuityError::TimestampOutOfRange)?;

        Ok(Self {
            magic_and_version: CONTINUITY_MAGIC_AND_VERSION,
            frame_kind: input.frame_kind,
            dominant_category: input.dominant_category.code(),
            churn_signature_code: input.churn_signature_code,
            mirror_mode_code: input.mirror_state.code(),
            reserved_flags: input.reserved_flags,
            terminal_id_short: input.terminal_id_short,
            active_duration_mins: input.active_duration_mins.min(MAX_CONTINUITY_DURATION_MINS),
            convergence_eta_q16: q16_encode(input.convergence_eta),
            crystallization_theta_q16: q16_encode(input.crystallization_theta),
            strain_level_q16: q16_encode(input.strain_level),
            boundary_override_count: input.boundary_override_count,
            verified_gate_count: input.verified_gate_count,
            padding: [0, 0],
            monotonic_seq: seq_u32,
            issued_at_utc: ts_u32,
            signature: [0u8; 64],
        })
    }

    /// Serializes the signed 32-byte header and trajectory vector payload in big-endian byte order.
    pub fn header_bytes(&self) -> [u8; CONTINUITY_SIGNED_HEADER_LEN] {
        let mut buf = [0u8; CONTINUITY_SIGNED_HEADER_LEN];
        buf[0..2].copy_from_slice(&self.magic_and_version);
        buf[2] = self.frame_kind.code();
        buf[3] = self.dominant_category;
        buf[4] = self.churn_signature_code;
        buf[5] = self.mirror_mode_code;
        buf[6..8].copy_from_slice(&self.reserved_flags.to_be_bytes());
        buf[8..12].copy_from_slice(&self.terminal_id_short.to_be_bytes());
        buf[12..14].copy_from_slice(&self.active_duration_mins.to_be_bytes());
        buf[14..16].copy_from_slice(&self.convergence_eta_q16.to_be_bytes());
        buf[16..18].copy_from_slice(&self.crystallization_theta_q16.to_be_bytes());
        buf[18..20].copy_from_slice(&self.strain_level_q16.to_be_bytes());
        buf[20] = self.boundary_override_count;
        buf[21] = self.verified_gate_count;
        buf[22..24].copy_from_slice(&self.padding);
        buf[24..28].copy_from_slice(&self.monotonic_seq.to_be_bytes());
        buf[28..32].copy_from_slice(&self.issued_at_utc.to_be_bytes());
        buf
    }

    /// Packs the entire frame into an exact 96-byte big-endian binary buffer.
    pub fn to_bytes(&self) -> [u8; CONTINUITY_FRAME_SIZE] {
        let mut out = [0u8; CONTINUITY_FRAME_SIZE];
        out[0..CONTINUITY_SIGNED_HEADER_LEN].copy_from_slice(&self.header_bytes());
        out[CONTINUITY_SIGNED_HEADER_LEN..CONTINUITY_FRAME_SIZE].copy_from_slice(&self.signature);
        out
    }

    /// Deserializes and validates structural invariants from a 96-byte big-endian buffer.
    pub fn from_bytes(bytes: &[u8; CONTINUITY_FRAME_SIZE]) -> Result<Self, ContinuityError> {
        if bytes[0..2] != CONTINUITY_MAGIC_AND_VERSION {
            return Err(ContinuityError::InvalidMagicOrVersion);
        }
        let frame_kind = ContinuityFrameKind::from_code(bytes[2])?;
        let dominant_category = bytes[3];
        if CanonicalActivityCategory::from_code(dominant_category).is_none() {
            return Err(ContinuityError::InvalidCategoryCode(dominant_category));
        }
        let churn_signature_code = bytes[4];
        if ChurnSignature::label_from_code(churn_signature_code).is_none() {
            return Err(ContinuityError::InvalidChurnSignatureCode(
                churn_signature_code,
            ));
        }
        let mirror_mode_code = bytes[5];
        if MirrorState::from_code(mirror_mode_code).is_none() {
            return Err(ContinuityError::InvalidMirrorModeCode(mirror_mode_code));
        }
        if bytes[22..24] != [0, 0] {
            return Err(ContinuityError::NonZeroPadding);
        }

        let mut sig = [0u8; CONTINUITY_SIGNATURE_LEN];
        sig.copy_from_slice(&bytes[CONTINUITY_SIGNED_HEADER_LEN..CONTINUITY_FRAME_SIZE]);

        Ok(Self {
            magic_and_version: [bytes[0], bytes[1]],
            frame_kind,
            dominant_category,
            churn_signature_code,
            mirror_mode_code,
            reserved_flags: u16::from_be_bytes([bytes[6], bytes[7]]),
            terminal_id_short: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            active_duration_mins: u16::from_be_bytes([bytes[12], bytes[13]]),
            convergence_eta_q16: u16::from_be_bytes([bytes[14], bytes[15]]),
            crystallization_theta_q16: u16::from_be_bytes([bytes[16], bytes[17]]),
            strain_level_q16: u16::from_be_bytes([bytes[18], bytes[19]]),
            boundary_override_count: bytes[20],
            verified_gate_count: bytes[21],
            padding: [0, 0],
            monotonic_seq: u32::from_be_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            issued_at_utc: u32::from_be_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]),
            signature: sig,
        })
    }

    /// Sets `terminal_id_short` from `signing_key`, zeroes alignment padding,
    /// and writes the Ed25519 signature over bytes `[0..32]`.
    pub fn sign_with_key(&mut self, signing_key: &SigningKey) {
        self.padding = [0, 0];
        self.terminal_id_short = terminal_id_short(&signing_key.verifying_key().to_bytes());
        let header = self.header_bytes();
        let sig: Signature = signing_key.sign(&header);
        self.signature = sig.to_bytes();
    }

    /// Verifies the Ed25519 signature over bytes `[0..32]` against a 32-byte public key.
    pub fn verify_with_pubkey(&self, pubkey: &[u8; 32]) -> Result<(), ContinuityError> {
        let verifying_key =
            VerifyingKey::from_bytes(pubkey).map_err(|_| ContinuityError::InvalidSignature)?;
        if self.terminal_id_short != terminal_id_short(pubkey) {
            return Err(ContinuityError::InvalidSignature);
        }
        let sig = Signature::from_bytes(&self.signature);
        let header = self.header_bytes();
        verifying_key
            .verify_strict(&header, &sig)
            .map_err(|_| ContinuityError::InvalidSignature)
    }

    /// Decodes the primary [`CanonicalActivityCategory`].
    #[inline]
    pub const fn category(&self) -> Option<CanonicalActivityCategory> {
        CanonicalActivityCategory::from_code(self.dominant_category)
    }

    /// Decodes the active [`MirrorState`].
    #[inline]
    pub const fn mirror_state(&self) -> Option<MirrorState> {
        MirrorState::from_code(self.mirror_mode_code)
    }

    /// Decodes rolling convergence $\eta \in [0.0, 1.0]$.
    #[inline]
    pub const fn convergence_eta(&self) -> f32 {
        q16_decode(self.convergence_eta_q16)
    }

    /// Decodes mean crystallization $\Theta \in [0.0, 1.0]$.
    #[inline]
    pub const fn crystallization_theta(&self) -> f32 {
        q16_decode(self.crystallization_theta_q16)
    }

    /// Decodes strain/fatigue level $\in [0.0, 1.0]$.
    #[inline]
    pub const fn strain_level(&self) -> f32 {
        q16_decode(self.strain_level_q16)
    }

    /// Returns `monotonic_seq` widened to `u64` for lease custody comparisons.
    #[inline]
    pub const fn monotonic_seq_u64(&self) -> u64 {
        self.monotonic_seq as u64
    }

    /// Returns `issued_at_utc` widened to `u64`.
    #[inline]
    pub const fn issued_at_utc_u64(&self) -> u64 {
        self.issued_at_utc as u64
    }
}

/// Inserts a [`PairedTerminalKey`] under its 32-bit CRC32 bucket without overwriting
/// existing different public keys that collide on `terminal_id_short`.
pub fn register_paired_key_entry(
    registry: &mut BTreeMap<u32, Vec<[u8; 32]>>,
    key: PairedTerminalKey,
) {
    let bucket = registry.entry(key.terminal_id_short).or_default();
    if !bucket.contains(&key.public_key) {
        bucket.push(key.public_key);
    }
}

/// Verifies a continuity frame's Ed25519 signature against the candidate public keys
/// registered under `frame.terminal_id_short`, returning the verified `[u8; 32]` key.
pub fn verify_frame_against_paired_bucket(
    frame: &TrajectoryContinuityFrame,
    paired_terminal_pubkeys: &BTreeMap<u32, Vec<[u8; 32]>>,
) -> Result<[u8; 32], ContinuityError> {
    let candidates = paired_terminal_pubkeys
        .get(&frame.terminal_id_short)
        .filter(|bucket| !bucket.is_empty())
        .ok_or(ContinuityError::UnknownTerminalKey(frame.terminal_id_short))?;
    candidates
        .iter()
        .copied()
        .find(|pk| frame.verify_with_pubkey(pk).is_ok())
        .ok_or(ContinuityError::InvalidSignature)
}

/// Builds and signs a fixed 96-byte `LeaseCheckout` frame using canonical halt/bottleneck flags.
#[allow(clippy::too_many_arguments)]
pub fn build_signed_checkout_frame(
    signing_key: &SigningKey,
    dominant_category: CanonicalActivityCategory,
    churn_signature_code: u8,
    mirror_state: MirrorState,
    convergence_eta: f32,
    crystallization_theta: f32,
    strain_level: f32,
    monotonic_seq: u64,
    issued_at_utc: u64,
) -> Result<TrajectoryContinuityFrame, ContinuityError> {
    let mut flags = 0u16;
    if matches!(
        mirror_state,
        MirrorState::RecoveryHalt | MirrorState::Resting
    ) {
        flags |= FLAG_HALT_ACTIVE;
    }
    if churn_signature_code != 0 {
        flags |= FLAG_BOTTLENECK_ACTIVE;
    }
    let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
        frame_kind: ContinuityFrameKind::LeaseCheckout,
        dominant_category,
        churn_signature_code: churn_signature_code.min(3),
        mirror_state,
        reserved_flags: flags,
        terminal_id_short: terminal_id_short(&signing_key.verifying_key().to_bytes()),
        active_duration_mins: 0,
        convergence_eta,
        crystallization_theta,
        strain_level,
        boundary_override_count: 0,
        verified_gate_count: 0,
        monotonic_seq,
        issued_at_utc,
    })?;
    frame.sign_with_key(signing_key);
    Ok(frame)
}

/// Records an accepted `StatelessPulse` sequence per signer public key and prunes the 24h window.
pub fn record_stateless_pulse(
    now_utc: u64,
    frame: &TrajectoryContinuityFrame,
    signer_pubkey: [u8; 32],
    last_seq_by_terminal: &mut BTreeMap<[u8; 32], u64>,
    history: &mut Vec<(u64, u16)>,
) {
    if frame.frame_kind != ContinuityFrameKind::StatelessPulse {
        return;
    }
    last_seq_by_terminal.insert(signer_pubkey, frame.monotonic_seq_u64());
    let cutoff = now_utc.saturating_sub(STATELESS_PULSE_WINDOW_SECS);
    history.retain(|&(ts, _)| ts >= cutoff);
    history.push((frame.issued_at_utc_u64(), frame.active_duration_mins));
}

/// Validates an incoming `LeaseCheckin` or `StatelessPulse` frame against registered peer keys,
/// host custody state, monotonic anti-replay counter, and wall-clock rate bounds, returning the
/// verified sender Ed25519 `[u8; 32]` public key.
///
/// Shared by `mod_exocortex` (`SessionContinuityBridge`) and continuity frame handlers
/// while preserving strict crate isolation between them.
pub fn validate_continuity_inbound(
    now_utc: u64,
    frame: &TrajectoryContinuityFrame,
    custody_state: LeaseCustodyState,
    paired_terminal_pubkeys: &BTreeMap<u32, Vec<[u8; 32]>>,
    stateless_pulse_last_seq: &BTreeMap<[u8; 32], u64>,
    stateless_pulse_history: &[(u64, u16)],
) -> Result<[u8; 32], ContinuityError> {
    if frame.frame_kind == ContinuityFrameKind::LeaseCheckout {
        return Err(ContinuityError::InvalidAttestation);
    }

    let signer_pubkey = verify_frame_against_paired_bucket(frame, paired_terminal_pubkeys)?;

    if frame.active_duration_mins > MAX_CONTINUITY_DURATION_MINS {
        return Err(ContinuityError::PhysicsEnvelopeViolation);
    }

    let frame_seq = frame.monotonic_seq_u64();
    let issued_utc = frame.issued_at_utc_u64();
    if issued_utc > now_utc.saturating_add(CONTINUITY_CLOCK_SLACK_SECS) {
        return Err(ContinuityError::PhysicsEnvelopeViolation);
    }

    match frame.frame_kind {
        ContinuityFrameKind::LeaseCheckin => {
            if frame_seq <= custody_state.seq() {
                return Err(ContinuityError::StaleSequenceReplay);
            }
            let LeaseCustodyState::CheckedOutToPeer { seq, checkout_utc } = custody_state else {
                return Err(ContinuityError::NoActiveCheckoutLease);
            };
            if frame_seq != seq.saturating_add(1) {
                return Err(ContinuityError::InvalidAttestation);
            }
            if issued_utc < checkout_utc || now_utc < checkout_utc {
                return Err(ContinuityError::PhysicsEnvelopeViolation);
            }
            let claimed_secs = (frame.active_duration_mins as u64).saturating_mul(60);
            let frame_elapsed = issued_utc.saturating_sub(checkout_utc);
            let wall_elapsed = now_utc.saturating_sub(checkout_utc);
            if claimed_secs > frame_elapsed.saturating_add(CONTINUITY_CLOCK_SLACK_SECS)
                || claimed_secs > wall_elapsed.saturating_add(CONTINUITY_CLOCK_SLACK_SECS)
            {
                return Err(ContinuityError::PhysicsEnvelopeViolation);
            }
        }
        ContinuityFrameKind::StatelessPulse => {
            if matches!(custody_state, LeaseCustodyState::CheckedOutToPeer { .. }) {
                return Err(ContinuityError::CustodyAlreadyCheckedOut);
            }
            let last_terminal_seq = stateless_pulse_last_seq
                .get(&signer_pubkey)
                .copied()
                .unwrap_or(0);
            if frame_seq <= last_terminal_seq {
                return Err(ContinuityError::StaleSequenceReplay);
            }
            let window_start = now_utc.saturating_sub(STATELESS_PULSE_WINDOW_SECS);
            if issued_utc < window_start {
                return Err(ContinuityError::PhysicsEnvelopeViolation);
            }
            let rolling_mins: u64 = stateless_pulse_history
                .iter()
                .filter(|&&(ts, _)| ts >= window_start)
                .map(|&(_, mins)| mins as u64)
                .sum();
            if rolling_mins.saturating_add(frame.active_duration_mins as u64)
                > MAX_STATELESS_PULSE_MINS_24H
            {
                return Err(ContinuityError::PhysicsEnvelopeViolation);
            }
        }
        ContinuityFrameKind::LeaseCheckout => {
            return Err(ContinuityError::InvalidAttestation);
        }
    }

    Ok(signer_pubkey)
}

/// Synthesizes a zero-text verified [`TelemetrySignal`] from an authenticated continuity frame
/// for consumption by `Mod-02` (`KineticReducer`).
pub fn synthesize_telemetry_signal_from_frame(
    frame: &TrajectoryContinuityFrame,
) -> TelemetrySignal {
    let event_type = if (frame.reserved_flags & FLAG_BOUNDARY_OVERRIDDEN) != 0
        || frame.boundary_override_count > 0
    {
        TelemetryEventType::BoundaryOverridden
    } else if frame.active_duration_mins == 0 {
        TelemetryEventType::WindowIdle
    } else {
        TelemetryEventType::SessionCompleted
    };

    let invariant_status = if (frame.reserved_flags & FLAG_BROKEN_CONSTRAINT) != 0 {
        InvariantStatus::BrokenConstraint
    } else if (frame.reserved_flags & FLAG_INVARIANT_VERIFIED) != 0 && frame.verified_gate_count > 0
    {
        InvariantStatus::Verified
    } else {
        InvariantStatus::UnverifiedChurn
    };

    let trust_tier = if invariant_status == InvariantStatus::Verified {
        SourceTrustTier::VerifiedObjectiveProof
    } else {
        SourceTrustTier::CorroboratedClaim
    };

    let domain_id = DomainId::from_slot(frame.dominant_category).unwrap_or(DomainId::Architecture);
    let theta = frame.crystallization_theta().clamp(0.1, 1.0) as f64;
    let is_high_entropy = frame.churn_signature_code == 1 || frame.churn_signature_code == 2;
    let goal_cosine_distance = if frame.churn_signature_code == 3 {
        0.85
    } else {
        0.15
    };

    TelemetrySignal {
        signal_id: format!(
            "continuity-{:08x}-{}",
            frame.terminal_id_short, frame.monotonic_seq
        ),
        source_id: format!("session_continuity_{:08x}", frame.terminal_id_short),
        event_type,
        timestamp: frame.issued_at_utc as i64,
        raw_magnitude: frame.active_duration_mins as f64,
        convergence_ratio: frame.convergence_eta(),
        trust_tier,
        invariant_status,
        semantic_classification: Some(SemanticTag {
            domain_id,
            depth_weight: theta,
            is_high_entropy,
            goal_cosine_distance,
            salient_excerpt: None,
        }),
    }
}

/// Synthesizes an `UnverifiedChurn` gap penalty [`TelemetrySignal`] when reclaiming an abandoned lease.
pub fn synthesize_abandoned_lease_signal(
    now_utc: u64,
    checkout_utc: u64,
    reclaimed_seq: u64,
) -> TelemetrySignal {
    let elapsed_mins = now_utc
        .saturating_sub(checkout_utc)
        .checked_div(60)
        .unwrap_or(0)
        .min(MAX_CONTINUITY_DURATION_MINS as u64);

    TelemetrySignal {
        signal_id: format!("continuity-reclaim-{reclaimed_seq}"),
        source_id: "session_continuity_reclaim".to_string(),
        event_type: TelemetryEventType::SessionAborted,
        timestamp: now_utc as i64,
        raw_magnitude: elapsed_mins as f64,
        convergence_ratio: 0.25,
        trust_tier: SourceTrustTier::CorroboratedClaim,
        invariant_status: InvariantStatus::UnverifiedChurn,
        semantic_classification: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_signing_key(seed_byte: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed_byte; 32])
    }

    #[test]
    fn test_continuity_frame_exact_96_byte_layout_and_q16_precision() {
        assert_eq!(core::mem::size_of::<TrajectoryContinuityFrame>(), 96);
        assert_eq!(
            core::mem::offset_of!(TrajectoryContinuityFrame, monotonic_seq),
            24
        );
        assert_eq!(
            core::mem::offset_of!(TrajectoryContinuityFrame, issued_at_utc),
            28
        );
        assert_eq!(
            core::mem::offset_of!(TrajectoryContinuityFrame, signature),
            32
        );

        // Standard IEEE CRC32 check vector
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);

        for sample in [0.0_f32, 0.001, 0.12345, 0.5, 0.87654, 0.9999, 1.0] {
            let encoded = q16_encode(sample);
            let decoded = q16_decode(encoded);
            assert!(
                (decoded - sample).abs() < 0.0001,
                "Q16 quantization error too large for {sample}: got {decoded}"
            );
        }
        assert_eq!(q16_encode(f32::NAN), 0);
        assert_eq!(q16_encode(-0.5), 0);
        assert_eq!(q16_encode(1.5), u16::MAX);

        let key = test_signing_key(0x2A);
        let pubkey = key.verifying_key().to_bytes();
        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::LeaseCheckin,
            dominant_category: CanonicalActivityCategory::RigorousVerification,
            churn_signature_code: 1,
            mirror_state: MirrorState::Working,
            reserved_flags: FLAG_INVARIANT_VERIFIED | FLAG_BOTTLENECK_ACTIVE,
            terminal_id_short: terminal_id_short(&pubkey),
            active_duration_mins: 95,
            convergence_eta: 0.8421,
            crystallization_theta: 0.7312,
            strain_level: 0.3189,
            boundary_override_count: 1,
            verified_gate_count: 4,
            monotonic_seq: 42,
            issued_at_utc: 1_763_055_700,
        })
        .expect("build frame");

        frame.sign_with_key(&key);
        let wire = frame.to_bytes();
        assert_eq!(wire.len(), 96);

        let decoded = TrajectoryContinuityFrame::from_bytes(&wire).expect("decode 96 bytes");
        assert_eq!(decoded, frame);
        assert!(decoded.verify_with_pubkey(&pubkey).is_ok());
        assert!((decoded.convergence_eta() - 0.8421).abs() < 0.0001);
        assert!((decoded.crystallization_theta() - 0.7312).abs() < 0.0001);
        assert!((decoded.strain_level() - 0.3189).abs() < 0.0001);
        assert_eq!(
            decoded.category(),
            Some(CanonicalActivityCategory::RigorousVerification)
        );
        assert_eq!(decoded.mirror_state(), Some(MirrorState::Working));
    }

    #[test]
    fn test_frame_wire_validation_and_bit_tamper_rejection() {
        let key = test_signing_key(0x55);
        let pubkey = key.verifying_key().to_bytes();
        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::LeaseCheckout,
            dominant_category: CanonicalActivityCategory::StructuralDesign,
            churn_signature_code: 0,
            mirror_state: MirrorState::Idle,
            reserved_flags: 0,
            terminal_id_short: terminal_id_short(&pubkey),
            active_duration_mins: 30,
            convergence_eta: 0.75,
            crystallization_theta: 0.65,
            strain_level: 0.20,
            boundary_override_count: 0,
            verified_gate_count: 2,
            monotonic_seq: 10,
            issued_at_utc: 1_763_050_000,
        })
        .expect("build frame");
        frame.sign_with_key(&key);

        // Tamper eta by 1 bit
        let mut tampered_eta = frame;
        tampered_eta.convergence_eta_q16 ^= 1;
        assert_eq!(
            tampered_eta.verify_with_pubkey(&pubkey),
            Err(ContinuityError::InvalidSignature)
        );

        // Tamper active_duration_mins by 1 bit
        let mut tampered_duration = frame;
        tampered_duration.active_duration_mins ^= 1;
        assert_eq!(
            tampered_duration.verify_with_pubkey(&pubkey),
            Err(ContinuityError::InvalidSignature)
        );

        // Tamper issued_at_utc by 1 bit
        let mut tampered_ts = frame;
        tampered_ts.issued_at_utc ^= 1;
        assert_eq!(
            tampered_ts.verify_with_pubkey(&pubkey),
            Err(ContinuityError::InvalidSignature)
        );

        // Reject invalid wire fields
        let mut bad_magic = frame.to_bytes();
        bad_magic[0] = 0x00;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_magic),
            Err(ContinuityError::InvalidMagicOrVersion)
        );

        let mut bad_pad = frame.to_bytes();
        bad_pad[22] = 0x01;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_pad),
            Err(ContinuityError::NonZeroPadding)
        );
    }

    #[test]
    fn test_wire_discriminant_rejections_and_wrong_pubkey() {
        let key = test_signing_key(0x56);
        let other_key = test_signing_key(0x57);
        let other_pub = other_key.verifying_key().to_bytes();
        let mut frame = TrajectoryContinuityFrame::build_unsigned(ContinuityFrameInput {
            frame_kind: ContinuityFrameKind::LeaseCheckin,
            dominant_category: CanonicalActivityCategory::StructuralDesign,
            churn_signature_code: 0,
            mirror_state: MirrorState::Working,
            reserved_flags: 0,
            terminal_id_short: terminal_id_short(&key.verifying_key().to_bytes()),
            active_duration_mins: 15,
            convergence_eta: 0.80,
            crystallization_theta: 0.70,
            strain_level: 0.25,
            boundary_override_count: 0,
            verified_gate_count: 1,
            monotonic_seq: 5,
            issued_at_utc: 1_763_050_000,
        })
        .expect("build frame");
        frame.sign_with_key(&key);
        assert_eq!(
            frame.verify_with_pubkey(&other_pub),
            Err(ContinuityError::InvalidSignature)
        );

        let base = frame.to_bytes();

        let mut bad_kind = base;
        bad_kind[2] = 0x7F;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_kind),
            Err(ContinuityError::InvalidFrameKind(0x7F))
        );

        let mut bad_cat = base;
        bad_cat[3] = 99;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_cat),
            Err(ContinuityError::InvalidCategoryCode(99))
        );

        let mut bad_churn = base;
        bad_churn[4] = 9;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_churn),
            Err(ContinuityError::InvalidChurnSignatureCode(9))
        );

        let mut bad_mirror = base;
        bad_mirror[5] = 42;
        assert_eq!(
            TrajectoryContinuityFrame::from_bytes(&bad_mirror),
            Err(ContinuityError::InvalidMirrorModeCode(42))
        );
    }
}
