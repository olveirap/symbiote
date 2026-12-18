//! Shared, stateless semantic inference and embedding capability crate (`symbiote_semantic_provider`).
//!
//! Interacts with local LLM runtimes and deterministic trigram embedding generators
//! exclusively through [`SemanticCapability`].

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// Dimensionality of normalized semantic vectors produced across the workspace.
pub const EMBEDDING_DIM: usize = 384;

/// Hard upper bound for idle semantic footprint under constrained/mobile budgets (30 MiB).
pub const CONSTRAINED_IDLE_RAM_CAP_BYTES: usize = 30 * 1024 * 1024;

/// Default local inference endpoint used by [`SemanticRuntimeProfile::ephemeral_default`].
pub const DEFAULT_LOCAL_ENDPOINT_URI: &str = "http://127.0.0.1:11434/api/generate";

/// Hard upper bound on JSON HTTP response bodies read from local ephemeral workers (1 MiB).
pub const MAX_HTTP_JSON_BODY_BYTES: usize = 1024 * 1024;

/// Runtime-configurable resource profile governing memory residency and LLM fallback behavior.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum SemanticRuntimeProfile {
    /// Keeps quantized local weights/embeddings warm in memory for zero-latency inference.
    ResidentDaemon,
    /// Zero idle RAM: queries an external local endpoint (Ollama / `llama.cpp` / OS NPU)
    /// on batch arrival with a hard timeout, then releases transient buffers.
    EphemeralWorker {
        timeout_ms: u64,
        endpoint_uri: Cow<'static, str>,
    },
    /// Zero-LLM deterministic fallback using regex, file extensions, and inline tags.
    HeuristicOnly,
}

impl SemanticRuntimeProfile {
    /// Standard local workstation ephemeral profile with a 1500 ms hard timeout.
    pub const fn ephemeral_default() -> Self {
        Self::EphemeralWorker {
            timeout_ms: 1500,
            endpoint_uri: Cow::Borrowed(DEFAULT_LOCAL_ENDPOINT_URI),
        }
    }

    /// Reported idle memory footprint for capacity budgeting on mobile/constrained hosts.
    pub const fn idle_ram_bytes(&self, resident_weights_bytes: usize) -> usize {
        match self {
            Self::ResidentDaemon => resident_weights_bytes,
            Self::EphemeralWorker { .. } | Self::HeuristicOnly => 0,
        }
    }
}

/// Errors raised during semantic capability configuration or strict execution.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum SemanticError {
    /// External endpoint or worker exceeded the configured timeout budget.
    Timeout { timeout_ms: u64, reason: String },
    /// Local endpoint could not be reached or parsed.
    EndpointUnavailable(String),
    /// Output violated the supplied JSON schema contract.
    SchemaViolation(String),
    /// Invalid runtime profile parameters (e.g., empty URI or zero timeout).
    InvalidConfiguration(String),
}

impl fmt::Display for SemanticError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout { timeout_ms, reason } => {
                write!(
                    f,
                    "semantic inference timed out after {timeout_ms}ms: {reason}"
                )
            }
            Self::EndpointUnavailable(msg) => write!(f, "semantic endpoint unavailable: {msg}"),
            Self::SchemaViolation(msg) => write!(f, "schema violation: {msg}"),
            Self::InvalidConfiguration(msg) => write!(f, "invalid semantic configuration: {msg}"),
        }
    }
}

impl Error for SemanticError {}

/// Lightweight schema contract used for grammar/schema-constrained structured extraction.
pub trait JsonSchema {
    /// Stable schema identifier passed to grammar-constrained inference backends.
    fn schema_name() -> &'static str;

    /// JSON Schema object describing the expected output shape.
    fn json_schema() -> serde_json::Value;
}

impl JsonSchema for String {
    fn schema_name() -> &'static str {
        "string"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({ "type": "string" })
    }
}

impl JsonSchema for f32 {
    fn schema_name() -> &'static str {
        "number"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({ "type": "number" })
    }
}

impl JsonSchema for bool {
    fn schema_name() -> &'static str {
        "boolean"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({ "type": "boolean" })
    }
}

impl<T: JsonSchema> JsonSchema for Vec<T> {
    fn schema_name() -> &'static str {
        "array"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "array",
            "items": T::json_schema()
        })
    }
}

impl<T: JsonSchema> JsonSchema for Option<T> {
    fn schema_name() -> &'static str {
        T::schema_name()
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "anyOf": [T::json_schema(), { "type": "null" }]
        })
    }
}

impl<V: JsonSchema> JsonSchema for BTreeMap<String, V> {
    fn schema_name() -> &'static str {
        "string_map"
    }

    fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "additionalProperties": V::json_schema()
        })
    }
}

