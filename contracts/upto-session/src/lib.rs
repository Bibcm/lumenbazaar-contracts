#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![no_std]
#![allow(clippy::too_many_arguments)]

mod errors;
pub mod events;
pub mod ids;
pub mod storage;
mod types;
pub mod validation;

pub use errors::ContractError;
pub use types::{
    AdminRotation, AdminRotationStatus, AssetExposureHeadroom, AssetLifecycle, AssetPolicy,
    AssetPolicyResponse, AssetSolvency, AssetSolvencySnapshot, AssetStatus, AuditIndexCategory,
    BatchRecoveryResult, BatchRecoveryStatus, BatchSessionResult, BatchSessionStatus,
    BuyerExposureHeadroom, BuyerSessionCount, CancellationPreview, CancellationRejectionReason,
    CapIncreaseProposal, CapIncreaseStatus, CapIncreaseStatusResponse, CapReductionPreview,
    CapReductionRejectionReason, CommitmentDomainMetadata, CommitmentKind, ContractConfiguration,
    OperationalState, RecoverabilityStatus, SellerExposureHeadroom, Session, SessionIdPage,
    SessionIndexAuditResult, SessionIndexMismatch, SessionRecoverability, SessionStateCounts,
    SessionStatus, SessionStatusResponse, SettlementPreview, SettlementRejectionReason,
    SolvencyAssetState, SolvencyStatus, TerminalEvidence, TerminalEvidenceDigest,
    SessionPage, SessionAgeDistribution, SettlementVolumeAggregate,
    EventVersionNegotiation, TerminalReasonRecord,
    BuyerCancellationCapability, SellerSettlementCapability,
};

use soroban_sdk::{contract, contractimpl, token, Address, Bytes, BytesN, Env, Vec};

#[contract]
pub struct UptoSessionContract;

pub const INTERFACE_VERSION: u32 = 3;
pub const CONFIGURATION_RESPONSE_VERSION: u32 = 2;
pub const RECOVERABILITY_RESPONSE_VERSION: u32 = 1;
pub const COMMITMENT_DOMAIN_METADATA_RESPONSE_VERSION: u32 = 1;
pub const RECEIPT_SCHEMA_VERSION: u32 = 1;
pub const USAGE_RECEIPT_SIZE_POLICY_RESPONSE_VERSION: u32 = 1;
pub const EVIDENCE_RETENTION_POLICY_RESPONSE_VERSION: u32 = 1;
pub const USAGE_RECEIPT_EVIDENCE_VERSION: u32 = 1;
pub const MAX_USAGE_RECEIPT_SCHEMA_VERSIONS: u32 = 16;
pub const ASSET_POLICY_RESPONSE_VERSION: u32 = 1;
pub const MAX_SUPPORTED_ASSETS: u32 = 16;
pub const MAX_RECOVERY_BATCH_SIZE: u32 = 8;
pub const MAX_SOLVENCY_QUERY_ASSETS: u32 = 16;
pub const SOLVENCY_RESPONSE_VERSION: u32 = 1;
pub const MAX_SESSION_QUERY_BATCH_SIZE: u32 = 8;
pub const MAX_INDEX_AUDIT_BATCH_SIZE: u32 = 16;
pub const TERMINAL_EVIDENCE_VERSION: u32 = 1;
pub const BUYER_SESSION_COUNT_RESPONSE_VERSION: u32 = 1;
pub const SESSION_ID_PAGE_RESPONSE_VERSION: u32 = 1;

#[contractimpl]
#[allow(clippy::too_many_arguments)]
impl UptoSessionContract {
    pub fn interface_version() -> u32 {
        INTERFACE_VERSION
    }

    pub fn max_session_duration_ledgers() -> u32 {
        validation::MAX_SESSION_DURATION_LEDGERS
    }

    pub fn initialize(
        env: Env,
        admin: Address,
        asset_policies: Vec<AssetPolicy>,
    ) -> Result<(), ContractError> {
        if storage::has_admin(&env) {
            return Err(ContractError::AlreadyInitialized);
        }

        admin.require_auth();
        if asset_policies.is_empty() || asset_policies.len() > MAX_SUPPORTED_ASSETS {
            return Err(ContractError::InvalidSupportedAssets);
        }
        let mut supported_assets = Vec::new(&env);
        for policy in asset_policies.iter() {
            validation::validate_asset_policy(
                policy.min_session_amount,
                policy.max_session_amount,
            )?;
            validation::validate_exposure_ceiling(policy.max_asset_exposure)?;
            validation::validate_exposure_ceiling(policy.max_buyer_exposure)?;
            if supported_assets.iter().any(|asset| asset == policy.asset) {
                return Err(ContractError::InvalidSupportedAssets);
            }
            supported_assets.push_back(policy.asset);
        }
        storage::write_admin(&env, &admin);
        for policy in asset_policies.iter() {
            let probe = validation::validate_supported_asset(&env, &policy.asset, &admin)?;
            storage::write_supported_asset(&env, &policy.asset);
            storage::write_asset_max_session_amount(&env, &policy.asset, policy.max_session_amount);
            storage::write_asset_min_session_amount(&env, &policy.asset, policy.min_session_amount);
            storage::write_asset_exposure_ceiling(&env, &policy.asset, policy.max_asset_exposure);
            storage::write_buyer_exposure_ceiling(&env, &policy.asset, policy.max_buyer_exposure);
            events::publish_asset_activated(&env, &policy.asset, probe.decimals);
        }
        let configuration_digest =
            ids::initialization_configuration_digest(&env, &admin, &asset_policies);
        storage::write_supported_assets(&env, &supported_assets);
        storage::write_operational_state(&env, &OperationalState::Active);
        storage::write_admin(&env, &admin);
        storage::write_initialization_configuration_digest(&env, &configuration_digest);
        storage::write_storage_layout_version(&env);
        storage::extend_instance_ttl(&env);

        Ok(())
    }

    pub fn set_asset_max_session_amount(
        env: Env,
        asset: Address,
        max_session_amount: i128,
    ) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        validation::validate_asset_cap(max_session_amount)?;
        admin.require_auth();

        let min_session_amount = storage::read_asset_min_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;
        validation::validate_asset_policy(min_session_amount, max_session_amount)?;
        let previous_max_session_amount = storage::read_asset_max_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;

        if max_session_amount > previous_max_session_amount {
            return Err(ContractError::CapIncreasePending);
        }

