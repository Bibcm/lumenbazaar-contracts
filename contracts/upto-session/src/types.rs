use soroban_sdk::{contracttype, Address, BytesN, Vec};

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetPolicy {
    pub asset: Address,
    pub max_session_amount: i128,
    pub min_session_amount: i128,
    /// Ceiling on the sum of open escrow for this asset across all sessions.
    pub max_asset_exposure: i128,
    /// Ceiling on the sum of open escrow for this asset held by any one buyer.
    pub max_buyer_exposure: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminRotation {
    pub pending_admin: Address,
    pub expires_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AssetStatus {
    Active,
    Deprecated,
}

// Lifecycle of an asset as reported by `get_asset_policy`. `NotConfigured`
// covers both addresses that were never configured and assets that were
// removed; removal deletes every policy record, so the two are identical.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AssetLifecycle {
    Active,
    Deprecated,
    NotConfigured,
}

// Read-only, versioned view of one asset's policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetPolicyResponse {
    pub response_version: u32,
    pub asset: Address,
    pub lifecycle: AssetLifecycle,
    // The cap applied to new sessions; `None` unless the asset is active.
    pub max_session_amount: Option<i128>,
    pub accepts_new_sessions: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SessionStatus {
    Open,
    Settled,
    Cancelled,
    Expired,
    Rejected,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommitmentKind {
    Resource,
    Usage,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionStateCounts {
    pub response_version: u32,
    pub open: u64,
    pub settled: u64,
    pub cancelled: u64,
    pub expired: u64,
    pub rejected: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuyerSessionCount {
    pub response_version: u32,
    pub open: u32,
    pub total: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CapIncreaseStatus {
    Missing,
    Waiting,
    Ready,
    Expired,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapIncreaseStatusResponse {
    pub status: CapIncreaseStatus,
    pub proposed_max_amount: Option<i128>,
    pub active_at_ledger: Option<u32>,
    pub expires_at_ledger: Option<u32>,
    pub is_ready: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapIncreaseProposal {
    pub proposed_max_amount: i128,
    pub active_at_ledger: u32,
    pub expires_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Session {
    pub id: BytesN<32>,
    pub buyer: Address,
    pub seller: Address,
    pub asset: Address,
    pub max_amount: i128,
    pub escrowed_amount: i128,
    pub settled_amount: i128,
    pub expires_at_ledger: u32,
    pub resource_hash: BytesN<32>,
    pub usage_hash: Option<BytesN<32>>,
    pub status: SessionStatus,
    pub creation_ledger: u32,
    pub finalized_ledger: Option<u32>,
    pub resource_scheme_version: u32,
    pub usage_scheme_version: Option<u32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalEvidence {
    Nonterminal,
    Terminal(TerminalEvidenceDigest),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalEvidenceDigest {
    pub evidence_version: u32,
    pub status: SessionStatus,
    pub finalized_ledger: u32,
    pub usage_hash: Option<BytesN<32>>,
    pub digest: BytesN<32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OperationalState {
    Active,
    Paused,
    Deprecated,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BatchRecoveryStatus {
    Recovered,
    NotFound,
    NotExpired,
    AlreadySettled,
    AlreadyCancelled,
    AlreadyRecovered,
    AlreadyRejected,
    Duplicate,
    EscrowUnavailable,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractConfiguration {
    pub response_version: u32,
    pub interface_version: u32,
    pub storage_layout_version: u32,
    pub admin: Address,
    pub supported_assets: Vec<Address>,
    pub max_supported_assets: u32,
    pub operational_state: OperationalState,
    pub instance_ttl_threshold: u32,
    pub instance_ttl_extension: u32,
    pub max_session_duration_ledgers: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SolvencyStatus {
    /// Token balance equals tracked liability.
    Collateralized,
    /// Token balance exceeds tracked liability; `surplus` is positive.
    Surplus,
    /// Token balance is below tracked liability; `deficit` is positive.
    Underfunded,
    /// The token balance call failed or returned a value that cannot be a
    /// balance. Never healthy.
    BalanceUnavailable,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetSolvencySnapshot {
    pub response_version: u32,
    pub asset: Address,
    pub asset_status: AssetStatus,
    /// Balance reported by the token for this contract, or `None` when the
    /// balance call failed.
    pub token_balance: Option<i128>,
    pub liability: i128,
    /// `token_balance - liability` when positive, otherwise `0`.
    pub surplus: i128,
    /// `liability - token_balance` when positive, otherwise `0`.
    pub deficit: i128,
    pub status: SolvencyStatus,
}

/// One active (open) session contributing to an asset's escrow liability.
///
/// `escrowed_amount` is exactly the liability contribution of the session, so
/// summing it over every indexed active session for an asset reproduces the
/// aggregate value returned by `get_escrow_liability(asset)`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveSessionLiabilityEntry {
    pub buyer: Address,
    pub escrowed_amount: i128,
    pub expires_at_ledger: u32,
    pub session_id: BytesN<32>,
}

/// One bounded, deterministic page of the active-session liability cursor.
///
/// `next_cursor` is the opaque session ID to pass as the next request's cursor;
/// `None` means the asset currently has no further active sessions. Replaying
/// an unchanged cursor returns an identical page because the query is
/// strictly read-only.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveSessionLiabilityPage {
    pub response_version: u32,
    pub asset: Address,
    pub asset_liability: i128,
    pub entries: Vec<ActiveSessionLiabilityEntry>,
    pub max_page_size: u32,
    pub next_cursor: Option<BytesN<32>>,
}

/// Doubly linked node of an asset's active-session index. Membership is
/// maintained transactionally with session status, so index membership is
/// equivalent to `SessionStatus::Open`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActiveSessionIndexNode {
    pub prev: Option<BytesN<32>>,
    pub next: Option<BytesN<32>>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchRecoveryResult {
    pub session_id: BytesN<32>,
    pub status: BatchRecoveryStatus,
    pub refunded_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettlementRejectionReason {
    None,
    NotFound,
    AlreadySettled,
    AlreadyCancelled,
    AlreadyExpired,
    AlreadyRejected,
    InvalidAmount,
    AmountExceedsCap,
    Expired,
    EscrowUnderfunded,
    UnsupportedScheme,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementPreview {
    pub eligible: bool,
    pub actual_amount: i128,
    pub seller_payout: i128,
    pub buyer_refund: i128,
    pub is_expired: bool,
    pub rejection_reason: SettlementRejectionReason,
}

/// Versioned, read-only capability view of whether `seller` may settle a
/// session for `actual_amount`. Mirrors `preview_settle` validation but
/// performs no state writes, requires no authorization, and is safe to repeat
/// or replay.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SellerSettlementCapability {
    pub response_version: u32,
    pub session_id: BytesN<32>,
    pub eligible: bool,
    pub actual_amount: i128,
    pub seller_payout: i128,
    pub buyer_refund: i128,
    pub is_expired: bool,
    pub rejection_reason: SettlementRejectionReason,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CancellationRejectionReason {
    None,
    NotFound,
    AlreadySettled,
    AlreadyCancelled,
    AlreadyExpired,
    AlreadyRejected,
    Expired,
    EscrowUnderfunded,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CancellationPreview {
    pub eligible: bool,
    pub refundable_amount: i128,
    pub is_expired: bool,
    pub rejection_reason: CancellationRejectionReason,
}

/// Versioned, read-only capability view of whether `buyer` may cancel a
/// session. Mirrors `preview_cancel` validation but performs no state writes,
/// requires no authorization, and is safe to repeat or replay.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuyerCancellationCapability {
    pub response_version: u32,
    pub session_id: BytesN<32>,
    pub eligible: bool,
    pub refundable_amount: i128,
    pub is_expired: bool,
    pub rejection_reason: CancellationRejectionReason,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CapReductionRejectionReason {
    None,
    NotFound,
    AlreadySettled,
    AlreadyCancelled,
    AlreadyExpired,
    AlreadyRejected,
    Expired,
    InvalidCapReduction,
    EscrowUnderfunded,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapReductionPreview {
    pub eligible: bool,
    pub new_max_amount: i128,
    pub refund_amount: i128,
    pub exposure_reduction: i128,
    pub is_expired: bool,
    pub rejection_reason: CapReductionRejectionReason,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecoverabilityStatus {
    NotFound,
    NotExpired,
    Recoverable,
    AlreadySettled,
    AlreadyCancelled,
    AlreadyRecovered,
    AlreadyRejected,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionRecoverability {
    pub response_version: u32,
    pub status: RecoverabilityStatus,
    pub expires_at_ledger: u32,
    pub current_ledger: u32,
    pub recipient: Option<Address>,
    pub asset: Option<Address>,
    pub refundable_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitmentDomainMetadata {
    pub response_version: u32,
    pub interface_version: u32,
    pub receipt_schema_version: u32,
    pub session_id_domain: BytesN<32>,
    pub usage_commitment_domain: BytesN<32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SolvencyAssetState {
    Unknown,
    Active,
    Deprecated,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetSolvency {
    pub asset: Address,
    pub state: SolvencyAssetState,
    pub balance: i128,
    pub liability: i128,
    pub surplus: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionStatusResponse {
    pub exists: bool,
    pub status: SessionStatus,
    pub expires_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum BatchSessionStatus {
    Found(Session),
    NotFound,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuditIndexCategory {
    ResourceCommitment,
    UsageCommitment,
    SellerStateCount,
    BuyerOpenSessions,
    SellerOpenSessions,
    SessionNotFound,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionIndexMismatch {
    pub session_id: BytesN<32>,
    pub category: AuditIndexCategory,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionIndexAuditResult {
    pub audited_count: u32,
    pub mismatches: Vec<SessionIndexMismatch>,
    pub is_consistent: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchSessionResult {
    pub session_id: BytesN<32>,
    pub status: BatchSessionStatus,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetExposureHeadroom {
    pub ceiling: i128,
    pub exposure: i128,
    pub headroom: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionPage {
    pub response_version: u32,
    pub sessions: Vec<Session>,
    pub next_cursor: u64,
    pub complete: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuyerExposureHeadroom {
    pub ceiling: i128,
    pub exposure: i128,
    pub headroom: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionAgeDistribution {
    pub response_version: u32,
    pub open_count: u32,
    pub buckets: Vec<u32>,
    pub as_of_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SellerExposureHeadroom {
    pub ceiling: Option<i128>,
    pub exposure: i128,
    pub headroom: Option<i128>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementVolumeAggregate {
    pub response_version: u32,
    pub asset: Option<Address>,
    pub buyer: Option<Address>,
    pub seller: Option<Address>,
    pub settled_sessions: u32,
    pub volume: i128,
    pub as_of_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminRotationStatus {
    NoProposal,
    Active(AdminRotation),
    Expired(AdminRotation),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EventVersionNegotiation {
    pub response_version: u32,
    pub event_schema_version: u32,
    pub min_supported_version: u32,
    pub max_supported_version: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalReasonRecord {
    pub session_id: BytesN<32>,
    pub status: SessionStatus,
    pub finalized_ledger: Option<u32>,
    pub reason_code: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageReceiptSizePolicy {
    pub response_version: u32,
    pub max_size_bytes: u32,
    pub min_size_bytes: u32,
    pub max_allowed_size_bytes: u32,
    pub updated_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageReceiptSchemaStatus {
    Supported,
    Deprecated,
    Retired,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageReceiptSchemaEntry {
    pub schema_version: u32,
    pub status: UsageReceiptSchemaStatus,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceRetentionPolicy {
    pub response_version: u32,
    pub retention_ledgers: u32,
    pub minimum_retention_ledgers: u32,
    pub maximum_retention_ledgers: u32,
    pub updated_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CancellationEvidence {
    pub session_id: BytesN<32>,
    pub status: SessionStatus,
    pub finalized_ledger: u32,
    pub usage_hash: Option<BytesN<32>>,
    pub digest: BytesN<32>,
    pub retention_expires_at_ledger: u32,
    pub evidence_version: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementEvidence {
    pub session_id: BytesN<32>,
    pub status: SessionStatus,
    pub finalized_ledger: u32,
    pub usage_hash: BytesN<32>,
    pub digest: BytesN<32>,
    pub retention_expires_at_ledger: u32,
    pub evidence_version: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageReceiptRecord {
    pub session_id: BytesN<32>,
    pub schema_version: u32,
    pub size_bytes: u32,
    pub receipt_digest: BytesN<32>,
    pub finalized_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageReceiptEvidence {
    pub session_id: BytesN<32>,
    pub schema_version: u32,
    pub size_bytes: u32,
    pub receipt_digest: BytesN<32>,
    pub usage_hash: BytesN<32>,
    pub finalized_ledger: u32,
    pub evidence_version: u32,
}