/// Stateless, object-safe capability interface shared across independent modules (`Mod-01` & `Mod-03`).
pub trait SemanticCapability: Send + Sync {
    fn active_profile(&self) -> SemanticRuntimeProfile;

    /// Object-safe structured JSON extraction returning `Ok(None)` when the provider
    /// defers to deterministic heuristic fallback (`HeuristicOnly` or timeout).
    fn extract_structured_json(
        &self,
        system_constraint: &str,
        schema_name: &str,
        schema: &serde_json::Value,
        raw_input: &str,
    ) -> Result<Option<serde_json::Value>, SemanticError>;

    /// Executes grammar/schema-constrained structured extraction.
    /// Automatically falls back to deterministic `fallback_fn` on timeout or `HeuristicOnly`.
    fn extract_structured<T, F>(
        &self,
        system_constraint: &str,
        raw_input: &str,
        fallback_fn: F,
    ) -> Result<T, SemanticError>
    where
        Self: Sized,
        T: DeserializeOwned + JsonSchema,
        F: FnOnce(&str) -> T,
    {
        extract_structured_typed(self, system_constraint, raw_input, fallback_fn)
    }

    /// Computes normalized 384-dim semantic embedding (or deterministic MinHash/trigram vector in `HeuristicOnly` mode).
    fn embed_text(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], SemanticError>;
}

/// Executes [`SemanticCapability::extract_structured_json`] for any `?Sized` provider
/// (including `&dyn SemanticCapability`), decoding `T` or falling back to `fallback_fn`.
pub fn extract_structured_typed<P, T, F>(
    provider: &P,
    system_constraint: &str,
    raw_input: &str,
    fallback_fn: F,
) -> Result<T, SemanticError>
where
    P: SemanticCapability + ?Sized,
    T: DeserializeOwned + JsonSchema,
    F: FnOnce(&str) -> T,
{
    match provider.extract_structured_json(
        system_constraint,
        T::schema_name(),
        &T::json_schema(),
        raw_input,
    )? {
        Some(value) => match decode_structured_response::<T>(&value) {
            Ok(parsed) => Ok(parsed),
            Err(_) => Ok(fallback_fn(raw_input)),
        },
        None => Ok(fallback_fn(raw_input)),
    }
}

impl dyn SemanticCapability {
    /// Typed extraction wrapper directly callable on `&dyn SemanticCapability`.
    pub fn extract_structured<T, F>(
        &self,
        system_constraint: &str,
        raw_input: &str,
        fallback_fn: F,
    ) -> Result<T, SemanticError>
    where
        T: DeserializeOwned + JsonSchema,
        F: FnOnce(&str) -> T,
    {
        extract_structured_typed(self, system_constraint, raw_input, fallback_fn)
    }
}

/// Optional in-memory backend hook for [`SemanticRuntimeProfile::ResidentDaemon`].
pub trait ResidentModelBackend: Send + Sync {
    /// Approximate memory retained while resident in RAM.
    fn model_ram_bytes(&self) -> usize;

    /// Executes local structured JSON inference returning a raw JSON payload.
    fn infer_json(
        &self,
        system_constraint: &str,
        schema_name: &str,
        schema: &serde_json::Value,
        raw_input: &str,
    ) -> Result<serde_json::Value, SemanticError>;

    /// Computes a 384-dim dense embedding vector when resident embeddings are loaded.
    fn infer_embedding(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], SemanticError>;
}

/// Transport hook used by [`SemanticRuntimeProfile::EphemeralWorker`] to POST JSON payloads.
pub trait EphemeralEndpointClient: Send + Sync {
    /// Sends `payload` to `endpoint_uri` with hard `timeout_ms` enforcement, returning parsed JSON.
    fn post_json(
        &self,
        endpoint_uri: &str,
        payload: &serde_json::Value,
        timeout_ms: u64,
    ) -> Result<serde_json::Value, SemanticError>;
}

/// Default dependency-free HTTP/1.1 client over loopback/local TCP sockets.
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpEndpointClient;

impl EphemeralEndpointClient for HttpEndpointClient {
    fn post_json(
        &self,
        endpoint_uri: &str,
        payload: &serde_json::Value,
        timeout_ms: u64,
    ) -> Result<serde_json::Value, SemanticError> {
        post_json_with_timeout(endpoint_uri, payload, timeout_ms)
    }
}

/// Adaptive, stateless semantic provider implementing all three resource profiles.
#[derive(Clone)]
pub struct AdaptiveSemanticProvider {
    profile: SemanticRuntimeProfile,
    resident_backend: Option<Arc<dyn ResidentModelBackend>>,
    ephemeral_client: Arc<dyn EphemeralEndpointClient>,
}

impl fmt::Debug for AdaptiveSemanticProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdaptiveSemanticProvider")
            .field("profile", &self.profile)
            .field("has_resident_backend", &self.resident_backend.is_some())
            .finish()
    }
}