        storage::write_asset_max_session_amount(&env, &asset, max_session_amount);
        storage::extend_instance_ttl(&env);
        events::publish_asset_session_cap_updated(
            &env,
            &asset,
            &admin,
            previous_max_session_amount,
            max_session_amount,
        );
        Ok(())
    }

    pub fn propose_asset_cap_increase(
        env: Env,
        asset: Address,
        proposed_max_amount: i128,
        active_at_ledger: u32,
        expires_at_ledger: u32,
    ) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        admin.require_auth();
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let current_cap = storage::read_asset_max_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;
        if storage::read_cap_increase_proposal(&env, &asset).is_some() {
            return Err(ContractError::CapIncreasePending);
        }
        validation::validate_cap_increase_proposal(
            &env,
            current_cap,
            proposed_max_amount,
            active_at_ledger,
            expires_at_ledger,
        )?;

        let proposal = CapIncreaseProposal {
            proposed_max_amount,
            active_at_ledger,
            expires_at_ledger,
        };
        storage::write_cap_increase_proposal(&env, &asset, &proposal);
        storage::extend_instance_ttl(&env);
        events::publish_cap_increase_proposed(
            &env,
            &asset,
            &admin,
            proposed_max_amount,
            active_at_ledger,
            expires_at_ledger,
        );
        Ok(())
    }

    pub fn set_seller_exposure_ceiling(
        env: Env,
        asset: Address,
        ceiling: i128,
    ) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        validation::validate_asset_cap(ceiling)?;
        admin.require_auth();

        let previous_ceiling = storage::read_seller_exposure_ceiling(&env, &asset).unwrap_or(0);
        storage::write_seller_exposure_ceiling(&env, &asset, ceiling);
        storage::extend_instance_ttl(&env);
        events::publish_seller_exposure_ceiling_updated(
            &env,
            &asset,
            &admin,
            previous_ceiling,
            ceiling,
        );
        Ok(())
    }

    pub fn accept_asset_cap_increase(env: Env, asset: Address) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        admin.require_auth();
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let previous_max_session_amount = storage::read_asset_max_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;
        let proposal = storage::read_cap_increase_proposal(&env, &asset)
            .ok_or(ContractError::CapIncreaseNotFound)?;

        let current_ledger = env.ledger().sequence();
        if current_ledger < proposal.active_at_ledger {
            return Err(ContractError::CapIncreaseNotReady);
        }
        if current_ledger >= proposal.expires_at_ledger {
            return Err(ContractError::CapIncreaseExpired);
        }

        storage::write_asset_max_session_amount(&env, &asset, proposal.proposed_max_amount);
        storage::remove_cap_increase_proposal(&env, &asset);
        storage::extend_instance_ttl(&env);
        events::publish_asset_session_cap_updated(
            &env,
            &asset,
            &admin,
            previous_max_session_amount,
            proposal.proposed_max_amount,
        );
        Ok(())
    }

    pub fn cancel_asset_cap_increase(env: Env, asset: Address) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        admin.require_auth();
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let proposal = storage::read_cap_increase_proposal(&env, &asset)
            .ok_or(ContractError::CapIncreaseNotFound)?;

        storage::remove_cap_increase_proposal(&env, &asset);
        storage::extend_instance_ttl(&env);
        events::publish_cap_increase_cancelled(&env, &asset, &admin, proposal.proposed_max_amount);
        Ok(())
    }

    pub fn get_asset_cap_increase(env: Env, asset: Address) -> Option<CapIncreaseProposal> {
        storage::read_cap_increase_proposal(&env, &asset)
    }

    pub fn get_asset_cap_increase_status(
        env: Env,
        asset: Address,
    ) -> Result<CapIncreaseStatusResponse, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        let proposal_opt = storage::read_cap_increase_proposal(&env, &asset);
        let proposal = match proposal_opt {
            Some(p) => p,
            None => {
                return Ok(CapIncreaseStatusResponse {
                    status: CapIncreaseStatus::Missing,
                    proposed_max_amount: None,
                    active_at_ledger: None,
                    expires_at_ledger: None,
                    is_ready: false,
                });
            }
        };

        let current_ledger = env.ledger().sequence();
        let is_deprecated =
            storage::read_asset_status(&env, &asset) == Some(AssetStatus::Deprecated);

        let status = if current_ledger < proposal.active_at_ledger {
            CapIncreaseStatus::Waiting
        } else if current_ledger >= proposal.expires_at_ledger {
            CapIncreaseStatus::Expired
        } else if is_deprecated {
            CapIncreaseStatus::Waiting
        } else {
            CapIncreaseStatus::Ready
        };

        let is_ready = status == CapIncreaseStatus::Ready;

        Ok(CapIncreaseStatusResponse {
            status,
            proposed_max_amount: Some(proposal.proposed_max_amount),
            active_at_ledger: Some(proposal.active_at_ledger),
            expires_at_ledger: Some(proposal.expires_at_ledger),
            is_ready,
        })
    }

    pub fn audit_session_index_consistency(
        env: Env,
        session_ids: Vec<BytesN<32>>,
    ) -> Result<SessionIndexAuditResult, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if session_ids.len() > MAX_INDEX_AUDIT_BATCH_SIZE {
            return Err(ContractError::InvalidBatchSize);
        }

        let mut mismatches: Vec<SessionIndexMismatch> = Vec::new(&env);

        for session_id in session_ids.iter() {
            let session = match storage::read_session(&env, &session_id) {
                Some(s) => s,
                None => {
                    mismatches.push_back(SessionIndexMismatch {
                        session_id: session_id.clone(),
                        category: AuditIndexCategory::SessionNotFound,
                    });
                    continue;
                }
            };

            // 1. Verify resource commitment index
            let indexed_resource_sessions = storage::read_sessions_by_commitment(
                &env,
                &CommitmentKind::Resource,
                &session.resource_hash,
            );
            if !indexed_resource_sessions.iter().any(|id| id == session_id) {
                mismatches.push_back(SessionIndexMismatch {
                    session_id: session_id.clone(),
                    category: AuditIndexCategory::ResourceCommitment,
                });
            }

            // 2. If session has usage hash, verify usage commitment index
            if let Some(usage_hash) = &session.usage_hash {
                let indexed_usage_sessions =
                    storage::read_sessions_by_commitment(&env, &CommitmentKind::Usage, usage_hash);
                if !indexed_usage_sessions.iter().any(|id| id == session_id) {
                    mismatches.push_back(SessionIndexMismatch {
                        session_id: session_id.clone(),
                        category: AuditIndexCategory::UsageCommitment,
                    });
                }
            }

            // 3. Verify seller state count index consistency
            let seller_counts = storage::read_seller_session_state_counts(&env, &session.seller);
            let has_positive_count = match session.status {
                SessionStatus::Open => seller_counts.open > 0,
                SessionStatus::Settled => seller_counts.settled > 0,
                SessionStatus::Cancelled => seller_counts.cancelled > 0,
                SessionStatus::Expired => seller_counts.expired > 0,
                SessionStatus::Rejected => seller_counts.rejected > 0,
            };
            if !has_positive_count {
                mismatches.push_back(SessionIndexMismatch {
                    session_id: session_id.clone(),
                    category: AuditIndexCategory::SellerStateCount,
                });
            }

            // 4. If Open, check open session counters
            if session.status == SessionStatus::Open {
                if storage::read_buyer_open_sessions(&env, &session.buyer) == 0 {
                    mismatches.push_back(SessionIndexMismatch {
                        session_id: session_id.clone(),
                        category: AuditIndexCategory::BuyerOpenSessions,
                    });
                }
                if storage::read_seller_open_sessions(&env, &session.seller) == 0 {
                    mismatches.push_back(SessionIndexMismatch {
                        session_id: session_id.clone(),
                        category: AuditIndexCategory::SellerOpenSessions,
                    });
                }
            }
        }

        let is_consistent = mismatches.is_empty();
        Ok(SessionIndexAuditResult {
            audited_count: session_ids.len(),
            mismatches,
            is_consistent,
        })
    }

    pub fn get_seller_exposure_ceiling(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_seller_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::SellerExposureCeilingNotConfigured)
    }

    pub fn get_seller_exposure(
        env: Env,
        seller: Address,
        asset: Address,
    ) -> Result<i128, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        Ok(storage::read_seller_exposure(&env, &seller, &asset))
    }

    pub fn get_seller_exposure_headroom(
        env: Env,
        seller: Address,
        asset: Address,
    ) -> Result<SellerExposureHeadroom, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let exposure = storage::read_seller_exposure(&env, &seller, &asset);
        let ceiling = storage::read_seller_exposure_ceiling(&env, &asset);
        let headroom = ceiling.map(|c| c.saturating_sub(exposure));
        Ok(SellerExposureHeadroom {
            ceiling,
            exposure,
            headroom,
        })
    }

    pub fn set_max_buyer_open_sessions(env: Env, limit: u32) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if limit == 0 {
            return Err(ContractError::InvalidSessionCountLimit);
        }
        admin.require_auth();

        let previous_limit = storage::read_max_buyer_open_sessions(&env).unwrap_or(0);
        storage::write_max_buyer_open_sessions(&env, limit);
        storage::extend_instance_ttl(&env);
        events::publish_max_buyer_open_sessions_updated(&env, &admin, previous_limit, limit);
        Ok(())
    }

    pub fn get_max_buyer_open_sessions(env: Env) -> Option<u32> {
        storage::read_max_buyer_open_sessions(&env)
    }

    pub fn get_buyer_open_sessions(env: Env, buyer: Address) -> Result<u32, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(storage::read_buyer_open_sessions(&env, &buyer))
    }

    pub fn get_buyer_session_count(
        env: Env,
        buyer: Address,
    ) -> Result<BuyerSessionCount, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(BuyerSessionCount {
            response_version: BUYER_SESSION_COUNT_RESPONSE_VERSION,
            open: storage::read_buyer_open_sessions(&env, &buyer),
            total: storage::read_buyer_total_sessions(&env, &buyer),
        })
    }

    pub fn set_max_seller_open_sessions(env: Env, limit: u32) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if limit == 0 {
            return Err(ContractError::InvalidSessionCountLimit);
        }
        admin.require_auth();

        let previous_limit = storage::read_max_seller_open_sessions(&env).unwrap_or(0);
        storage::write_max_seller_open_sessions(&env, limit);
        storage::extend_instance_ttl(&env);
        events::publish_max_seller_open_sessions_updated(&env, &admin, previous_limit, limit);
        Ok(())
    }

    pub fn get_max_seller_open_sessions(env: Env) -> Option<u32> {
        storage::read_max_seller_open_sessions(&env)
    }

    pub fn get_seller_open_sessions(env: Env, seller: Address) -> Result<u32, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(storage::read_seller_open_sessions(&env, &seller))
    }

    // Activates one reviewed asset after initialization. Only the current
    // admin may call it. The asset must be new (or fully removed earlier),
    // pass the same SEP-41 probe as `initialize`, carry a positive cap, and
    // fit within `MAX_SUPPORTED_ASSETS`. A deprecated asset is never
    // reactivated here. Every check runs before any storage write.
    pub fn activate_asset(env: Env, policy: AssetPolicy) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        validation::validate_asset_policy(policy.min_session_amount, policy.max_session_amount)?;
        validation::validate_exposure_ceiling(policy.max_asset_exposure)?;
        validation::validate_exposure_ceiling(policy.max_buyer_exposure)?;
        if policy.asset == env.current_contract_address() || policy.asset == admin {
            return Err(ContractError::InvalidAsset);
        }
        match storage::read_asset_status(&env, &policy.asset) {
            None => {}
            Some(AssetStatus::Active) => return Err(ContractError::AssetAlreadyActive),
            Some(AssetStatus::Deprecated) => return Err(ContractError::AssetDeprecated),
        }
        let mut configured = storage::read_configured_assets(&env);
        if configured.len() >= MAX_SUPPORTED_ASSETS {
            return Err(ContractError::AssetLimitReached);
        }
        let probe = validation::validate_supported_asset(&env, &policy.asset, &admin)?;

        storage::write_supported_asset(&env, &policy.asset);
        storage::write_asset_max_session_amount(&env, &policy.asset, policy.max_session_amount);
        storage::write_asset_min_session_amount(&env, &policy.asset, policy.min_session_amount);
        storage::write_asset_exposure_ceiling(&env, &policy.asset, policy.max_asset_exposure);
        storage::write_buyer_exposure_ceiling(&env, &policy.asset, policy.max_buyer_exposure);
        configured.push_back(policy.asset.clone());
        storage::write_supported_assets(&env, &configured);
        storage::extend_instance_ttl(&env);
        events::publish_asset_activated(&env, &policy.asset, probe.decimals);
        events::publish_asset_policy_transitioned(
            &env,
            &policy.asset,
            &admin,
            AssetLifecycle::NotConfigured,
            AssetLifecycle::Active,
            None,
        );
        Ok(())
    }

    // Authoritative, read-only lifecycle view of one asset. Needs no
    // authorization and never writes. Unknown and removed assets both report
    // `NotConfigured` with no cap.
    pub fn get_asset_policy(
        env: Env,
        asset: Address,
    ) -> Result<AssetPolicyResponse, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        let (lifecycle, max_session_amount) = match storage::read_asset_status(&env, &asset) {
            Some(AssetStatus::Active) => (
                AssetLifecycle::Active,
                Some(
                    storage::read_asset_max_session_amount(&env, &asset)
                        .ok_or(ContractError::AssetCapNotConfigured)?,
                ),
            ),
            Some(AssetStatus::Deprecated) => (AssetLifecycle::Deprecated, None),
            None => (AssetLifecycle::NotConfigured, None),
        };
        Ok(AssetPolicyResponse {
            response_version: ASSET_POLICY_RESPONSE_VERSION,
            asset,
            accepts_new_sessions: lifecycle == AssetLifecycle::Active,
            lifecycle,
            max_session_amount,
        })
    }

    pub fn get_asset_max_session_amount(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_asset_max_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)
    }

    pub fn get_asset_min_session_amount(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_asset_min_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)
    }

    /// Admin-only: sets the ceiling on aggregate open escrow for `asset`.
    /// Lowering it below the current liability is allowed; existing sessions
    /// are unaffected and new sessions are rejected until capacity returns.
    pub fn set_asset_exposure_ceiling(
        env: Env,
        asset: Address,
        ceiling: i128,
    ) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        validation::validate_exposure_ceiling(ceiling)?;
        admin.require_auth();

        let previous_ceiling = storage::read_asset_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        storage::write_asset_exposure_ceiling(&env, &asset, ceiling);
        storage::extend_instance_ttl(&env);
        events::publish_asset_exposure_ceiling_updated(
            &env,
            &asset,
            &admin,
            previous_ceiling,
            ceiling,
            storage::read_liability(&env, &asset),
        );
        Ok(())
    }

    pub fn get_asset_exposure_ceiling(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_asset_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)
    }

    pub fn get_asset_exposure_headroom(
        env: Env,
        asset: Address,
    ) -> Result<AssetExposureHeadroom, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let ceiling = storage::read_asset_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        let exposure = storage::read_liability(&env, &asset);
        let headroom = ceiling.saturating_sub(exposure);
        Ok(AssetExposureHeadroom {
            ceiling,
            exposure,
            headroom,
        })
    }

    /// Admin-only: sets the ceiling on open escrow any single buyer may hold
    /// for `asset`. Each buyer has an independent counter.
    pub fn set_buyer_exposure_ceiling(
        env: Env,
        asset: Address,
        ceiling: i128,
    ) -> Result<(), ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        validation::validate_exposure_ceiling(ceiling)?;
        admin.require_auth();

        let previous_ceiling = storage::read_buyer_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        storage::write_buyer_exposure_ceiling(&env, &asset, ceiling);
        storage::extend_instance_ttl(&env);
        events::publish_buyer_exposure_ceiling_updated(
            &env,
            &asset,
            &admin,
            previous_ceiling,
            ceiling,
        );
        Ok(())
    }

    pub fn get_buyer_exposure_ceiling(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_buyer_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)
    }

    /// Open escrow currently held by `buyer` for `asset`.
    pub fn get_buyer_exposure(
        env: Env,
        buyer: Address,
        asset: Address,
    ) -> Result<i128, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        match storage::read_asset_status(&env, &asset) {
            Some(AssetStatus::Active) | Some(AssetStatus::Deprecated) => {
                Ok(storage::read_buyer_exposure(&env, &buyer, &asset))
            }
            None => Err(ContractError::UnsupportedAsset),
        }
    }

    pub fn get_buyer_exposure_headroom(
        env: Env,
        buyer: Address,
        asset: Address,
    ) -> Result<BuyerExposureHeadroom, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let ceiling = storage::read_buyer_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        let exposure = storage::read_buyer_exposure(&env, &buyer, &asset);
        let headroom = ceiling.saturating_sub(exposure);
        Ok(BuyerExposureHeadroom {
            ceiling,
            exposure,
            headroom,
        })
    }

    pub fn propose_admin(
        env: Env,
        pending_admin: Address,
        expires_at_ledger: u32,
    ) -> Result<(), ContractError> {
        let current_admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        current_admin.require_auth();
        if storage::read_admin_rotation(&env).is_some() {
            return Err(ContractError::AdminRotationPending);
        }
        validation::validate_admin_rotation(
            &env,
            &current_admin,
            &pending_admin,
            expires_at_ledger,
        )?;

        storage::write_admin_rotation(
            &env,
            &AdminRotation {
                pending_admin: pending_admin.clone(),
                expires_at_ledger,
            },
        );
        storage::extend_instance_ttl(&env);
        events::publish_admin_rotation_proposed(
            &env,
            &current_admin,
            &pending_admin,
            expires_at_ledger,
        );
        Ok(())
    }

    pub fn accept_admin(env: Env) -> Result<(), ContractError> {
        let current_admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        let rotation =
            storage::read_admin_rotation(&env).ok_or(ContractError::AdminRotationNotFound)?;
        if env.ledger().sequence() >= rotation.expires_at_ledger {
            return Err(ContractError::AdminRotationExpired);
        }
        rotation.pending_admin.require_auth();

        storage::write_admin(&env, &rotation.pending_admin);
        storage::remove_admin_rotation(&env);
        storage::extend_instance_ttl(&env);
        events::publish_admin_rotation_accepted(&env, &current_admin, &rotation.pending_admin);
        Ok(())
    }

    pub fn cancel_admin_rotation(env: Env) -> Result<(), ContractError> {
        let current_admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        current_admin.require_auth();
        let rotation =
            storage::read_admin_rotation(&env).ok_or(ContractError::AdminRotationNotFound)?;

        storage::remove_admin_rotation(&env);
        storage::extend_instance_ttl(&env);
        events::publish_admin_rotation_cancelled(&env, &current_admin, &rotation.pending_admin);
        Ok(())
    }

    pub fn get_admin(env: Env) -> Result<Address, ContractError> {
        storage::read_admin(&env).ok_or(ContractError::NotInitialized)
    }

    pub fn get_admin_rotation(env: Env) -> Option<AdminRotation> {
        storage::read_admin_rotation(&env)
    }

    pub fn get_admin_rotation_status(env: Env) -> Result<AdminRotationStatus, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        match storage::read_admin_rotation(&env) {
            None => Ok(AdminRotationStatus::NoProposal),
            Some(rotation) => {
                let current_ledger = env.ledger().sequence();
                if current_ledger >= rotation.expires_at_ledger {
                    Ok(AdminRotationStatus::Expired(rotation))
                } else {
                    Ok(AdminRotationStatus::Active(rotation))
                }
            }
        }
    }

    pub fn get_configuration(env: Env) -> Result<ContractConfiguration, ContractError> {
        let admin = storage::read_admin(&env).ok_or(ContractError::NotInitialized)?;
        Ok(ContractConfiguration {
            response_version: CONFIGURATION_RESPONSE_VERSION,
            interface_version: INTERFACE_VERSION,
            storage_layout_version: storage::read_storage_layout_version(&env)
                .unwrap_or(storage::STORAGE_LAYOUT_VERSION),
            admin,
            supported_assets: storage::read_configured_assets(&env),
            max_supported_assets: MAX_SUPPORTED_ASSETS,
            operational_state: storage::read_operational_state(&env),
            instance_ttl_threshold: storage::DEFAULT_TTL_THRESHOLD,
            instance_ttl_extension: storage::TTL_EXTENSION_AMOUNT,
            max_session_duration_ledgers: validation::MAX_SESSION_DURATION_LEDGERS,
        })
    }

    pub fn get_commitment_domain_metadata(env: Env) -> CommitmentDomainMetadata {
        CommitmentDomainMetadata {
            response_version: COMMITMENT_DOMAIN_METADATA_RESPONSE_VERSION,
            interface_version: INTERFACE_VERSION,
            receipt_schema_version: RECEIPT_SCHEMA_VERSION,
            session_id_domain: ids::session_id_domain_hash(&env),
            usage_commitment_domain: ids::usage_commitment_domain_hash(&env),
        }
    }

    pub fn get_initialization_digest(env: Env) -> Result<BytesN<32>, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        storage::read_initialization_configuration_digest(&env).ok_or(ContractError::NotInitialized)
    }

    pub fn get_session_state_counts(env: Env) -> Result<SessionStateCounts, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(storage::read_session_state_counts(&env))
    }

    pub fn get_seller_session_counts(
        env: Env,
        seller: Address,
    ) -> Result<SessionStateCounts, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(storage::read_seller_session_state_counts(&env, &seller))
    }

    pub fn get_sessions_by_commitment(
        env: Env,
        kind: CommitmentKind,
        commitment: BytesN<32>,
    ) -> Result<Vec<BytesN<32>>, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        Ok(storage::read_sessions_by_commitment(
            &env,
            &kind,
            &commitment,
        ))
    }

    pub fn get_sessions_by_commitment_page(
        env: Env,
        kind: CommitmentKind,
        commitment: BytesN<32>,
        cursor: Option<u32>,
        limit: Option<u32>,
    ) -> Result<SessionIdPage, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        storage::read_sessions_by_commitment_page(&env, &kind, &commitment, cursor, limit)
    }

    pub fn get_sessions_by_asset(
        env: Env,
        asset: Address,
        cursor: Option<u32>,
        limit: Option<u32>,
    ) -> Result<SessionIdPage, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if storage::read_asset_status(&env, &asset).is_none() {
            return Err(ContractError::UnsupportedAsset);
        }
        storage::read_sessions_by_asset_page(&env, &asset, cursor, limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_session(
        env: Env,
        buyer: Address,
        seller: Address,
        asset: Address,
        max_amount: i128,
        expires_at_ledger: u32,
        resource_hash: BytesN<32>,
        idempotency_key: BytesN<32>,
    ) -> Result<BytesN<32>, ContractError> {
        validation::validate_commitment_scheme(
            validation::SUPPORTED_RESOURCE_SCHEME_VERSION,
            validation::SUPPORTED_RESOURCE_SCHEME_VERSION,
        )?;
        validation::validate_create_session(
            &env,
            &buyer,
            &seller,
            &asset,
            max_amount,
            expires_at_ledger,
            &resource_hash,
        )?;
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if storage::read_operational_state(&env) != OperationalState::Active {
            return Err(ContractError::CreationPaused);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let asset_cap = storage::read_asset_max_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;
        let asset_min = storage::read_asset_min_session_amount(&env, &asset)
            .ok_or(ContractError::AssetCapNotConfigured)?;
        if max_amount < asset_min {
            return Err(ContractError::InvalidAmount);
        }
        if max_amount > asset_cap {
            return Err(ContractError::AmountExceedsCap);
        }
        let asset_ceiling = storage::read_asset_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        let next_liability = storage::read_liability(&env, &asset)
            .checked_add(max_amount)
            .ok_or(ContractError::LiabilityOverflow)?;
        if next_liability > asset_ceiling {
            return Err(ContractError::AssetExposureCeilingExceeded);
        }
        let buyer_ceiling = storage::read_buyer_exposure_ceiling(&env, &asset)
            .ok_or(ContractError::ExposureCeilingNotConfigured)?;
        let next_buyer_exposure =
            storage::checked_buyer_exposure_increase(&env, &buyer, &asset, max_amount)?;
        if next_buyer_exposure > buyer_ceiling {
            return Err(ContractError::BuyerExposureCeilingExceeded);
        }

        if let Some(ceiling) = storage::read_seller_exposure_ceiling(&env, &asset) {
            let current_exposure = storage::read_seller_exposure(&env, &seller, &asset);
            let projected_exposure = current_exposure
                .checked_add(max_amount)
                .ok_or(ContractError::LiabilityOverflow)?;
            if projected_exposure > ceiling {
                return Err(ContractError::SellerExposureCeilingExceeded);
            }
        }

        if let Some(limit) = storage::read_max_buyer_open_sessions(&env) {
            let current_sessions = storage::read_buyer_open_sessions(&env, &buyer);
            if current_sessions >= limit {
                return Err(ContractError::BuyerOpenSessionsExceeded);
            }
        }

        if let Some(limit) = storage::read_max_seller_open_sessions(&env) {
            let current_sessions = storage::read_seller_open_sessions(&env, &seller);
            if current_sessions >= limit {
                return Err(ContractError::SellerOpenSessionsExceeded);
            }
        }

        storage::check_session_sequence_available(&env)?;

        if let Some(existing_session_id) =
            storage::read_idempotency_key(&env, &buyer, &idempotency_key)
        {
            let session = storage::read_session(&env, &existing_session_id)
                .ok_or(ContractError::SessionNotFound)?;
            if session.seller != seller
                || session.asset != asset
                || session.max_amount != max_amount
                || session.expires_at_ledger != expires_at_ledger
                || session.resource_hash != resource_hash
            {
                return Err(ContractError::IdempotencyConflict);
            }
            buyer.require_auth();
            return Ok(existing_session_id);
        }

        buyer.require_auth();
        let sequence = storage::take_next_session_sequence(&env)?;
        let session_id = ids::derive_session_id(
            &env,
            &ids::SessionIdInput {
                buyer: &buyer,
                seller: &seller,
                asset: &asset,
                max_amount,
                expires_at_ledger,
                resource_hash: &resource_hash,
                sequence,
                idempotency_key: &idempotency_key,
            },
        );

        let escrow = token::Client::new(&env, &asset);
        let contract = env.current_contract_address();
        let buyer_balance_before = escrow.balance(&buyer);
        let contract_balance_before = escrow.balance(&contract);
        escrow.transfer(&buyer, &contract, &max_amount);
        verify_debit(buyer_balance_before, escrow.balance(&buyer), max_amount)?;
        verify_credit(
            contract_balance_before,
            escrow.balance(&contract),
            max_amount,
        )?;
        let liability = storage::increase_liability(&env, &asset, max_amount)?;
        storage::increase_seller_exposure(&env, &seller, &asset, max_amount)?;
        storage::increment_buyer_open_sessions(&env, &buyer)?;
        storage::increment_buyer_total_sessions(&env, &buyer)?;
        storage::increment_seller_open_sessions(&env, &seller)?;
        if escrow.balance(&contract) < liability {
            return Err(ContractError::EscrowUnderfunded);
        }
        // Re-derived after the transfer so a token callback cannot have raced
        // the counter past the ceiling.
        let buyer_exposure =
            storage::checked_buyer_exposure_increase(&env, &buyer, &asset, max_amount)?;
        if liability > asset_ceiling {
            return Err(ContractError::AssetExposureCeilingExceeded);
        }
        if buyer_exposure > buyer_ceiling {
            return Err(ContractError::BuyerExposureCeilingExceeded);
        }
        storage::write_buyer_exposure(&env, &buyer, &asset, buyer_exposure);

        let current_ledger = env.ledger().sequence();
        let session = Session {
            id: session_id.clone(),
            buyer: buyer.clone(),
            seller,
            asset,
            max_amount,
            escrowed_amount: max_amount,
            settled_amount: 0,
            expires_at_ledger,
            resource_hash,
            usage_hash: None,
            status: SessionStatus::Open,
            creation_ledger: current_ledger,
            finalized_ledger: None,
            resource_scheme_version: validation::SUPPORTED_RESOURCE_SCHEME_VERSION,
            usage_scheme_version: None,
        };

        storage::write_session(&env, &session)?;
        storage::index_session_commitment(
            &env,
            &CommitmentKind::Resource,
            &session.resource_hash,
            &session_id,
        )?;
        storage::write_session_index(&env, sequence, &session_id);
        storage::write_idempotency_key(&env, &buyer, &idempotency_key, &session_id);
        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_created(&env, &session, event_sequence);

        Ok(session_id)
    }

    pub fn deprecate_asset(
        env: Env,
        asset: Address,
        reason_commitment: BytesN<32>,
    ) -> Result<(), ContractError> {
        validation::validate_reason_commitment(&env, &reason_commitment)?;
        let admin = require_admin(&env)?;
        match storage::read_asset_status(&env, &asset) {
            Some(AssetStatus::Active) => {}
            Some(AssetStatus::Deprecated) | None => return Err(ContractError::AssetNotActive),
        }

        storage::write_asset_status(&env, &asset, &AssetStatus::Deprecated);
        storage::extend_instance_ttl(&env);
        events::publish_asset_deprecated(&env, &asset, &admin, &reason_commitment);
        events::publish_asset_policy_transitioned(
            &env,
            &asset,
            &admin,
            AssetLifecycle::Active,
            AssetLifecycle::Deprecated,
            Some(reason_commitment.clone()),
        );
        Ok(())
    }

    pub fn remove_asset(
        env: Env,
        asset: Address,
        reason_commitment: BytesN<32>,
    ) -> Result<(), ContractError> {
        validation::validate_reason_commitment(&env, &reason_commitment)?;
        let admin = require_admin(&env)?;
        if storage::read_asset_status(&env, &asset) != Some(AssetStatus::Deprecated) {
            return Err(ContractError::AssetNotDeprecated);
        }
        if storage::read_liability(&env, &asset) != 0 {
            return Err(ContractError::AssetLiabilityOutstanding);
        }

        // Delete every policy record so nothing about the asset can be read as
        // active configuration; session history is untouched.
        storage::remove_from_supported_assets(&env, &asset);
        storage::remove_asset_status(&env, &asset);
        storage::remove_asset_max_session_amount(&env, &asset);
        storage::remove_asset_min_session_amount(&env, &asset);
        storage::remove_asset_exposure_ceiling(&env, &asset);
        storage::remove_buyer_exposure_ceiling(&env, &asset);
        storage::remove_seller_exposure_ceiling(&env, &asset);
        storage::remove_cap_increase_proposal(&env, &asset);
        storage::remove_liability(&env, &asset);
        storage::extend_instance_ttl(&env);
        events::publish_asset_removed(&env, &asset, &admin, &reason_commitment);
        events::publish_asset_policy_transitioned(
            &env,
            &asset,
            &admin,
            AssetLifecycle::Deprecated,
            AssetLifecycle::NotConfigured,
            Some(reason_commitment.clone()),
        );
        Ok(())
    }

    pub fn pause_creation(env: Env) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        match storage::read_operational_state(&env) {
            OperationalState::Active => {}
            OperationalState::Paused | OperationalState::Deprecated => {
                return Err(ContractError::OperationalStateUnchanged);
            }
        }
        storage::write_operational_state(&env, &OperationalState::Paused);
        storage::extend_instance_ttl(&env);
        events::publish_creation_paused(&env, &admin);
        Ok(())
    }

    pub fn resume_creation(env: Env) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        match storage::read_operational_state(&env) {
            OperationalState::Paused => {}
            OperationalState::Active | OperationalState::Deprecated => {
                return Err(ContractError::OperationalStateUnchanged);
            }
        }
        storage::write_operational_state(&env, &OperationalState::Active);
        storage::extend_instance_ttl(&env);
        events::publish_creation_resumed(&env, &admin);
        Ok(())
    }

    pub fn recover_surplus(
        env: Env,
        asset: Address,
        recipient: Address,
        amount: i128,
    ) -> Result<(), ContractError> {
        let _admin = require_admin(&env)?;
        if storage::read_asset_status(&env, &asset).is_none() {
            return Err(ContractError::UnsupportedAsset);
        }
        if amount <= 0 {
            return Err(ContractError::InvalidAmount);
        }

        let escrow = token::Client::new(&env, &asset);
        let contract = env.current_contract_address();
        let balance_before = escrow.balance(&contract);
        let liability = storage::read_liability(&env, &asset);
        if balance_before < liability {
            return Err(ContractError::EscrowUnderfunded);
        }
        let surplus = balance_before - liability;
        if amount > surplus {
            return Err(ContractError::EscrowUnderfunded);
        }

        let recipient_balance_before = escrow.balance(&recipient);
        escrow.transfer(&contract, &recipient, &amount);
        verify_debit(balance_before, escrow.balance(&contract), amount)?;
        verify_credit(recipient_balance_before, escrow.balance(&recipient), amount)?;
        if escrow.balance(&contract) < liability {
            return Err(ContractError::EscrowUnderfunded);
        }

        events::publish_surplus_recovered(&env, &asset, &recipient, amount);
        storage::extend_instance_ttl(&env);
        Ok(())
    }

    pub fn settle(
        env: Env,
        session_id: BytesN<32>,
        actual_amount: i128,
        usage_hash: BytesN<32>,
    ) -> Result<(), ContractError> {
        Self::validate_usage_receipt_schema_version(&env, RECEIPT_SCHEMA_VERSION)?;
        Self::settle_with_usage_receipt_impl(
            &env,
            &session_id,
            actual_amount,
            &usage_hash,
            RECEIPT_SCHEMA_VERSION,
            None,
        )
    }

    pub fn settle_with_usage_receipt(
        env: Env,
        session_id: BytesN<32>,
        actual_amount: i128,
        usage_hash: BytesN<32>,
        schema_version: u32,
        receipt: Bytes,
    ) -> Result<(), ContractError> {
        Self::settle_with_usage_receipt_impl(
            &env,
            &session_id,
            actual_amount,
            &usage_hash,
            schema_version,
            Some(&receipt),
        )
    }

    pub fn settle_with_receipt(
        env: Env,
        session_id: BytesN<32>,
        actual_amount: i128,
        usage_hash: BytesN<32>,
        receipt: Bytes,
    ) -> Result<(), ContractError> {
        Self::settle_with_usage_receipt(
            env,
            session_id,
            actual_amount,
            usage_hash,
            RECEIPT_SCHEMA_VERSION,
            receipt,
        )
    }

    fn settle_with_usage_receipt_impl(
        env: &Env,
        session_id: &BytesN<32>,
        actual_amount: i128,
        usage_hash: &BytesN<32>,
        schema_version: u32,
        receipt: Option<&Bytes>,
    ) -> Result<(), ContractError> {
        if let Some(receipt) = receipt {
            validation::validate_usage_receipt_size(receipt.len())?;
            if receipt.len() > usage_receipt_size_policy(env).max_size_bytes {
                return Err(ContractError::UsageReceiptTooLarge);
            }
            Self::validate_usage_receipt_schema_version(env, schema_version)?;
        }
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }

        validation::validate_commitment_scheme(
            validation::SUPPORTED_USAGE_SCHEME_VERSION,
            validation::SUPPORTED_USAGE_SCHEME_VERSION,
        )?;
        validation::validate_usage_receipt(&env, &session, actual_amount, usage_hash)?;
        session.seller.require_auth();
        let escrowed_amount = session.escrowed_amount;
        let contract = env.current_contract_address();
        let asset = token::Client::new(&env, &session.asset);
        if escrowed_amount != session.max_amount
            || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
        {
            return Err(ContractError::EscrowUnderfunded);
        }
        let refunded_amount = escrowed_amount - actual_amount;
        let buyer_exposure = storage::checked_buyer_exposure_decrease(
            &env,
            &session.buyer,
            &session.asset,
            escrowed_amount,
        )?;
        let contract_balance_before = asset.balance(&contract);
        let seller_balance_before = asset.balance(&session.seller);
        let buyer_balance_before = asset.balance(&session.buyer);
        storage::decrease_liability(&env, &session.asset, escrowed_amount)?;
        storage::decrease_seller_exposure(&env, &session.seller, &session.asset, escrowed_amount)?;
        storage::decrement_buyer_open_sessions(&env, &session.buyer)?;
        storage::decrement_seller_open_sessions(&env, &session.seller)?;
        storage::write_buyer_exposure(&env, &session.buyer, &session.asset, buyer_exposure);
        asset.transfer(&contract, &session.seller, &actual_amount);
        if refunded_amount > 0 {
            asset.transfer(&contract, &session.buyer, &refunded_amount);
        }
        verify_debit(
            contract_balance_before,
            asset.balance(&contract),
            escrowed_amount,
        )?;
        verify_credit(
            seller_balance_before,
            asset.balance(&session.seller),
            actual_amount,
        )?;
        verify_credit(
            buyer_balance_before,
            asset.balance(&session.buyer),
            refunded_amount,
        )?;
        session.settled_amount = actual_amount;
        session.escrowed_amount = 0;
        session.usage_hash = Some(usage_hash.clone());
        session.status = SessionStatus::Settled;
        session.finalized_ledger = Some(env.ledger().sequence());
        session.usage_scheme_version = Some(validation::SUPPORTED_USAGE_SCHEME_VERSION);
        storage::write_session(&env, &session)?;
        storage::index_session_commitment(&env, &CommitmentKind::Usage, &usage_hash, &session_id)?;
        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_settled(
            &env,
            session_id,
            &session.seller,
            &session.asset,
            actual_amount,
            refunded_amount,
            &usage_hash,
            event_sequence,
        );
        if let Some(receipt) = receipt {
            let receipt_digest =
                ids::usage_receipt_digest(&env, session_id, usage_hash, schema_version, receipt);
            storage::write_usage_receipt_record(
                &env,
                session_id,
                &UsageReceiptRecord {
                    session_id: (*session_id).clone(),
                    schema_version,
                    size_bytes: receipt.len(),
                    receipt_digest: receipt_digest.clone(),
                    finalized_ledger: env.ledger().sequence(),
                },
            );
            events::publish_usage_receipt_recorded(
                &env,
                session_id,
                schema_version,
                receipt.len(),
                &receipt_digest,
            );
        }

        Ok(())
    }

    pub fn preview_settle(
        env: Env,
        session_id: BytesN<32>,
        actual_amount: i128,
    ) -> SettlementPreview {
        let session = match storage::read_session(&env, &session_id) {
            Some(s) => s,
            None => {
                return SettlementPreview {
                    eligible: false,
                    actual_amount,
                    seller_payout: 0,
                    buyer_refund: 0,
                    is_expired: false,
                    rejection_reason: SettlementRejectionReason::NotFound,
                };
            }
        };

        let is_expired = env.ledger().sequence() >= session.expires_at_ledger;

        let rejection_reason = match &session.status {
            SessionStatus::Settled => SettlementRejectionReason::AlreadySettled,
            SessionStatus::Cancelled => SettlementRejectionReason::AlreadyCancelled,
            SessionStatus::Expired => SettlementRejectionReason::AlreadyExpired,
            SessionStatus::Rejected => SettlementRejectionReason::AlreadyRejected,
            SessionStatus::Open => {
                if validation::validate_commitment_scheme(
                    session.resource_scheme_version,
                    validation::SUPPORTED_RESOURCE_SCHEME_VERSION,
                )
                .is_err()
                {
                    SettlementRejectionReason::UnsupportedScheme
                } else if actual_amount <= 0 {
                    SettlementRejectionReason::InvalidAmount
                } else if actual_amount > session.max_amount {
                    SettlementRejectionReason::AmountExceedsCap
                } else if is_expired {
                    SettlementRejectionReason::Expired
                } else {
                    let contract = env.current_contract_address();
                    let asset = token::Client::new(&env, &session.asset);
                    if session.escrowed_amount != session.max_amount
                        || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
                    {
                        SettlementRejectionReason::EscrowUnderfunded
                    } else {
                        SettlementRejectionReason::None
                    }
                }
            }
        };

        let eligible = rejection_reason == SettlementRejectionReason::None;
        let (seller_payout, buyer_refund) = if eligible {
            (actual_amount, session.escrowed_amount - actual_amount)
        } else {
            (0, 0)
        };

        SettlementPreview {
            eligible,
            actual_amount,
            seller_payout,
            buyer_refund,
            is_expired,
            rejection_reason,
        }
    }

    pub fn preview_cancel(env: Env, session_id: BytesN<32>) -> CancellationPreview {
        let session = match storage::read_session(&env, &session_id) {
            Some(s) => s,
            None => {
                return CancellationPreview {
                    eligible: false,
                    refundable_amount: 0,
                    is_expired: false,
                    rejection_reason: CancellationRejectionReason::NotFound,
                };
            }
        };

        let is_expired = env.ledger().sequence() >= session.expires_at_ledger;

        let rejection_reason = match &session.status {
            SessionStatus::Settled => CancellationRejectionReason::AlreadySettled,
            SessionStatus::Cancelled => CancellationRejectionReason::AlreadyCancelled,
            SessionStatus::Expired => CancellationRejectionReason::AlreadyExpired,
            SessionStatus::Rejected => CancellationRejectionReason::AlreadyRejected,
            SessionStatus::Open => {
                if is_expired {
                    CancellationRejectionReason::Expired
                } else {
                    let contract = env.current_contract_address();
                    let asset = token::Client::new(&env, &session.asset);
                    if session.escrowed_amount != session.max_amount
                        || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
                    {
                        CancellationRejectionReason::EscrowUnderfunded
                    } else {
                        CancellationRejectionReason::None
                    }
                }
            }
        };

        let eligible = rejection_reason == CancellationRejectionReason::None;
        let refundable_amount = if eligible { session.escrowed_amount } else { 0 };

        CancellationPreview {
            eligible,
            refundable_amount,
            is_expired,
            rejection_reason,
        }
    }

    /// Read-only, authorization-free view of whether the buyer may cancel
    /// `session_id`. Mirrors `preview_cancel` validation without mutating
    /// state, extending TTLs, or emitting events. Safe to repeat and replay.
    pub fn get_buyer_cancellation_capability(
        env: Env,
        session_id: BytesN<32>,
    ) -> BuyerCancellationCapability {
        let session = match storage::read_session(&env, &session_id) {
            Some(s) => s,
            None => {
                return BuyerCancellationCapability {
                    response_version: BUYER_CANCELLATION_CAPABILITY_RESPONSE_VERSION,
                    session_id,
                    eligible: false,
                    refundable_amount: 0,
                    is_expired: false,
                    rejection_reason: CancellationRejectionReason::NotFound,
                };
            }
        };

        let is_expired = env.ledger().sequence() >= session.expires_at_ledger;

        let rejection_reason = match &session.status {
            SessionStatus::Settled => CancellationRejectionReason::AlreadySettled,
            SessionStatus::Cancelled => CancellationRejectionReason::AlreadyCancelled,
            SessionStatus::Expired => CancellationRejectionReason::AlreadyExpired,
            SessionStatus::Rejected => CancellationRejectionReason::AlreadyRejected,
            SessionStatus::Open => {
                if is_expired {
                    CancellationRejectionReason::Expired
                } else {
                    let contract = env.current_contract_address();
                    let asset = token::Client::new(&env, &session.asset);
                    if session.escrowed_amount != session.max_amount
                        || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
                    {
                        CancellationRejectionReason::EscrowUnderfunded
                    } else {
                        CancellationRejectionReason::None
                    }
                }
            }
        };

        let eligible = rejection_reason == CancellationRejectionReason::None;
        let refundable_amount = if eligible {
            session.escrowed_amount
        } else {
            0
        };

        BuyerCancellationCapability {
            response_version: BUYER_CANCELLATION_CAPABILITY_RESPONSE_VERSION,
            session_id,
            eligible,
            refundable_amount,
            is_expired,
            rejection_reason,
        }
    }

    pub fn cancel(env: Env, session_id: BytesN<32>) -> Result<(), ContractError> {
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }

        if env.ledger().sequence() >= session.expires_at_ledger {
            return Err(ContractError::ExpiredSession);
        }
        session.buyer.require_auth();
        let refunded_amount = session.escrowed_amount;
        let asset = token::Client::new(&env, &session.asset);
        let contract = env.current_contract_address();
        if refunded_amount != session.max_amount
            || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
        {
            return Err(ContractError::EscrowUnderfunded);
        }
        let buyer_exposure = storage::checked_buyer_exposure_decrease(
            &env,
            &session.buyer,
            &session.asset,
            refunded_amount,
        )?;
        let contract_balance_before = asset.balance(&contract);
        let buyer_balance_before = asset.balance(&session.buyer);
        storage::decrease_liability(&env, &session.asset, refunded_amount)?;
        storage::decrease_seller_exposure(&env, &session.seller, &session.asset, refunded_amount)?;
        storage::decrement_buyer_open_sessions(&env, &session.buyer)?;
        storage::decrement_seller_open_sessions(&env, &session.seller)?;
        storage::write_buyer_exposure(&env, &session.buyer, &session.asset, buyer_exposure);
        asset.transfer(&contract, &session.buyer, &refunded_amount);
        verify_debit(
            contract_balance_before,
            asset.balance(&contract),
            refunded_amount,
        )?;
        verify_credit(
            buyer_balance_before,
            asset.balance(&session.buyer),
            refunded_amount,
        )?;
        session.escrowed_amount = 0;
        session.status = SessionStatus::Cancelled;
        session.finalized_ledger = Some(env.ledger().sequence());
        storage::write_session(&env, &session)?;
        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_cancelled(
            &env,
            &session_id,
            &session.buyer,
            &session.asset,
            refunded_amount,
            event_sequence,
        );

        Ok(())
    }

    pub fn reduce_session_cap(
        env: Env,
        session_id: BytesN<32>,
        new_max_amount: i128,
    ) -> Result<(), ContractError> {
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }

        if env.ledger().sequence() >= session.expires_at_ledger {
            return Err(ContractError::ExpiredSession);
        }
        validation::validate_cap_reduction_amount(&session, new_max_amount)?;

        session.buyer.require_auth();

        let previous_max_amount = session.max_amount;
        let refund_difference = previous_max_amount - new_max_amount;
        let asset = token::Client::new(&env, &session.asset);
        let contract = env.current_contract_address();

        if session.escrowed_amount != previous_max_amount
            || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
        {
            return Err(ContractError::EscrowUnderfunded);
        }
        let buyer_exposure = storage::checked_buyer_exposure_decrease(
            &env,
            &session.buyer,
            &session.asset,
            refund_difference,
        )?;
        let contract_balance_before = asset.balance(&contract);
        let buyer_balance_before = asset.balance(&session.buyer);
        storage::decrease_liability(&env, &session.asset, refund_difference)?;
        storage::decrease_seller_exposure(
            &env,
            &session.seller,
            &session.asset,
            refund_difference,
        )?;
        storage::write_buyer_exposure(&env, &session.buyer, &session.asset, buyer_exposure);
        asset.transfer(&contract, &session.buyer, &refund_difference);

        verify_debit(
            contract_balance_before,
            asset.balance(&contract),
            refund_difference,
        )?;
        verify_credit(
            buyer_balance_before,
            asset.balance(&session.buyer),
            refund_difference,
        )?;

        session.max_amount = new_max_amount;
        session.escrowed_amount = new_max_amount;
        storage::write_session(&env, &session)?;

        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_cap_reduced(
            &env,
            &session_id,
            &session.buyer,
            &session.asset,
            previous_max_amount,
            new_max_amount,
            refund_difference,
            event_sequence,
        );

        Ok(())
    }

    pub fn preview_reduce_session_cap(
        env: Env,
        session_id: BytesN<32>,
        new_max_amount: i128,
    ) -> CapReductionPreview {
        let session = match storage::read_session(&env, &session_id) {
            Some(s) => s,
            None => {
                return CapReductionPreview {
                    eligible: false,
                    new_max_amount,
                    refund_amount: 0,
                    exposure_reduction: 0,
                    is_expired: false,
                    rejection_reason: CapReductionRejectionReason::NotFound,
                };
            }
        };

        let is_expired = env.ledger().sequence() >= session.expires_at_ledger;

        let rejection_reason = match &session.status {
            SessionStatus::Settled => CapReductionRejectionReason::AlreadySettled,
            SessionStatus::Cancelled => CapReductionRejectionReason::AlreadyCancelled,
            SessionStatus::Expired => CapReductionRejectionReason::AlreadyExpired,
            SessionStatus::Rejected => CapReductionRejectionReason::AlreadyRejected,
            SessionStatus::Open => {
                if is_expired {
                    CapReductionRejectionReason::Expired
                } else if validation::validate_cap_reduction_amount(&session, new_max_amount)
                    .is_err()
                {
                    CapReductionRejectionReason::InvalidCapReduction
                } else {
                    let contract = env.current_contract_address();
                    let asset = token::Client::new(&env, &session.asset);
                    if session.escrowed_amount != session.max_amount
                        || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
                    {
                        CapReductionRejectionReason::EscrowUnderfunded
                    } else {
                        CapReductionRejectionReason::None
                    }
                }
            }
        };

        let eligible = rejection_reason == CapReductionRejectionReason::None;
        let (refund_amount, exposure_reduction) = if eligible {
            let delta = session.max_amount.checked_sub(new_max_amount).unwrap_or(0);
            (delta, delta)
        } else {
            (0, 0)
        };

        CapReductionPreview {
            eligible,
            new_max_amount,
            refund_amount,
            exposure_reduction,
            is_expired,
            rejection_reason,
        }
    }

    pub fn reject(env: Env, session_id: BytesN<32>) -> Result<(), ContractError> {
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }
        if env.ledger().sequence() >= session.expires_at_ledger {
            return Err(ContractError::ExpiredSession);
        }

        session.seller.require_auth();
        let refunded_amount = session.escrowed_amount;
        let asset = token::Client::new(&env, &session.asset);
        let contract = env.current_contract_address();
        if refunded_amount != session.max_amount
            || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
        {
            return Err(ContractError::EscrowUnderfunded);
        }

        let buyer_exposure = storage::checked_buyer_exposure_decrease(
            &env,
            &session.buyer,
            &session.asset,
            refunded_amount,
        )?;
        let contract_balance_before = asset.balance(&contract);
        let buyer_balance_before = asset.balance(&session.buyer);
        storage::decrease_liability(&env, &session.asset, refunded_amount)?;
        storage::decrease_seller_exposure(&env, &session.seller, &session.asset, refunded_amount)?;
        storage::decrement_buyer_open_sessions(&env, &session.buyer)?;
        storage::decrement_seller_open_sessions(&env, &session.seller)?;
        storage::write_buyer_exposure(&env, &session.buyer, &session.asset, buyer_exposure);
        asset.transfer(&contract, &session.buyer, &refunded_amount);
        verify_debit(
            contract_balance_before,
            asset.balance(&contract),
            refunded_amount,
        )?;
        verify_credit(
            buyer_balance_before,
            asset.balance(&session.buyer),
            refunded_amount,
        )?;

        session.escrowed_amount = 0;
        session.status = SessionStatus::Rejected;
        session.finalized_ledger = Some(env.ledger().sequence());
        storage::write_session(&env, &session)?;
        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_rejected(
            &env,
            &session_id,
            &session.seller,
            &session.buyer,
            &session.asset,
            refunded_amount,
            event_sequence,
        );
        Ok(())
    }

    pub fn recover_expired(env: Env, session_id: BytesN<32>) -> Result<(), ContractError> {
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }
        if env.ledger().sequence() < session.expires_at_ledger {
            return Err(ContractError::SessionNotExpired);
        }

        recover_open_session(&env, &mut session)?;
        Ok(())
    }

    pub fn recover_expired_batch(
        env: Env,
        session_ids: Vec<BytesN<32>>,
    ) -> Result<Vec<BatchRecoveryResult>, ContractError> {
        if session_ids.is_empty() || session_ids.len() > MAX_RECOVERY_BATCH_SIZE {
            return Err(ContractError::InvalidBatchSize);
        }

        let mut seen = Vec::new(&env);
        let mut results = Vec::new(&env);
        for session_id in session_ids.iter() {
            if seen.iter().any(|seen_id| seen_id == session_id) {
                results.push_back(batch_result(session_id, BatchRecoveryStatus::Duplicate, 0));
                continue;
            }
            seen.push_back(session_id.clone());

            let Some(mut session) = storage::read_session(&env, &session_id) else {
                results.push_back(batch_result(session_id, BatchRecoveryStatus::NotFound, 0));
                continue;
            };

            let status = match session.status {
                SessionStatus::Settled => BatchRecoveryStatus::AlreadySettled,
                SessionStatus::Cancelled => BatchRecoveryStatus::AlreadyCancelled,
                SessionStatus::Expired => BatchRecoveryStatus::AlreadyRecovered,
                SessionStatus::Rejected => BatchRecoveryStatus::AlreadyRejected,
                SessionStatus::Open if env.ledger().sequence() < session.expires_at_ledger => {
                    BatchRecoveryStatus::NotExpired
                }
                SessionStatus::Open => {
                    let refunded_amount = session.escrowed_amount;
                    match recover_open_session(&env, &mut session) {
                        Ok(()) => {
                            results.push_back(batch_result(
                                session_id,
                                BatchRecoveryStatus::Recovered,
                                refunded_amount,
                            ));
                            continue;
                        }
                        Err(
                            ContractError::EscrowUnderfunded
                            | ContractError::LiabilityUnderflow
                            | ContractError::BuyerExposureUnderflow,
                        ) => BatchRecoveryStatus::EscrowUnavailable,
                        Err(error) => return Err(error),
                    }
                }
            };
            results.push_back(batch_result(session_id, status, 0));
        }

        Ok(results)
    }

    pub fn preview_recover_expired_batch(
        env: Env,
        session_ids: Vec<BytesN<32>>,
    ) -> Result<Vec<BatchRecoveryResult>, ContractError> {
        if session_ids.is_empty() || session_ids.len() > MAX_RECOVERY_BATCH_SIZE {
            return Err(ContractError::InvalidBatchSize);
        }

        let mut seen = Vec::new(&env);
        let mut results = Vec::new(&env);
        let current_ledger = env.ledger().sequence();
        let contract = env.current_contract_address();

        for session_id in session_ids.iter() {
            if seen.iter().any(|seen_id| seen_id == session_id) {
                results.push_back(batch_result(session_id, BatchRecoveryStatus::Duplicate, 0));
                continue;
            }
            seen.push_back(session_id.clone());

            let Some(session) = storage::read_session(&env, &session_id) else {
                results.push_back(batch_result(session_id, BatchRecoveryStatus::NotFound, 0));
                continue;
            };

            let status = match session.status {
                SessionStatus::Settled => BatchRecoveryStatus::AlreadySettled,
                SessionStatus::Cancelled => BatchRecoveryStatus::AlreadyCancelled,
                SessionStatus::Expired => BatchRecoveryStatus::AlreadyRecovered,
                SessionStatus::Rejected => BatchRecoveryStatus::AlreadyRejected,
                SessionStatus::Open if current_ledger < session.expires_at_ledger => {
                    BatchRecoveryStatus::NotExpired
                }
                SessionStatus::Open => {
                    let refunded_amount = session.escrowed_amount;
                    let asset = token::Client::new(&env, &session.asset);
                    if refunded_amount != session.max_amount
                        || asset.balance(&contract) < storage::read_liability(&env, &session.asset)
                    {
                        BatchRecoveryStatus::EscrowUnavailable
                    } else {
                        results.push_back(batch_result(
                            session_id,
                            BatchRecoveryStatus::Recovered,
                            refunded_amount,
                        ));
                        continue;
                    }
                }
            };
            results.push_back(batch_result(session_id, status, 0));
        }

        Ok(results)
    }

    pub fn get_recoverability(env: Env, session_id: BytesN<32>) -> SessionRecoverability {
        let current_ledger = env.ledger().sequence();
        let session = match storage::read_session(&env, &session_id) {
            Some(session) => session,
            None => {
                return SessionRecoverability {
                    response_version: RECOVERABILITY_RESPONSE_VERSION,
                    status: RecoverabilityStatus::NotFound,
                    expires_at_ledger: 0,
                    current_ledger,
                    recipient: None,
                    asset: None,
                    refundable_amount: 0,
                };
            }
        };

        let status = match session.status {
            SessionStatus::Settled => RecoverabilityStatus::AlreadySettled,
            SessionStatus::Cancelled => RecoverabilityStatus::AlreadyCancelled,
            SessionStatus::Expired => RecoverabilityStatus::AlreadyRecovered,
            SessionStatus::Rejected => RecoverabilityStatus::AlreadyRejected,
            SessionStatus::Open if current_ledger < session.expires_at_ledger => {
                RecoverabilityStatus::NotExpired
            }
            SessionStatus::Open => RecoverabilityStatus::Recoverable,
        };
        let refundable_amount = if status == RecoverabilityStatus::Recoverable {
            session.escrowed_amount
        } else {
            0
        };

        SessionRecoverability {
            response_version: RECOVERABILITY_RESPONSE_VERSION,
            status,
            expires_at_ledger: session.expires_at_ledger,
            current_ledger,
            recipient: Some(session.buyer),
            asset: Some(session.asset),
            refundable_amount,
        }
    }

    /// Read-only solvency snapshot for a caller-supplied list of one to
    /// `MAX_SOLVENCY_QUERY_ASSETS` assets. Results preserve input order.
    /// Duplicates are evaluated independently and returned once per
    /// occurrence. Assets unknown to this deployment are reported as
    /// `Unknown` with zero values and are never called, so arbitrary
    /// contracts cannot be invoked. `surplus` is `balance - liability`
    /// (negative when underfunded).
    pub fn get_solvency(
        env: Env,
        assets: Vec<Address>,
    ) -> Result<Vec<AssetSolvency>, ContractError> {
        if assets.is_empty() || assets.len() > MAX_SOLVENCY_QUERY_ASSETS {
            return Err(ContractError::InvalidBatchSize);
        }
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }

        let contract = env.current_contract_address();
        let mut results = Vec::new(&env);
        for asset in assets.iter() {
            let state = match storage::read_asset_status(&env, &asset) {
                Some(AssetStatus::Active) => SolvencyAssetState::Active,
                Some(AssetStatus::Deprecated) => SolvencyAssetState::Deprecated,
                None => {
                    results.push_back(AssetSolvency {
                        asset,
                        state: SolvencyAssetState::Unknown,
                        balance: 0,
                        liability: 0,
                        surplus: 0,
                    });
                    continue;
                }
            };
            let balance = token::Client::new(&env, &asset).balance(&contract);
            let liability = storage::read_liability(&env, &asset);
            results.push_back(AssetSolvency {
                asset,
                state,
                balance,
                liability,
                surplus: balance.saturating_sub(liability),
            });
        }
        Ok(results)
    }

    pub fn get_session(env: Env, session_id: BytesN<32>) -> Result<Session, ContractError> {
        storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)
    }

    pub fn get_session_terms_digest(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<BytesN<32>, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        Ok(ids::immutable_session_terms_digest(
            &env,
            &session.id,
            &session.buyer,
            &session.seller,
            &session.asset,
            session.max_amount,
            session.creation_ledger,
            &session.resource_hash,
            session.resource_scheme_version,
        ))
    }

    pub fn get_terminal_evidence(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<TerminalEvidence, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        if session.status == SessionStatus::Open {
            return Ok(TerminalEvidence::Nonterminal);
        }
        let finalized_ledger = session
            .finalized_ledger
            .ok_or(ContractError::InvalidStateTransition)?;
        let digest = ids::terminal_evidence_digest(
            &env,
            &session.id,
            &session.status,
            finalized_ledger,
            &session.usage_hash,
        );
        Ok(TerminalEvidence::Terminal(TerminalEvidenceDigest {
            evidence_version: TERMINAL_EVIDENCE_VERSION,
            status: session.status,
            finalized_ledger,
            usage_hash: session.usage_hash,
            digest,
        }))
    }

    pub fn get_session_batch(
        env: Env,
        session_ids: Vec<BytesN<32>>,
    ) -> Result<Vec<BatchSessionResult>, ContractError> {
        if session_ids.is_empty() || session_ids.len() > MAX_SESSION_QUERY_BATCH_SIZE {
            return Err(ContractError::InvalidBatchSize);
        }

        let mut results = Vec::new(&env);
        for session_id in session_ids.iter() {
            let status = match storage::read_session(&env, &session_id) {
                Some(session) => BatchSessionStatus::Found(session),
                None => BatchSessionStatus::NotFound,
            };
            results.push_back(BatchSessionResult { session_id, status });
        }

        Ok(results)
    }

    /// Returns a bounded, cursor-stable page over the append-only session index.
    pub fn get_sessions_page(
        env: Env,
        cursor: u64,
        limit: u32,
    ) -> Result<SessionPage, ContractError> {
        if limit == 0 || limit > MAX_SESSION_QUERY_BATCH_SIZE {
            return Err(ContractError::InvalidBatchSize);
        }
        let next_sequence = storage::read_next_session_sequence(&env);
        let mut sessions = Vec::new(&env);
        let mut sequence = cursor;
        while sequence < next_sequence && sessions.len() < limit {
            if let Some(session_id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &session_id) {
                    sessions.push_back(session);
                }
            }
            sequence = sequence.saturating_add(1);
        }
        Ok(SessionPage {
            response_version: 1,
            sessions,
            next_cursor: sequence,
            complete: sequence >= next_sequence,
        })
    }

    pub fn get_expired_session_count(env: Env, asset: Address) -> Result<u32, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let now = env.ledger().sequence();
        let mut count = 0u32;
        let total = storage::read_next_session_sequence(&env);
        for sequence in 0..total {
            if let Some(id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &id) {
                    if session.asset == asset
                        && session.status == SessionStatus::Open
                        && session.expires_at_ledger <= now
                    {
                        count = count.saturating_add(1);
                    }
                }
            }
        }
        Ok(count)
    }

    pub fn get_open_session_age_buckets(
        env: Env,
        asset: Address,
        bucket_size: u32,
        bucket_count: u32,
    ) -> Result<SessionAgeDistribution, ContractError> {
        if bucket_size == 0 || bucket_count == 0 || bucket_count > 16 {
            return Err(ContractError::InvalidBatchSize);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let now = env.ledger().sequence();
        let mut buckets = Vec::new(&env);
        for _ in 0..bucket_count {
            buckets.push_back(0u32);
        }
        let mut open_count = 0u32;
        let total = storage::read_next_session_sequence(&env);
        for sequence in 0..total {
            if let Some(id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &id) {
                    if session.asset == asset && session.status == SessionStatus::Open {
                        open_count = open_count.saturating_add(1);
                        let age = now.saturating_sub(session.creation_ledger);
                        let bucket = (age / bucket_size).min(bucket_count - 1);
                        let current = buckets.get(bucket).unwrap_or(0);
                        buckets.set(bucket, current.saturating_add(1));
                    }
                }
            }
        }
        Ok(SessionAgeDistribution {
            response_version: 1,
            open_count,
            buckets,
            as_of_ledger: now,
        })
    }

    pub fn get_asset_settlement_volume(
        env: Env,
        asset: Address,
    ) -> Result<SettlementVolumeAggregate, ContractError> {
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        let mut volume = 0i128;
        let mut settled_sessions = 0u32;
        let total = storage::read_next_session_sequence(&env);
        for sequence in 0..total {
            if let Some(id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &id) {
                    if session.asset == asset && session.status == SessionStatus::Settled {
                        volume = volume.saturating_add(session.settled_amount);
                        settled_sessions = settled_sessions.saturating_add(1);
                    }
                }
            }
        }
        Ok(SettlementVolumeAggregate {
            response_version: 1,
            asset: Some(asset),
            buyer: None,
            seller: None,
            settled_sessions,
            volume,
            as_of_ledger: env.ledger().sequence(),
        })
    }

    pub fn get_buyer_settlement_volume(
        env: Env,
        buyer: Address,
    ) -> SettlementVolumeAggregate {
        let mut volume = 0i128;
        let mut settled_sessions = 0u32;
        let total = storage::read_next_session_sequence(&env);
        for sequence in 0..total {
            if let Some(id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &id) {
                    if session.buyer == buyer && session.status == SessionStatus::Settled {
                        volume = volume.saturating_add(session.settled_amount);
                        settled_sessions = settled_sessions.saturating_add(1);
                    }
                }
            }
        }
        SettlementVolumeAggregate {
            response_version: 1,
            asset: None,
            buyer: Some(buyer),
            seller: None,
            settled_sessions,
            volume,
            as_of_ledger: env.ledger().sequence(),
        }
    }

    pub fn get_seller_settlement_volume(
        env: Env,
        seller: Address,
    ) -> SettlementVolumeAggregate {
        let mut volume = 0i128;
        let mut settled_sessions = 0u32;
        let total = storage::read_next_session_sequence(&env);
        for sequence in 0..total {
            if let Some(id) = storage::read_session_index(&env, sequence) {
                if let Some(session) = storage::read_session(&env, &id) {
                    if session.seller == seller && session.status == SessionStatus::Settled {
                        volume = volume.saturating_add(session.settled_amount);
                        settled_sessions = settled_sessions.saturating_add(1);
                    }
                }
            }
        }
        SettlementVolumeAggregate {
            response_version: 1,
            asset: None,
            buyer: None,
            seller: Some(seller),
            settled_sessions,
            volume,
            as_of_ledger: env.ledger().sequence(),
        }
    }

    pub fn get_session_terminal_reason(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<TerminalReasonRecord, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        let reason_code = match session.status {
            SessionStatus::Settled => 1,
            SessionStatus::Cancelled => 2,
            SessionStatus::Expired => 3,
            SessionStatus::Rejected => 4,
            SessionStatus::Open => 0,
        };
        Ok(TerminalReasonRecord {
            session_id,
            status: session.status,
            finalized_ledger: session.finalized_ledger,
            reason_code,
        })
    }

    pub fn get_event_version_negotiation(_env: Env) -> EventVersionNegotiation {
        EventVersionNegotiation {
            response_version: 1,
            event_schema_version: RECEIPT_SCHEMA_VERSION,
            min_supported_version: 1,
            max_supported_version: RECEIPT_SCHEMA_VERSION,
        }
    }

    pub fn get_resource_hash_length_policy(_env: Env) -> (u32, u32) {
        (validation::RESOURCE_HASH_LENGTH, validation::RESOURCE_HASH_LENGTH)
    }

    fn usage_receipt_size_policy(env: &Env) -> UsageReceiptSizePolicy {
        storage::read_usage_receipt_size_policy(env).unwrap_or(UsageReceiptSizePolicy {
            response_version: USAGE_RECEIPT_SIZE_POLICY_RESPONSE_VERSION,
            max_size_bytes: validation::DEFAULT_USAGE_RECEIPT_SIZE_BYTES,
            min_size_bytes: validation::MIN_USAGE_RECEIPT_SIZE_BYTES,
            max_allowed_size_bytes: validation::MAX_USAGE_RECEIPT_SIZE_BYTES,
            updated_at_ledger: 0,
        })
    }

    fn usage_receipt_schema_registry(env: &Env) -> Vec<UsageReceiptSchemaEntry> {
        storage::read_usage_receipt_schema_registry(env).unwrap_or_else(|| {
            let mut registry = Vec::new(env);
            registry.push_back(UsageReceiptSchemaEntry {
                schema_version: RECEIPT_SCHEMA_VERSION,
                status: UsageReceiptSchemaStatus::Supported,
            });
            registry
        })
    }

    fn cancellation_retention_policy(env: &Env) -> EvidenceRetentionPolicy {
        storage::read_cancellation_retention_policy(env).unwrap_or(EvidenceRetentionPolicy {
            response_version: EVIDENCE_RETENTION_POLICY_RESPONSE_VERSION,
            retention_ledgers: validation::DEFAULT_EVIDENCE_RETENTION_LEDGERS,
            minimum_retention_ledgers: 1,
            maximum_retention_ledgers: validation::MAX_EVIDENCE_RETENTION_LEDGERS,
            updated_at_ledger: 0,
        })
    }

    fn settlement_retention_policy(env: &Env) -> EvidenceRetentionPolicy {
        storage::read_settlement_retention_policy(env).unwrap_or(EvidenceRetentionPolicy {
            response_version: EVIDENCE_RETENTION_POLICY_RESPONSE_VERSION,
            retention_ledgers: validation::DEFAULT_EVIDENCE_RETENTION_LEDGERS,
            minimum_retention_ledgers: 1,
            maximum_retention_ledgers: validation::MAX_EVIDENCE_RETENTION_LEDGERS,
            updated_at_ledger: 0,
        })
    }

    fn retention_expiry(finalized_ledger: u32, retention_ledgers: u32) -> u32 {
        finalized_ledger.saturating_add(retention_ledgers)
    }

    pub fn set_max_usage_receipt_size(env: Env, max_size_bytes: u32) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        validation::validate_usage_receipt_size_policy(max_size_bytes)?;
        let previous_max_size_bytes = usage_receipt_size_policy(&env).max_size_bytes;
        let policy = UsageReceiptSizePolicy {
            response_version: USAGE_RECEIPT_SIZE_POLICY_RESPONSE_VERSION,
            max_size_bytes,
            min_size_bytes: validation::MIN_USAGE_RECEIPT_SIZE_BYTES,
            max_allowed_size_bytes: validation::MAX_USAGE_RECEIPT_SIZE_BYTES,
            updated_at_ledger: env.ledger().sequence(),
        };
        storage::write_usage_receipt_size_policy(&env, &policy);
        storage::extend_instance_ttl(&env);
        events::publish_usage_receipt_size_updated(
            &env,
            &admin,
            previous_max_size_bytes,
            max_size_bytes,
        );
        Ok(())
    }

    pub fn get_max_usage_receipt_size(env: Env) -> u32 {
        usage_receipt_size_policy(&env).max_size_bytes
    }

    pub fn get_usage_receipt_size_policy(env: Env) -> UsageReceiptSizePolicy {
        usage_receipt_size_policy(&env)
    }

    pub fn register_usage_receipt_schema_version(
        env: Env,
        schema_version: u32,
        status: UsageReceiptSchemaStatus,
    ) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        if schema_version == 0 {
            return Err(ContractError::InvalidUsageReceipt);
        }
        let mut registry = usage_receipt_schema_registry(&env);
        if let Some(index) = (0..registry.len()).find(|index| {
            registry.get(*index).map(|entry| entry.schema_version) == Some(schema_version)
        }) {
            registry.set(
                index,
                UsageReceiptSchemaEntry {
                    schema_version,
                    status,
                },
            );
        } else {
            if registry.len() >= MAX_USAGE_RECEIPT_SCHEMA_VERSIONS {
                return Err(ContractError::InvalidRetentionPolicy);
            }
            registry.push_back(UsageReceiptSchemaEntry {
                schema_version,
                status,
            });
        }
        storage::write_usage_receipt_schema_registry(&env, &registry);
        storage::extend_instance_ttl(&env);
        events::publish_usage_receipt_schema_registered(&env, schema_version, status, &admin);
        Ok(())
    }

    pub fn get_usage_receipt_schema_registry(env: Env) -> Vec<UsageReceiptSchemaEntry> {
        usage_receipt_schema_registry(&env)
    }

    pub fn get_usage_receipt_schema_versions(env: Env) -> Vec<u32> {
        let mut versions = Vec::new(&env);
        for entry in usage_receipt_schema_registry(&env).iter() {
            if matches!(entry.status, UsageReceiptSchemaStatus::Supported) {
                versions.push_back(entry.schema_version);
            }
        }
        versions
    }

    pub fn is_usage_receipt_schema_version_supported(env: Env, schema_version: u32) -> bool {
        usage_receipt_schema_registry(&env).iter().any(|entry| {
            entry.schema_version == schema_version
                && matches!(entry.status, UsageReceiptSchemaStatus::Supported)
        })
    }

    fn validate_usage_receipt_schema_version(
        env: &Env,
        schema_version: u32,
    ) -> Result<(), ContractError> {
        let supported = usage_receipt_schema_registry(env).iter().any(|entry| {
            entry.schema_version == schema_version
                && matches!(entry.status, UsageReceiptSchemaStatus::Supported)
        });
        if supported {
            Ok(())
        } else {
            Err(ContractError::UsageReceiptSchemaNotSupported)
        }
    }

    pub fn get_cancellation_evidence_retention_policy(env: Env) -> EvidenceRetentionPolicy {
        cancellation_retention_policy(&env)
    }

    pub fn set_cancellation_evidence_retention_policy(
        env: Env,
        retention_ledgers: u32,
    ) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        validation::validate_evidence_retention_policy(retention_ledgers)?;
        let previous_retention_ledgers = cancellation_retention_policy(&env).retention_ledgers;
        let policy = EvidenceRetentionPolicy {
            response_version: EVIDENCE_RETENTION_POLICY_RESPONSE_VERSION,
            retention_ledgers,
            minimum_retention_ledgers: 1,
            maximum_retention_ledgers: validation::MAX_EVIDENCE_RETENTION_LEDGERS,
            updated_at_ledger: env.ledger().sequence(),
        };
        storage::write_cancellation_retention_policy(&env, &policy);
        storage::extend_instance_ttl(&env);
        events::publish_cancellation_retention_policy_updated(
            &env,
            &admin,
            previous_retention_ledgers,
            retention_ledgers,
        );
        Ok(())
    }

    pub fn get_cancellation_evidence_retention_ledgers(env: Env) -> u32 {
        cancellation_retention_policy(&env).retention_ledgers
    }

    pub fn set_cancellation_evidence_retention_ledgers(
        env: Env,
        retention_ledgers: u32,
    ) -> Result<(), ContractError> {
        Self::set_cancellation_evidence_retention_policy(env, retention_ledgers)
    }

    pub fn get_cancellation_evidence(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<CancellationEvidence, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        if session.status != SessionStatus::Cancelled {
            return Err(ContractError::InvalidStateTransition);
        }
        let finalized_ledger = session
            .finalized_ledger
            .ok_or(ContractError::InvalidStateTransition)?;
        let policy = cancellation_retention_policy(&env);
        let retention_expires_at_ledger =
            Self::retention_expiry(finalized_ledger, policy.retention_ledgers);
        if env.ledger().sequence() >= retention_expires_at_ledger {
            return Err(ContractError::EvidenceRetentionExpired);
        }
        let digest = ids::terminal_evidence_digest(
            &env,
            &session.id,
            &session.status,
            finalized_ledger,
            &session.usage_hash,
        );
        Ok(CancellationEvidence {
            session_id,
            status: session.status,
            finalized_ledger,
            usage_hash: session.usage_hash,
            digest,
            retention_expires_at_ledger,
            evidence_version: TERMINAL_EVIDENCE_VERSION,
        })
    }

    pub fn get_settlement_evidence_retention_policy(env: Env) -> EvidenceRetentionPolicy {
        settlement_retention_policy(&env)
    }

    pub fn set_settlement_evidence_retention_policy(
        env: Env,
        retention_ledgers: u32,
    ) -> Result<(), ContractError> {
        let admin = require_admin(&env)?;
        validation::validate_evidence_retention_policy(retention_ledgers)?;
        let previous_retention_ledgers = settlement_retention_policy(&env).retention_ledgers;
        let policy = EvidenceRetentionPolicy {
            response_version: EVIDENCE_RETENTION_POLICY_RESPONSE_VERSION,
            retention_ledgers,
            minimum_retention_ledgers: 1,
            maximum_retention_ledgers: validation::MAX_EVIDENCE_RETENTION_LEDGERS,
            updated_at_ledger: env.ledger().sequence(),
        };
        storage::write_settlement_retention_policy(&env, &policy);
        storage::extend_instance_ttl(&env);
        events::publish_settlement_retention_policy_updated(
            &env,
            &admin,
            previous_retention_ledgers,
            retention_ledgers,
        );
        Ok(())
    }

    pub fn get_settlement_evidence_retention_ledgers(env: Env) -> u32 {
        settlement_retention_policy(&env).retention_ledgers
    }

    pub fn set_settlement_evidence_retention_ledgers(
        env: Env,
        retention_ledgers: u32,
    ) -> Result<(), ContractError> {
        Self::set_settlement_evidence_retention_policy(env, retention_ledgers)
    }

    pub fn get_settlement_evidence(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<SettlementEvidence, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        if session.status != SessionStatus::Settled {
            return Err(ContractError::InvalidStateTransition);
        }
        let usage_hash = session
            .usage_hash
            .as_ref()
            .ok_or(ContractError::InvalidUsageHash)?;
        let finalized_ledger = session
            .finalized_ledger
            .ok_or(ContractError::InvalidStateTransition)?;
        let policy = settlement_retention_policy(&env);
        let retention_expires_at_ledger =
            Self::retention_expiry(finalized_ledger, policy.retention_ledgers);
        if env.ledger().sequence() >= retention_expires_at_ledger {
            return Err(ContractError::EvidenceRetentionExpired);
        }
        let digest = ids::terminal_evidence_digest(
            &env,
            &session.id,
            &session.status,
            finalized_ledger,
            &session.usage_hash,
        );
        Ok(SettlementEvidence {
            session_id,
            status: session.status,
            finalized_ledger,
            usage_hash: usage_hash.clone(),
            digest,
            retention_expires_at_ledger,
            evidence_version: TERMINAL_EVIDENCE_VERSION,
        })
    }

    pub fn get_usage_receipt_evidence(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<UsageReceiptEvidence, ContractError> {
        let record = storage::read_usage_receipt_record(&env, &session_id)
            .ok_or(ContractError::UsageReceiptNotFound)?;
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        if session.status != SessionStatus::Settled {
            return Err(ContractError::InvalidStateTransition);
        }
        let usage_hash = session.usage_hash.ok_or(ContractError::InvalidUsageHash)?;
        Ok(UsageReceiptEvidence {
            session_id,
            schema_version: record.schema_version,
            size_bytes: record.size_bytes,
            receipt_digest: record.receipt_digest,
            usage_hash,
            finalized_ledger: record.finalized_ledger,
            evidence_version: USAGE_RECEIPT_EVIDENCE_VERSION,
        })
    }

    pub fn check_commitment_collision(
        env: Env,
        buyer: Address,
        seller: Address,
        asset: Address,
        max_amount: i128,
        expires_at_ledger: u32,
        resource_hash: BytesN<32>,
        idempotency_key: BytesN<32>,
    ) -> Result<bool, ContractError> {
        let Some(existing_id) = storage::read_idempotency_key(&env, &buyer, &idempotency_key) else {
            return Ok(false);
        };
        let session =
            storage::read_session(&env, &existing_id).ok_or(ContractError::SessionNotFound)?;
        if session.seller != seller
            || session.asset != asset
            || session.max_amount != max_amount
            || session.expires_at_ledger != expires_at_ledger
            || session.resource_hash != resource_hash
        {
            return Err(ContractError::IdempotencyConflict);
        }
        Ok(true)
    }

    pub fn get_session_status(
        env: Env,
        session_id: BytesN<32>,
    ) -> Result<SessionStatusResponse, ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;
        Ok(SessionStatusResponse {
            exists: true,
            status: session.status,
            expires_at_ledger: session.expires_at_ledger,
        })
    }

    pub fn extend_session_expiry(
        env: Env,
        session_id: BytesN<32>,
        new_expires_at_ledger: u32,
    ) -> Result<(), ContractError> {
        let mut session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match &session.status {
            SessionStatus::Open => {}
            SessionStatus::Settled => return Err(ContractError::SessionAlreadySettled),
            SessionStatus::Cancelled => return Err(ContractError::SessionCancelled),
            SessionStatus::Expired => return Err(ContractError::SessionExpired),
            SessionStatus::Rejected => return Err(ContractError::SessionRejected),
        }

        validation::validate_expiry_extension(&env, &session, new_expires_at_ledger)?;

        session.buyer.require_auth();
        session.seller.require_auth();

        let previous_expires_at_ledger = session.expires_at_ledger;
        session.expires_at_ledger = new_expires_at_ledger;
        storage::write_session(&env, &session)?;

        let event_sequence = storage::take_next_session_event_sequence(&env, &session_id)?;
        events::publish_session_expiry_extended(
            &env,
            &session_id,
            &session.buyer,
            &session.seller,
            previous_expires_at_ledger,
            new_expires_at_ledger,
            event_sequence,
        );

        Ok(())
    }

    pub fn get_escrow_liability(env: Env, asset: Address) -> Result<i128, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        if !storage::is_supported_asset(&env, &asset) {
            return Err(ContractError::UnsupportedAsset);
        }
        Ok(storage::read_liability(&env, &asset))
    }

    /// Read-only, authorization-free solvency view for an active or
    /// deprecated asset. It never writes state or extends TTLs.
    pub fn get_asset_solvency(
        env: Env,
        asset: Address,
    ) -> Result<AssetSolvencySnapshot, ContractError> {
        if !storage::has_admin(&env) {
            return Err(ContractError::NotInitialized);
        }
        let asset_status =
            storage::read_asset_status(&env, &asset).ok_or(ContractError::UnsupportedAsset)?;
        let liability = storage::read_liability(&env, &asset);
        let token_balance = token::Client::new(&env, &asset)
            .try_balance(&env.current_contract_address())
            .ok()
            .and_then(|balance| balance.ok());
        let (surplus, deficit, status) = solvency_of(token_balance, liability);
        Ok(AssetSolvencySnapshot {
            response_version: SOLVENCY_RESPONSE_VERSION,
            asset,
            asset_status,
            token_balance,
            liability,
            surplus,
            deficit,
            status,
        })
    }

    pub fn extend_ttl(env: Env, session_id: BytesN<32>) -> Result<(), ContractError> {
        let session =
            storage::read_session(&env, &session_id).ok_or(ContractError::SessionNotFound)?;

        match session.status {
            SessionStatus::Open => {
                storage::extend_session_and_liability_ttl(&env, &session);
                Ok(())
            }
            SessionStatus::Settled
            | SessionStatus::Cancelled
            | SessionStatus::Expired
            | SessionStatus::Rejected => Err(ContractError::TtlExtensionFailed),
        }
    }
}