impl Default for AdaptiveSemanticProvider {
    fn default() -> Self {
        Self::heuristic_only()
    }
}

impl AdaptiveSemanticProvider {
    /// Zero-LLM profile respecting `<30 MB RAM` mobile/constrained budgets with `0` idle LLM bytes.
    pub fn heuristic_only() -> Self {
        Self {
            profile: SemanticRuntimeProfile::HeuristicOnly,
            resident_backend: None,
            ephemeral_client: Arc::new(HttpEndpointClient),
        }
    }

    /// Ephemeral local-worker profile (`0` idle RAM; HTTP JSON call bounded by `timeout_ms`).
    pub fn ephemeral_worker(
        timeout_ms: u64,
        endpoint_uri: impl Into<Cow<'static, str>>,
    ) -> Result<Self, SemanticError> {
        Self::ephemeral_worker_with_client(timeout_ms, endpoint_uri, Arc::new(HttpEndpointClient))
    }

    /// Ephemeral worker configured with an explicit [`EphemeralEndpointClient`].
    pub fn ephemeral_worker_with_client(
        timeout_ms: u64,
        endpoint_uri: impl Into<Cow<'static, str>>,
        ephemeral_client: Arc<dyn EphemeralEndpointClient>,
    ) -> Result<Self, SemanticError> {
        let uri: Cow<'static, str> = endpoint_uri.into();
        validate_ephemeral_params(timeout_ms, uri.as_ref())?;
        Ok(Self {
            profile: SemanticRuntimeProfile::EphemeralWorker {
                timeout_ms,
                endpoint_uri: uri,
            },
            resident_backend: None,
            ephemeral_client,
        })
    }

    /// Resident workstation daemon profile keeping the provided backend warm in memory.
    pub fn resident_daemon(
        backend: Option<Arc<dyn ResidentModelBackend>>,
    ) -> Result<Self, SemanticError> {
        if let Some(ref model) = backend {
            let bytes = model.model_ram_bytes();
            if bytes == 0 {
                return Err(SemanticError::InvalidConfiguration(
                    "resident backend reported zero bytes; use HeuristicOnly for zero-RAM mode"
                        .to_string(),
                ));
            }
        }
        Ok(Self {
            profile: SemanticRuntimeProfile::ResidentDaemon,
            resident_backend: backend,
            ephemeral_client: Arc::new(HttpEndpointClient),
        })
    }

    /// Reports retained model memory for observability and budget telemetry.
    pub fn idle_ram_bytes(&self) -> usize {
        let model_bytes = self
            .resident_backend
            .as_ref()
            .map(|b| b.model_ram_bytes())
            .unwrap_or(0);
        self.profile.idle_ram_bytes(model_bytes)
    }
}

impl SemanticCapability for AdaptiveSemanticProvider {
    fn active_profile(&self) -> SemanticRuntimeProfile {
        self.profile.clone()
    }

    fn extract_structured_json(
        &self,
        system_constraint: &str,
        schema_name: &str,
        schema: &serde_json::Value,
        raw_input: &str,
    ) -> Result<Option<serde_json::Value>, SemanticError> {
        match &self.profile {
            SemanticRuntimeProfile::HeuristicOnly => Ok(None),
            SemanticRuntimeProfile::ResidentDaemon => {
                if let Some(ref backend) = self.resident_backend {
                    if let Ok(value) =
                        backend.infer_json(system_constraint, schema_name, schema, raw_input)
                    {
                        return Ok(Some(value));
                    }
                }
                Ok(None)
            }
            SemanticRuntimeProfile::EphemeralWorker {
                timeout_ms,
                endpoint_uri,
            } => {
                let timeout_ms = *timeout_ms;
                let endpoint_uri = endpoint_uri.as_ref();
                validate_ephemeral_params(timeout_ms, endpoint_uri)?;
                let request_body = serde_json::json!({
                    "system": system_constraint,
                    "schema_name": schema_name,
                    "format": schema,
                    "prompt": raw_input,
                    "stream": false
                });
                match self
                    .ephemeral_client
                    .post_json(endpoint_uri, &request_body, timeout_ms)
                {
                    Ok(value) => Ok(Some(value)),
                    Err(_) => Ok(None),
                }
            }
        }
    }

    fn embed_text(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], SemanticError> {
        match &self.profile {
            SemanticRuntimeProfile::HeuristicOnly => Ok(deterministic_trigram_embedding(text)),
            SemanticRuntimeProfile::ResidentDaemon => {
                if let Some(ref backend) = self.resident_backend {
                    if let Ok(vec) = backend.infer_embedding(text) {
                        return Ok(l2_normalize_384(vec));
                    }
                }
                Ok(deterministic_trigram_embedding(text))
            }
            SemanticRuntimeProfile::EphemeralWorker {
                timeout_ms,
                endpoint_uri,
            } => {
                let timeout_ms = *timeout_ms;
                let endpoint_uri = endpoint_uri.as_ref();
                validate_ephemeral_params(timeout_ms, endpoint_uri)?;
                let request_body = serde_json::json!({
                    "mode": "embed",
                    "input": text
                });
                if let Ok(value) =
                    self.ephemeral_client
                        .post_json(endpoint_uri, &request_body, timeout_ms)
                {
                    if let Some(arr) = extract_embedding_array(&value) {
                        return Ok(l2_normalize_384(arr));
                    }
                }
                Ok(deterministic_trigram_embedding(text))
            }
        }
    }
}

/// Deterministic manual override configuration used by [`DeterministicOverrideProvider`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ManualExtractionOverride {
    pub category_override: Option<String>,
    pub domain_id_override: Option<String>,
    pub convergence_ratio_override: Option<f32>,
    pub magnitude_override: Option<f64>,
    pub force_ambiguity_conflict: bool,
    pub forced_excerpt: Option<String>,
    #[serde(default)]
    pub raw_json_override: Option<serde_json::Value>,
}

/// Runtime toggle mode for [`DeterministicOverrideProvider`].
pub enum OverrideProviderMode {
    Passthrough(Box<dyn SemanticCapability>),
    ManualOverride(ManualExtractionOverride),
}

impl fmt::Debug for OverrideProviderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Passthrough(inner) => f
                .debug_tuple("Passthrough")
                .field(&inner.active_profile())
                .finish(),
            Self::ManualOverride(cfg) => f.debug_tuple("ManualOverride").field(cfg).finish(),
        }
    }
}

/// Runtime-switchable [`SemanticCapability`] wrapper allowing deterministic test/harness control
/// between a real provider (`HeuristicOnly` / `EphemeralWorker`) and `ManualOverride`.
#[derive(Debug)]
pub struct DeterministicOverrideProvider {
    pub mode: OverrideProviderMode,
}

impl Default for DeterministicOverrideProvider {
    fn default() -> Self {
        Self::heuristic_passthrough()
    }
}

impl DeterministicOverrideProvider {
    pub fn passthrough(inner: Box<dyn SemanticCapability>) -> Self {
        Self {
            mode: OverrideProviderMode::Passthrough(inner),
        }
    }

    pub fn heuristic_passthrough() -> Self {
        Self::passthrough(Box::new(AdaptiveSemanticProvider::heuristic_only()))
    }

    pub fn manual(config: ManualExtractionOverride) -> Self {
        Self {
            mode: OverrideProviderMode::ManualOverride(config),
        }
    }

    pub fn set_passthrough(&mut self, inner: Box<dyn SemanticCapability>) {
        self.mode = OverrideProviderMode::Passthrough(inner);
    }

    pub fn set_manual_override(&mut self, config: ManualExtractionOverride) {
        self.mode = OverrideProviderMode::ManualOverride(config);
    }

    pub fn is_manual_override(&self) -> bool {
        matches!(self.mode, OverrideProviderMode::ManualOverride(_))
    }

    fn default_domain_for_category(category: &str) -> &'static str {
        match category {
            "StructuralDesign" | "SystemArchitecture" => "architecture",
            "TacticalExecution" | "ScriptingAutomation" => "implementation",
            "KnowledgeExploration" | "LiteratureResearch" => "research",
            "RigorousVerification" | "FormalVerification" => "verification",
            "KineticHighIntensity" => "delivery",
            "SomaticEndurance" => "maintenance",
            "SocialAlignment" | "CoordinationTriage" => "coordination",
            "LeisureAndSanctuary" | "RestorativeSanctuary" => "recovery",
            "BoundaryOverdrive" | "NocturnalCrunch" => "overdrive",
            _ => "architecture",
        }
    }

    fn build_batch_override_json(
        cfg: &ManualExtractionOverride,
        raw_input: &str,
    ) -> serde_json::Value {
        let excerpt = if let Some(ref forced) = cfg.forced_excerpt {
            forced.clone()
        } else if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_input) {
            val.get("raw_markdown")
                .and_then(|v| v.as_str())
                .and_then(|md| md.lines().find(|l| !l.trim().is_empty()))
                .map(|l| l.trim().trim_start_matches('-').trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Manual override note claim".to_string())
        } else {
            raw_input
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Manual override claim")
                .trim()
                .to_string()
        };

        let category = cfg
            .category_override
            .as_deref()
            .unwrap_or("StructuralDesign");
        let domain_id = cfg
            .domain_id_override
            .as_deref()
            .unwrap_or_else(|| Self::default_domain_for_category(category));
        let eta = cfg
            .convergence_ratio_override
            .unwrap_or(0.50)
            .clamp(0.0, 1.0);
        let mag = cfg.magnitude_override.unwrap_or(30.0).max(1.0);
        let entry_kind = if cfg.force_ambiguity_conflict {
            "AmbiguousReference"
        } else {
            "ActivityClaim"
        };
        let invariant_status = if eta >= 0.70 && !cfg.force_ambiguity_conflict {
            "Verified"
        } else {
            "UnverifiedChurn"
        };

        serde_json::json!({
            "entries": [{
                "raw_excerpt": excerpt,
                "entry_kind": entry_kind,
                "category": category,
                "domain_id": domain_id,
                "estimated_magnitude": mag,
                "base_convergence_eta": eta,
                "invariant_status": invariant_status,
                "goal_label": serde_json::Value::Null
            }]
        })
    }
}