fn batch_result(
    session_id: BytesN<32>,
    status: BatchRecoveryStatus,
    refunded_amount: i128,
) -> BatchRecoveryResult {
    BatchRecoveryResult {
        session_id,
        status,
        refunded_amount,
    }
}

fn recover_open_session(env: &Env, session: &mut Session) -> Result<(), ContractError> {
    let refunded_amount = session.escrowed_amount;
    let asset = token::Client::new(env, &session.asset);
    let contract = env.current_contract_address();
    if refunded_amount != session.max_amount
        || asset.balance(&contract) < storage::read_liability(env, &session.asset)
    {
        return Err(ContractError::EscrowUnderfunded);
    }
    let buyer_exposure = storage::checked_buyer_exposure_decrease(
        env,
        &session.buyer,
        &session.asset,
        refunded_amount,
    )?;
    let contract_balance_before = asset.balance(&contract);
    let buyer_balance_before = asset.balance(&session.buyer);
    storage::decrease_liability(env, &session.asset, refunded_amount)?;
    storage::decrease_seller_exposure(env, &session.seller, &session.asset, refunded_amount)?;
    storage::decrement_buyer_open_sessions(env, &session.buyer)?;
    storage::decrement_seller_open_sessions(env, &session.seller)?;
    storage::write_buyer_exposure(env, &session.buyer, &session.asset, buyer_exposure);
    asset.transfer(&contract, &session.buyer, &refunded_amount);
    verify_debit(
        contract_balance_before,
        asset.balance(&contract),
        refunded_amount,
    )?;
    verify_credit(
        buyer_balance_before,
        asset.balance(&session.buyer),
        refunded_amount,
    )?;
    session.escrowed_amount = 0;
    session.status = SessionStatus::Expired;
    session.finalized_ledger = Some(env.ledger().sequence());
    storage::write_session(env, session)?;
    let event_sequence = storage::take_next_session_event_sequence(env, &session.id)?;
    events::publish_session_recovered(env, session, refunded_amount, event_sequence);
    Ok(())
}