impl SemanticCapability for DeterministicOverrideProvider {
    fn active_profile(&self) -> SemanticRuntimeProfile {
        match &self.mode {
            OverrideProviderMode::Passthrough(inner) => inner.active_profile(),
            OverrideProviderMode::ManualOverride(_) => SemanticRuntimeProfile::HeuristicOnly,
        }
    }

    fn extract_structured_json(
        &self,
        system_constraint: &str,
        schema_name: &str,
        schema: &serde_json::Value,
        raw_input: &str,
    ) -> Result<Option<serde_json::Value>, SemanticError> {
        match &self.mode {
            OverrideProviderMode::Passthrough(inner) => {
                inner.extract_structured_json(system_constraint, schema_name, schema, raw_input)
            }
            OverrideProviderMode::ManualOverride(cfg) => {
                if let Some(ref raw_val) = cfg.raw_json_override {
                    return Ok(Some(raw_val.clone()));
                }
                if schema_name == "BatchExtractionOutput" {
                    return Ok(Some(Self::build_batch_override_json(cfg, raw_input)));
                }
                Ok(None)
            }
        }
    }

    fn embed_text(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], SemanticError> {
        match &self.mode {
            OverrideProviderMode::Passthrough(inner) => inner.embed_text(text),
            OverrideProviderMode::ManualOverride(_) => Ok(deterministic_trigram_embedding(text)),
        }
    }
}

/// Computes a deterministic L2-normalized 384-dim trigram + token embedding vector.
///
/// Used directly in `HeuristicOnly` mode and as zero-failure fallback when an external
/// endpoint times out. Produces unit vectors so cosine similarity reduces to dot product.
pub fn deterministic_trigram_embedding(text: &str) -> [f32; EMBEDDING_DIM] {
    let mut vec = [0.0_f32; EMBEDDING_DIM];
    let normalized = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>();

    for token in normalized.split_whitespace() {
        accumulate_signed_hash(&mut vec, token.as_bytes(), 2.0);
        let bytes = token.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                accumulate_signed_hash(&mut vec, win, 1.0);
            }
        }
    }

    l2_normalize_384(vec)
}