/// Classifies a balance against a liability with checked arithmetic. A
/// missing, negative, or unrepresentable balance is `BalanceUnavailable`, and
/// a shortfall is never reported as surplus.
fn solvency_of(token_balance: Option<i128>, liability: i128) -> (i128, i128, SolvencyStatus) {
    let Some(balance) = token_balance.filter(|balance| *balance >= 0) else {
        return (0, 0, SolvencyStatus::BalanceUnavailable);
    };
    if liability < 0 {
        return (0, 0, SolvencyStatus::BalanceUnavailable);
    }
    match balance.checked_sub(liability) {
        Some(0) => (0, 0, SolvencyStatus::Collateralized),
        Some(surplus) if surplus > 0 => (surplus, 0, SolvencyStatus::Surplus),
        Some(shortfall) => match shortfall.checked_neg() {
            Some(deficit) => (0, deficit, SolvencyStatus::Underfunded),
            None => (0, 0, SolvencyStatus::BalanceUnavailable),
        },
        None => (0, 0, SolvencyStatus::BalanceUnavailable),
    }
}

fn verify_debit(before: i128, after: i128, amount: i128) -> Result<(), ContractError> {
    if before.checked_sub(amount) != Some(after) {
        return Err(ContractError::TokenInvariantViolation);
    }
    Ok(())
}

fn verify_credit(before: i128, after: i128, amount: i128) -> Result<(), ContractError> {
    if before.checked_add(amount) != Some(after) {
        return Err(ContractError::TokenInvariantViolation);
    }
    Ok(())
}

fn require_admin(env: &Env) -> Result<Address, ContractError> {
    let admin = storage::read_admin(env).ok_or(ContractError::NotInitialized)?;
    admin.require_auth();
    Ok(admin)
}

#[cfg(test)]
pub(crate) fn test_idempotency_key(env: &Env) -> BytesN<32> {
    static IDEM_COUNTER: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
    let n = IDEM_COUNTER.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(&n.to_be_bytes());
    BytesN::from_array(env, &bytes)
}

#[cfg(test)]
mod encoding_vectors_test;
#[cfg(test)]
mod exposure_test;
#[cfg(test)]
mod receipt_test;
#[cfg(test)]
mod test;