/// Cosine similarity in `[-1.0, 1.0]` for pre-normalized or arbitrary 384-dim vectors.
pub fn cosine_similarity_384(a: &[f32; EMBEDDING_DIM], b: &[f32; EMBEDDING_DIM]) -> f32 {
    let mut dot = 0.0_f32;
    let mut norm_a = 0.0_f32;
    let mut norm_b = 0.0_f32;
    for i in 0..EMBEDDING_DIM {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

fn validate_ephemeral_params(timeout_ms: u64, endpoint_uri: &str) -> Result<(), SemanticError> {
    if timeout_ms == 0 {
        return Err(SemanticError::InvalidConfiguration(
            "EphemeralWorker timeout_ms must be > 0".to_string(),
        ));
    }
    if parse_http_endpoint(endpoint_uri).is_none() {
        return Err(SemanticError::InvalidConfiguration(format!(
            "unsupported endpoint URI '{endpoint_uri}'; expected http://host:port/path"
        )));
    }
    Ok(())
}

fn accumulate_signed_hash(vec: &mut [f32; EMBEDDING_DIM], slice: &[u8], weight: f32) {
    let h = fnv1a_64(slice);
    let idx = (h as usize) % EMBEDDING_DIM;
    let sign = if ((h >> 63) & 1) == 0 { 1.0 } else { -1.0 };
    vec[idx] += sign * weight;
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn l2_normalize_384(mut vec: [f32; EMBEDDING_DIM]) -> [f32; EMBEDDING_DIM] {
    let norm_sq: f32 = vec.iter().map(|x| x * x).sum();
    if norm_sq <= 1e-12 {
        return [0.0; EMBEDDING_DIM];
    }
    let inv = norm_sq.sqrt().recip();
    for x in &mut vec {
        *x *= inv;
    }
    vec
}

fn parse_http_endpoint(uri: &str) -> Option<(&str, &str)> {
    let rest = uri.strip_prefix("http://")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() {
        return None;
    }
    Some((host_port, path))
}

fn post_json_with_timeout(
    endpoint_uri: &str,
    payload: &serde_json::Value,
    timeout_ms: u64,
) -> Result<serde_json::Value, SemanticError> {
    let (host_port, path) = parse_http_endpoint(endpoint_uri).ok_or_else(|| {
        SemanticError::InvalidConfiguration(format!("invalid http URI: {endpoint_uri}"))
    })?;
    let budget = Duration::from_millis(timeout_ms);
    let addr = host_port
        .to_socket_addrs()
        .map_err(|e| SemanticError::EndpointUnavailable(e.to_string()))?
        .next()
        .ok_or_else(|| SemanticError::EndpointUnavailable("no resolved address".to_string()))?;

    let mut stream = TcpStream::connect_timeout(&addr, budget).map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut {
            SemanticError::Timeout {
                timeout_ms,
                reason: e.to_string(),
            }
        } else {
            SemanticError::EndpointUnavailable(e.to_string())
        }
    })?;

    stream
        .set_read_timeout(Some(budget))
        .map_err(|e| SemanticError::EndpointUnavailable(e.to_string()))?;
    stream
        .set_write_timeout(Some(budget))
        .map_err(|e| SemanticError::EndpointUnavailable(e.to_string()))?;

    let body =
        serde_json::to_vec(payload).map_err(|e| SemanticError::SchemaViolation(e.to_string()))?;
    let header = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut full_request = Vec::with_capacity(header.len() + body.len());
    full_request.extend_from_slice(header.as_bytes());
    full_request.extend_from_slice(&body);
    stream
        .write_all(&full_request)
        .map_err(|e| SemanticError::Timeout {
            timeout_ms,
            reason: e.to_string(),
        })?;
    let _ = stream.flush();

    parse_http_json_response(stream, timeout_ms)
}

fn classify_http_io_error(e: std::io::Error, timeout_ms: u64) -> SemanticError {
    if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
        SemanticError::Timeout {
            timeout_ms,
            reason: e.to_string(),
        }
    } else {
        SemanticError::EndpointUnavailable(e.to_string())
    }
}

fn read_chunked_body<R: BufRead>(
    reader: &mut R,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, SemanticError> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = reader
            .read_line(&mut size_line)
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
        if n == 0 {
            return Err(SemanticError::EndpointUnavailable(
                "unexpected EOF reading HTTP chunk size".to_string(),
            ));
        }
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|e| SemanticError::SchemaViolation(format!("invalid HTTP chunk size: {e}")))?;
        if chunk_len == 0 {
            break;
        }
        let next_total = out
            .len()
            .checked_add(chunk_len)
            .filter(|&sum| sum <= max_bytes)
            .ok_or_else(|| {
                SemanticError::SchemaViolation(format!(
                    "chunked HTTP body exceeds {} byte limit",
                    max_bytes
                ))
            })?;
        let prev_len = out.len();
        out.resize(next_total, 0);
        reader
            .read_exact(&mut out[prev_len..next_total])
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
        let mut crlf = String::new();
        reader
            .read_line(&mut crlf)
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
    }
    Ok(out)
}

fn parse_http_json_response<R: Read>(
    stream: R,
    timeout_ms: u64,
) -> Result<serde_json::Value, SemanticError> {
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|e| classify_http_io_error(e, timeout_ms))?;
    if !status_line.contains(" 200 ") && !status_line.contains(" 201 ") {
        return Err(SemanticError::EndpointUnavailable(format!(
            "unexpected HTTP status: {}",
            status_line.trim()
        )));
    }

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    loop {
        let mut header_line = String::new();
        let read = reader
            .read_line(&mut header_line)
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
        if read == 0 || header_line == "\r\n" || header_line == "\n" {
            break;
        }
        if let Some((name, val)) = header_line.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                content_length = Some(val.trim().parse::<usize>().map_err(|e| {
                    SemanticError::SchemaViolation(format!("invalid Content-Length: {e}"))
                })?);
            } else if name.eq_ignore_ascii_case("Transfer-Encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let raw_body = if is_chunked {
        read_chunked_body(&mut reader, timeout_ms, MAX_HTTP_JSON_BODY_BYTES)?
    } else if let Some(len) = content_length {
        if len > MAX_HTTP_JSON_BODY_BYTES {
            return Err(SemanticError::SchemaViolation(format!(
                "Content-Length {len} exceeds {} byte limit",
                MAX_HTTP_JSON_BODY_BYTES
            )));
        }
        let mut buf = vec![0u8; len];
        reader
            .read_exact(&mut buf)
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
        buf
    } else {
        let mut buf = Vec::new();
        reader
            .take((MAX_HTTP_JSON_BODY_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| classify_http_io_error(e, timeout_ms))?;
        if buf.len() > MAX_HTTP_JSON_BODY_BYTES {
            return Err(SemanticError::SchemaViolation(format!(
                "HTTP response exceeds {} byte limit",
                MAX_HTTP_JSON_BODY_BYTES
            )));
        }
        buf
    };

    serde_json::from_slice(&raw_body).map_err(|e| SemanticError::SchemaViolation(e.to_string()))
}

fn decode_structured_response<T: DeserializeOwned>(
    value: &serde_json::Value,
) -> Result<T, SemanticError> {
    if let Ok(direct) = serde_json::from_value::<T>(value.clone()) {
        return Ok(direct);
    }
    if let Some(inner_str) = value.get("response").and_then(|v| v.as_str()) {
        if let Ok(parsed) = serde_json::from_str::<T>(inner_str) {
            return Ok(parsed);
        }
    }
    Err(SemanticError::SchemaViolation(
        "response JSON does not conform to target schema".to_string(),
    ))
}

fn extract_embedding_array(value: &serde_json::Value) -> Option<[f32; EMBEDDING_DIM]> {
    let items = value
        .get("embedding")
        .or_else(|| {
            value
                .get("data")
                .and_then(|d| d.get(0))
                .and_then(|e| e.get("embedding"))
        })
        .and_then(|v| v.as_array())?;
    if items.len() != EMBEDDING_DIM {
        return None;
    }
    let mut out = [0.0_f32; EMBEDDING_DIM];
    for (i, item) in items.iter().enumerate() {
        out[i] = item.as_f64()? as f32;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct TestClaim {
        category: String,
        minutes: u32,
    }

    impl JsonSchema for TestClaim {
        fn schema_name() -> &'static str {
            "TestClaim"
        }

        fn json_schema() -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "required": ["category", "minutes"],
                "properties": {
                    "category": { "type": "string" },
                    "minutes": { "type": "integer" }
                }
            })
        }
    }

    #[test]
    fn test_heuristic_only_uses_fallback_and_normalized_embeddings() {
        let provider = AdaptiveSemanticProvider::heuristic_only();
        assert_eq!(
            provider.active_profile(),
            SemanticRuntimeProfile::HeuristicOnly
        );
        assert_eq!(provider.idle_ram_bytes(), 0);

        let extracted: TestClaim = provider
            .extract_structured("extract", "ran 30 minutes", |_| TestClaim {
                category: "BodyConditioning".to_string(),
                minutes: 30,
            })
            .expect("heuristic fallback succeeds");
        assert_eq!(extracted.minutes, 30);

        let emb_a = provider.embed_text("ran 5km morning cardio track").unwrap();
        let emb_b = provider.embed_text("morning track cardio run 5km").unwrap();
        let emb_c = provider
            .embed_text("refactored quantum ledger cryptography parser")
            .unwrap();

        let norm_a: f32 = emb_a.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm_a - 1.0).abs() < 1e-4);
        assert!(cosine_similarity_384(&emb_a, &emb_b) > cosine_similarity_384(&emb_a, &emb_c));
    }

    #[test]
    fn test_ephemeral_worker_parses_local_http_response_and_falls_back_on_timeout() {
        struct MockHttpClient {
            mode_timeout: bool,
        }

        impl EphemeralEndpointClient for MockHttpClient {
            fn post_json(
                &self,
                _endpoint_uri: &str,
                _payload: &serde_json::Value,
                timeout_ms: u64,
            ) -> Result<serde_json::Value, SemanticError> {
                if self.mode_timeout {
                    return Err(SemanticError::Timeout {
                        timeout_ms,
                        reason: "exceeded budget".to_string(),
                    });
                }
                let json = r#"{"response":"{\"category\":\"DeepCognitiveCraft\",\"minutes\":90}"}"#;
                let raw_http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
                parse_http_json_response(Cursor::new(raw_http.into_bytes()), timeout_ms)
            }
        }

        let provider_ok = AdaptiveSemanticProvider::ephemeral_worker_with_client(
            1500,
            DEFAULT_LOCAL_ENDPOINT_URI,
            Arc::new(MockHttpClient {
                mode_timeout: false,
            }),
        )
        .unwrap();
        assert_eq!(provider_ok.idle_ram_bytes(), 0);
        let parsed = provider_ok
            .extract_structured("extract", "wrote parser", |_| TestClaim {
                category: "Fallback".to_string(),
                minutes: 1,
            })
            .unwrap();
        assert_eq!(parsed.category, "DeepCognitiveCraft");
        assert_eq!(parsed.minutes, 90);

        let provider_slow = AdaptiveSemanticProvider::ephemeral_worker_with_client(
            60,
            DEFAULT_LOCAL_ENDPOINT_URI,
            Arc::new(MockHttpClient { mode_timeout: true }),
        )
        .unwrap();
        let fallback_val = provider_slow
            .extract_structured("extract", "fallback", |_| TestClaim {
                category: "DeterministicFallback".to_string(),
                minutes: 45,
            })
            .unwrap();
        assert_eq!(fallback_val.category, "DeterministicFallback");
        assert_eq!(fallback_val.minutes, 45);
    }

    #[test]
    fn test_resident_daemon_profile_and_runtime_serde_roundtrip() {
        struct MockResident;
        impl ResidentModelBackend for MockResident {
            fn model_ram_bytes(&self) -> usize {
                24 * 1024 * 1024
            }

            fn infer_json(
                &self,
                _system_constraint: &str,
                _schema_name: &str,
                _schema: &serde_json::Value,
                _raw_input: &str,
            ) -> Result<serde_json::Value, SemanticError> {
                Ok(serde_json::json!({
                    "category": "CreativeSynthesis",
                    "minutes": 50
                }))
            }

            fn infer_embedding(&self, text: &str) -> Result<[f32; EMBEDDING_DIM], SemanticError> {
                Ok(deterministic_trigram_embedding(text))
            }
        }

        let provider =
            AdaptiveSemanticProvider::resident_daemon(Some(Arc::new(MockResident))).unwrap();
        assert!(provider.idle_ram_bytes() < CONSTRAINED_IDLE_RAM_CAP_BYTES);
        let claim = provider
            .extract_structured("sys", "sketched", |_| TestClaim {
                category: "Fallback".to_string(),
                minutes: 0,
            })
            .unwrap();
        assert_eq!(claim.category, "CreativeSynthesis");
        assert_eq!(claim.minutes, 50);

        let profile = SemanticRuntimeProfile::ephemeral_default();
        let serialized = serde_json::to_string(&profile).unwrap();
        let decoded: SemanticRuntimeProfile = serde_json::from_str(&serialized).unwrap();
        assert_eq!(decoded, profile);
    }

    #[test]
    fn test_deterministic_override_provider_passthrough_and_manual_override() {
        let mut provider = DeterministicOverrideProvider::passthrough(Box::new(
            AdaptiveSemanticProvider::heuristic_only(),
        ));
        assert!(!provider.is_manual_override());
        assert_eq!(
            provider.active_profile(),
            SemanticRuntimeProfile::HeuristicOnly
        );

        let fallback_res: TestClaim = provider
            .extract_structured("sys", "ran 15m", |_| TestClaim {
                category: "BodyConditioning".to_string(),
                minutes: 15,
            })
            .unwrap();
        assert_eq!(fallback_res.category, "BodyConditioning");
        assert_eq!(fallback_res.minutes, 15);

        // Toggle at runtime to ManualOverride driving arbitrary schema / BatchExtractionOutput shapes
        provider.set_manual_override(ManualExtractionOverride {
            category_override: Some("RigorousVerification".to_string()),
            domain_id_override: Some("verification".to_string()),
            convergence_ratio_override: Some(0.95),
            magnitude_override: Some(60.0),
            force_ambiguity_conflict: true,
            forced_excerpt: Some("Forced ambiguity claim".to_string()),
            raw_json_override: Some(serde_json::json!({
                "category": "RigorousVerification",
                "minutes": 120
            })),
        });
        assert!(provider.is_manual_override());

        let overridden: TestClaim = provider
            .extract_structured("sys", "ignored input", |_| TestClaim {
                category: "Fallback".to_string(),
                minutes: 5,
            })
            .unwrap();
        assert_eq!(overridden.category, "RigorousVerification");
        assert_eq!(overridden.minutes, 120);
    }

    #[test]
    fn test_http_response_parser_chunked_bounded_and_error_kinds() {
        // 1. Chunked Transfer-Encoding JSON response
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n12\r\n{\"category\":\"Core\"\r\ne\r\n,\"minutes\":42}\r\n0\r\n\r\n";
        let val = parse_http_json_response(Cursor::new(chunked.as_slice()), 500)
            .expect("chunked JSON HTTP response must parse cleanly");
        assert_eq!(val["category"], "Core");
        assert_eq!(val["minutes"], 42);

        // 2. Oversized Content-Length must fail with SchemaViolation/EndpointUnavailable without allocating
        let huge = b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n{}";
        let huge_err = parse_http_json_response(Cursor::new(huge.as_slice()), 500)
            .expect_err("oversized body must be rejected");
        assert!(!matches!(huge_err, SemanticError::Timeout { .. }));

        // 3. Unexpected EOF / broken stream is EndpointUnavailable, not Timeout
        let truncated = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{\"partial\":";
        let eof_err = parse_http_json_response(Cursor::new(truncated.as_slice()), 500)
            .expect_err("truncated HTTP body must fail");
        assert!(matches!(eof_err, SemanticError::EndpointUnavailable(_)));
    }
}
