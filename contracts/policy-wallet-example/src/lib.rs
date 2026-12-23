#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![no_std]

use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, xdr::ToXdr, Address, Bytes,
    BytesN, Env, Vec,
};

#[cfg(test)]
use soroban_sdk::testutils::storage::Instance as _;

pub const LEDGERS_PER_DAY: u32 = 17_280;
pub const MAX_ALLOWED_SELLERS: u32 = 16;
pub const MAX_ALLOWED_ASSETS: u32 = 16;
pub const MAX_ALLOWED_RESOURCE_HASHES: u32 = 16;
pub const MAX_ALLOWED_CALL_TARGETS: u32 = 16;
pub const MAX_STORED_AGENT_POLICIES: u32 = 32;
pub const MAX_POLICY_PAGE_SIZE: u32 = 10;

pub const POLICY_CONFIGURATION_DOMAIN: &[u8] = b"lumenbazaar/policy-configuration";
pub const POLICY_CONFIGURATION_VERSION: u32 = 1;
pub const AUTHORIZATION_NONCE_TTL_LEDGERS: u32 = 17_280 * 30; // 30 days retention

// TTL management constants for instance storage keys
pub const DEFAULT_TTL_THRESHOLD: u32 = 100_000;
pub const TTL_EXTENSION_AMOUNT: u32 = 1_000_000;

// Owner recovery: a guardian can start a time-delayed handover that the current
// owner can cancel at any point before it completes.
pub const MIN_RECOVERY_DELAY_LEDGERS: u32 = LEDGERS_PER_DAY;
pub const MAX_RECOVERY_DELAY_LEDGERS: u32 = LEDGERS_PER_DAY * 30;
pub const RECOVERY_EXECUTION_WINDOW_LEDGERS: u32 = LEDGERS_PER_DAY * 7;

// Authorization footprint budget: one payment writes at most four daily counter
// entries (authorization count, total spend, seller spend, resource spend). The
// per-agent daily budget bounds how many distinct entries those counters create.
pub const ENTRIES_PER_FIRST_PAYMENT: u32 = 4;
pub const MIN_FOOTPRINT_BUDGET: u32 = ENTRIES_PER_FIRST_PAYMENT;
/// 2 shared counters + one entry per distinct seller and resource hash, at their maximum lengths.
pub const MAX_FOOTPRINT_BUDGET: u32 = 2 + MAX_ALLOWED_SELLERS + MAX_ALLOWED_RESOURCE_HASHES;
pub const DEFAULT_FOOTPRINT_BUDGET: u32 = MAX_FOOTPRINT_BUDGET;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Config,
    Policy(Address),
    DailySpend(Address, u32),
    DailySellerSpend(Address, Address, u32),
    DailyAssetSpend(Address, Address, u32),
    DailyResourceSpend(Address, BytesN<32>, u32),
    DailyAuthCount(Address, u32),
    /// Ledger at which the owner revoked the agent's policy.
    RevokedPolicy(Address),
    AgentPolicyIndex(Address),
    OwnerRotation,
    AuthorizationNonce(Address, BytesN<32>),
    /// Owner-managed cross-contract call targets an agent may invoke through the wallet.
    CallAllowlist(Address),
    RecoveryGuardian,
    OwnerRecovery,
    /// Number of emergency revoke-all operations performed so far.
    EmergencyEpoch,
    /// Emergency epoch in which the agent's policy was granted (absent means 0).
    PolicyEpoch(Address),
    FootprintBudget,
    /// Distinct daily counter entries created for the agent on a ledger day.
    DailyFootprint(Address, u32),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PolicyDenialReason {
    None,
    PolicyNotFound,
    PolicyRevoked,
    PolicyNotActive,
    PolicyExpired,
    InvalidAmount,
    AmountExceedsPaymentCap,
    SellerNotAllowed,
    AssetNotAllowed,
    ResourceHashNotAllowed,
    AuthorizationLimitExceeded,
    AmountExceedsDailyCap,
    EmergencyRevoked,
    FootprintBudgetExceeded,
    CallTargetNotAllowed,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoveryConfig {
    pub guardian: Address,
    pub delay_ledgers: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerRecoveryRequest {
    pub new_owner: Address,
    pub guardian: Address,
    pub initiated_at_ledger: u32,
    pub executable_at_ledger: u32,
    pub expires_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyPreviewResult {
    pub allowed: bool,
    pub denial_reason: PolicyDenialReason,
    pub configuration_version: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyLimits {
    pub configuration_version: u32,
    pub max_allowed_assets: u32,
    pub max_allowed_resource_hashes: u32,
    pub allowed_asset_count: u32,
    pub allowed_resource_hash_count: u32,
}

/// Read-only, versioned report of what would happen if `agent`'s policy were
/// migrated to `policy`. Requires owner authorization, performs no state
/// writes, does not touch spend counters or TTLs, and is safe to repeat and
/// replay across restarts and expiry.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyMigrationRehearsal {
    pub agent: Address,
    pub allowed: bool,
    pub denial_reason: PolicyDenialReason,
    pub current_revision: u32,
    pub proposed_revision: u32,
    pub valid_from_ledger: u32,
    pub valid_until_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SellerSpendingLimit {
    pub seller: Address,
    pub max_amount_per_payment: i128,
    pub max_amount_per_day: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetSpendingLimit {
    pub asset: Address,
    pub max_amount_per_payment: i128,
    pub max_amount_per_day: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceSpendingLimit {
    pub resource_hash: BytesN<32>,
    pub max_amount_per_payment: i128,
    pub max_amount_per_day: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerRotation {
    pub pending_owner: Address,
    pub expires_at_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WalletConfig {
    pub owner: Address,
    pub upto_session_contract: Address,
    pub initialized_at_ledger: u32,
    pub example_only: bool,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum PolicyStatus {
    Pending,
    Active,
    Expired,
    Revoked,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyActiveWindowStatus {
    pub status: PolicyStatus,
    pub current_ledger: u32,
    pub valid_from_ledger: u32,
    pub valid_until_ledger: u32,
    pub next_boundary_ledger: Option<u32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecisionReceipt {
    pub configuration_version: u32,
    pub denial_reason: PolicyDenialReason,
    pub policy_revision: u32,
    pub agent: Address,
    pub seller: Address,
    pub asset: Address,
    pub amount: i128,
    pub resource_hash: BytesN<32>,
    pub ledger_day: u32,
    pub new_daily_spend: i128,
    pub new_seller_spend: i128,
    pub new_resource_spend: i128,
    pub new_auth_count: u32,
}

#[contractevent]
pub struct PolicyDecisionCommitted {
    #[topic]
    pub agent: Address,
    #[topic]
    pub seller: Address,
    pub decision_digest: BytesN<32>,
    pub amount: i128,
    pub ledger_day: u32,
    pub configuration_version: u32,
    pub denial_reason: PolicyDenialReason,
}

#[cfg(test)]
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StorageTtlHealth {
    pub instance_ttl: u32,
    pub config_ttl: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpendingPolicy {
    pub agent: Address,
    pub max_amount_per_payment: i128,
    pub max_amount_per_day: i128,
    pub max_authorizations_per_day: u32,
    pub valid_from_ledger: u32,
    pub valid_until_ledger: u32,
    pub allowed_sellers: Vec<Address>,
    pub max_allowed_sellers_count: u32,
    pub allowed_assets: Vec<Address>,
    pub allowed_resource_hashes: Vec<BytesN<32>>,
    pub seller_limits: Vec<SellerSpendingLimit>,
    pub asset_limits: Vec<AssetSpendingLimit>,
    pub resource_limits: Vec<ResourceSpendingLimit>,
    pub revision: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicyPage {
    pub policy_ids: Vec<BytesN<32>>,
    pub next_cursor: Option<u32>,
    pub total_count: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SellerAllowlistPage {
    pub sellers: Vec<Address>,
    pub next_cursor: Option<u32>,
    pub total_count: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthorizationRecord {
    pub request_hash: BytesN<32>,
    pub authorized_at_ledger: u32,
    pub amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaymentAuthorizationOutcome {
    pub replayed: bool,
    pub authorized_at_ledger: u32,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PolicyWalletError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    InvalidPolicy = 3,
    PolicyNotFound = 4,
    PolicyExpired = 5,
    InvalidAmount = 6,
    AmountExceedsPaymentCap = 7,
    AmountExceedsDailyCap = 8,
    SellerNotAllowed = 9,
    AssetNotAllowed = 10,
    ResourceHashNotAllowed = 11,
    PolicyNotActive = 12,
    AuthorizationLimitExceeded = 13,
    PolicyRevoked = 14,
    InvalidOwner = 15,
    InvalidOwnerRotationExpiry = 16,
    OwnerRotationPending = 17,
    OwnerRotationNotFound = 18,
    OwnerRotationExpired = 19,
    StaleRevision = 20,
    RevisionOverflow = 21,
    ReplayConflict = 22,
    InvalidPageLimit = 23,
    PolicyIndexFull = 24,
    InvalidCursor = 25,
    InvalidRecoveryGuardian = 26,
    InvalidRecoveryDelay = 27,
    RecoveryGuardianNotSet = 28,
    RecoveryPending = 29,
    RecoveryNotFound = 30,
    RecoveryNotReady = 31,
    RecoveryExpired = 32,
    EmergencyRevoked = 33,
    InvalidFootprintBudget = 34,
    FootprintBudgetExceeded = 35,
    CallTargetNotAllowed = 36,
    InvalidCallAllowlist = 37,
}

/// Emitted when the owner configures or clears the recovery guardian.
#[contractevent]
pub struct RecoveryGuardianUpdated {
    #[topic]
    pub owner: Address,
    pub guardian: Option<Address>,
    pub delay_ledgers: u32,
}

#[contractevent]
pub struct OwnerRecoveryInitiated {
    #[topic]
    pub guardian: Address,
    #[topic]
    pub new_owner: Address,
    pub executable_at_ledger: u32,
    pub expires_at_ledger: u32,
}

#[contractevent]
pub struct OwnerRecoveryCancelled {
    #[topic]
    pub owner: Address,
    pub new_owner: Address,
}

#[contractevent]
pub struct OwnerRecovered {
    #[topic]
    pub old_owner: Address,
    #[topic]
    pub new_owner: Address,
    pub emergency_epoch: u32,
}

/// Emitted when the owner invalidates every agent policy in one operation.
#[contractevent]
pub struct EmergencyRevokeAll {
    #[topic]
    pub owner: Address,
    pub epoch: u32,
    pub revoked_at_ledger: u32,
}

#[contractevent]
pub struct FootprintBudgetUpdated {
    #[topic]
    pub owner: Address,
    pub max_entries: u32,
}

/// Emitted once when the owner revokes an agent's policy.
#[contractevent]
pub struct AgentPolicyRevoked {
    #[topic]
    pub agent: Address,
    pub owner: Address,
    pub revoked_at_ledger: u32,
}

/// Emitted each time an agent's cross-contract call target passes the
/// wallet's allowlist check via `authorize_call`.
#[contractevent]
pub struct CrossContractCallAuthorized {
    #[topic]
    pub agent: Address,
    #[topic]
    pub target: Address,
    pub authorized_at_ledger: u32,
}

#[contract]
pub struct PolicyWalletExampleContract;

#[contractimpl]
impl PolicyWalletExampleContract {
    pub fn initialize(
        env: Env,
        owner: Address,
        upto_session_contract: Address,
    ) -> Result<(), PolicyWalletError> {
        if env.storage().instance().has(&DataKey::Config) {
            return Err(PolicyWalletError::AlreadyInitialized);
        }

        owner.require_auth();

        let config = WalletConfig {
            owner,
            upto_session_contract,
            initialized_at_ledger: env.ledger().sequence(),
            example_only: true,
        };
        env.storage().instance().set(&DataKey::Config, &config);
        env.storage()
            .instance()
            .extend_ttl(DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);

        Ok(())
    }

    pub fn get_config(env: Env) -> Result<WalletConfig, PolicyWalletError> {
        read_config(&env)
    }

    pub fn require_owner(env: Env) -> Result<(), PolicyWalletError> {
        require_owner_auth(&env)?;
        Ok(())
    }

    pub fn set_policy(
        env: Env,
        mut policy: SpendingPolicy,
        expected_revision: u32,
    ) -> Result<(), PolicyWalletError> {
        require_owner_auth(&env)?;
        validate_policy(&env, &policy)?;

        let agent = policy.agent.clone();
        let current_revision = env
            .storage()
            .instance()
            .get::<_, SpendingPolicy>(&DataKey::Policy(agent.clone()))
            .filter(|_| policy_epoch(&env, &agent) == read_emergency_epoch(&env))
            .map(|existing| existing.revision)
            .unwrap_or(0);

        if current_revision != expected_revision {
            return Err(PolicyWalletError::StaleRevision);
        }

        let next_revision = current_revision
            .checked_add(1)
            .ok_or(PolicyWalletError::RevisionOverflow)?;

        policy.revision = next_revision;

        let policy_id =
            compute_policy_configuration_digest(&env, &read_config(&env)?.owner, &policy);
        update_agent_policy_index_on_upsert(&env, &agent, &policy_id)?;

        // Setting a policy is an explicit re-grant and clears a revocation.
        env.storage()
            .instance()
            .remove(&DataKey::RevokedPolicy(agent.clone()));
        let epoch = read_emergency_epoch(&env);
        if epoch == 0 {
            env.storage()
                .instance()
                .remove(&DataKey::PolicyEpoch(agent.clone()));
        } else {
            env.storage()
                .instance()
                .set(&DataKey::PolicyEpoch(agent.clone()), &epoch);
        }
        env.storage()
            .instance()
            .set(&DataKey::Policy(agent), &policy);
        env.storage()
            .instance()
            .extend_ttl(DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);

        Ok(())
    }

    /// Owner-only: invalidates every agent policy in constant time by advancing
    /// the emergency epoch. Policies granted before the call fail closed with
    /// `EmergencyRevoked` (including nonce replays) until the owner grants them
    /// again with `set_policy`, which then starts from revision 0 like a grant
    /// after `revoke_policy`. Daily counters are left untouched, and repeated
    /// calls keep advancing the epoch.
    pub fn emergency_revoke_all(env: Env) -> Result<u32, PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        let epoch = bump_emergency_epoch(&env)?;
        extend_instance_ttl(&env);
        EmergencyRevokeAll {
            owner,
            epoch,
            revoked_at_ledger: env.ledger().sequence(),
        }
        .publish(&env);
        Ok(epoch)
    }

    /// Number of emergency revoke-all operations performed so far.
    pub fn get_emergency_epoch(env: Env) -> u32 {
        read_emergency_epoch(&env)
    }

    /// Owner-only: configures the guardian that may start a delayed owner
    /// recovery. The guardian must differ from the owner and the delay must be
    /// within `MIN_RECOVERY_DELAY_LEDGERS..=MAX_RECOVERY_DELAY_LEDGERS`. It
    /// cannot be changed while a recovery is pending.
    pub fn set_recovery_guardian(
        env: Env,
        guardian: Address,
        delay_ledgers: u32,
    ) -> Result<(), PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        if guardian == owner {
            return Err(PolicyWalletError::InvalidRecoveryGuardian);
        }
        if !(MIN_RECOVERY_DELAY_LEDGERS..=MAX_RECOVERY_DELAY_LEDGERS).contains(&delay_ledgers) {
            return Err(PolicyWalletError::InvalidRecoveryDelay);
        }
        if live_recovery(&env).is_some() {
            return Err(PolicyWalletError::RecoveryPending);
        }
        env.storage().instance().set(
            &DataKey::RecoveryGuardian,
            &RecoveryConfig {
                guardian: guardian.clone(),
                delay_ledgers,
            },
        );
        extend_instance_ttl(&env);
        RecoveryGuardianUpdated {
            owner,
            guardian: Some(guardian),
            delay_ledgers,
        }
        .publish(&env);
        Ok(())
    }

    /// Owner-only: removes the recovery guardian. Fails while a recovery is pending.
    pub fn clear_recovery_guardian(env: Env) -> Result<(), PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        if !env.storage().instance().has(&DataKey::RecoveryGuardian) {
            return Err(PolicyWalletError::RecoveryGuardianNotSet);
        }
        if live_recovery(&env).is_some() {
            return Err(PolicyWalletError::RecoveryPending);
        }
        env.storage().instance().remove(&DataKey::RecoveryGuardian);
        env.storage().instance().remove(&DataKey::OwnerRecovery);
        RecoveryGuardianUpdated {
            owner,
            guardian: None,
            delay_ledgers: 0,
        }
        .publish(&env);
        Ok(())
    }

    pub fn get_recovery_guardian(env: Env) -> Option<RecoveryConfig> {
        env.storage().instance().get(&DataKey::RecoveryGuardian)
    }

    /// Guardian-only: starts a recovery that hands ownership to `new_owner` after
    /// the configured delay. The request stays executable for
    /// `RECOVERY_EXECUTION_WINDOW_LEDGERS`; an expired request can be replaced.
    pub fn initiate_owner_recovery(
        env: Env,
        new_owner: Address,
    ) -> Result<OwnerRecoveryRequest, PolicyWalletError> {
        let config = read_config(&env)?;
        let recovery_config: RecoveryConfig = env
            .storage()
            .instance()
            .get(&DataKey::RecoveryGuardian)
            .ok_or(PolicyWalletError::RecoveryGuardianNotSet)?;
        recovery_config.guardian.require_auth();
        if new_owner == config.owner {
            return Err(PolicyWalletError::InvalidOwner);
        }
        if live_recovery(&env).is_some() {
            return Err(PolicyWalletError::RecoveryPending);
        }
        let now = env.ledger().sequence();
        let executable_at_ledger = now
            .checked_add(recovery_config.delay_ledgers)
            .ok_or(PolicyWalletError::InvalidRecoveryDelay)?;
        let expires_at_ledger = executable_at_ledger
            .checked_add(RECOVERY_EXECUTION_WINDOW_LEDGERS)
            .ok_or(PolicyWalletError::InvalidRecoveryDelay)?;
        let request = OwnerRecoveryRequest {
            new_owner: new_owner.clone(),
            guardian: recovery_config.guardian.clone(),
            initiated_at_ledger: now,
            executable_at_ledger,
            expires_at_ledger,
        };
        env.storage()
            .instance()
            .set(&DataKey::OwnerRecovery, &request);
        extend_instance_ttl(&env);
        OwnerRecoveryInitiated {
            guardian: recovery_config.guardian,
            new_owner,
            executable_at_ledger,
            expires_at_ledger,
        }
        .publish(&env);
        Ok(request)
    }

    /// Owner-only: cancels a pending (or stale) recovery request.
    pub fn cancel_owner_recovery(env: Env) -> Result<(), PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        let request: OwnerRecoveryRequest = env
            .storage()
            .instance()
            .get(&DataKey::OwnerRecovery)
            .ok_or(PolicyWalletError::RecoveryNotFound)?;
        env.storage().instance().remove(&DataKey::OwnerRecovery);
        OwnerRecoveryCancelled {
            owner,
            new_owner: request.new_owner,
        }
        .publish(&env);
        Ok(())
    }

    /// New-owner-only: completes a recovery once its delay has elapsed and before
    /// it expires. Ownership moves to the new owner, any pending owner rotation
    /// and the recovery guardian are cleared, and every existing agent policy is
    /// invalidated through the emergency epoch because the previous owner key is
    /// presumed lost or compromised.
    pub fn complete_owner_recovery(env: Env) -> Result<Address, PolicyWalletError> {
        let mut config = read_config(&env)?;
        let request: OwnerRecoveryRequest = env
            .storage()
            .instance()
            .get(&DataKey::OwnerRecovery)
            .ok_or(PolicyWalletError::RecoveryNotFound)?;
        let now = env.ledger().sequence();
        if now < request.executable_at_ledger {
            return Err(PolicyWalletError::RecoveryNotReady);
        }
        if now >= request.expires_at_ledger {
            return Err(PolicyWalletError::RecoveryExpired);
        }
        request.new_owner.require_auth();

        let old_owner = config.owner.clone();
        let epoch = bump_emergency_epoch(&env)?;
        config.owner = request.new_owner.clone();
        env.storage().instance().set(&DataKey::Config, &config);
        env.storage().instance().remove(&DataKey::OwnerRotation);
        env.storage().instance().remove(&DataKey::OwnerRecovery);
        env.storage().instance().remove(&DataKey::RecoveryGuardian);
        extend_instance_ttl(&env);
        OwnerRecovered {
            old_owner,
            new_owner: request.new_owner.clone(),
            emergency_epoch: epoch,
        }
        .publish(&env);
        Ok(request.new_owner)
    }

    /// The recovery request, if one is stored and still inside its execution window.
    pub fn get_owner_recovery(env: Env) -> Option<OwnerRecoveryRequest> {
        live_recovery(&env)
    }

    /// Owner-only: sets the maximum number of distinct daily counter entries one
    /// agent may create per ledger day (`MIN_FOOTPRINT_BUDGET..=MAX_FOOTPRINT_BUDGET`).
    pub fn set_footprint_budget(env: Env, max_entries: u32) -> Result<(), PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        if !(MIN_FOOTPRINT_BUDGET..=MAX_FOOTPRINT_BUDGET).contains(&max_entries) {
            return Err(PolicyWalletError::InvalidFootprintBudget);
        }
        env.storage()
            .instance()
            .set(&DataKey::FootprintBudget, &max_entries);
        extend_instance_ttl(&env);
        FootprintBudgetUpdated { owner, max_entries }.publish(&env);
        Ok(())
    }

    pub fn get_footprint_budget(env: Env) -> u32 {
        read_footprint_budget(&env)
    }

    /// Distinct daily counter entries the agent has created on the current ledger day.
    pub fn daily_footprint(env: Env, agent: Address) -> u32 {
        read_daily_footprint(&env, &agent, current_ledger_day(&env))
    }

    /// Owner-only: removes the agent's policy so every later check and
    /// authorization fails with `PolicyRevoked`. Revoking an agent that never
    /// had a policy fails with `PolicyNotFound`; revoking twice fails with
    /// `PolicyRevoked`. Daily-spend records and other agents are untouched.
    pub fn revoke_policy(env: Env, agent: Address) -> Result<(), PolicyWalletError> {
        let owner = read_config(&env)?.owner;
        owner.require_auth();
        if env
            .storage()
            .instance()
            .has(&DataKey::RevokedPolicy(agent.clone()))
        {
            return Err(PolicyWalletError::PolicyRevoked);
        }
        let policy_key = DataKey::Policy(agent.clone());
        if !env.storage().instance().has(&policy_key) {
            return Err(PolicyWalletError::PolicyNotFound);
        }

        let revoked_at_ledger = env.ledger().sequence();
        env.storage().instance().remove(&policy_key);
        env.storage()
            .instance()
            .set(&DataKey::RevokedPolicy(agent.clone()), &revoked_at_ledger);
        update_agent_policy_index_on_revoke(&env, &agent);
        // A revoked agent must not keep any callable targets; a re-grant has
        // to configure the allowlist again (fail closed).
        env.storage()
            .instance()
            .remove(&DataKey::CallAllowlist(agent.clone()));
        AgentPolicyRevoked {
            agent,
            owner,
            revoked_at_ledger,
        }
        .publish(&env);
        Ok(())
    }

    /// Ledger at which the agent's policy was revoked, if it is revoked.
    pub fn get_policy_revocation(env: Env, agent: Address) -> Option<u32> {
        env.storage().instance().get(&DataKey::RevokedPolicy(agent))
    }

    pub fn create_policy(env: Env, policy: SpendingPolicy) -> Result<(), PolicyWalletError> {
        Self::set_policy(env, policy, 0)
    }

    pub fn get_policy(env: Env, agent: Address) -> Result<SpendingPolicy, PolicyWalletError> {
        read_policy(&env, &agent)
    }

    /// Queries the versioned, domain-separated cryptographic digest of an agent's active policy configuration.
    /// The digest binds policy owner, limits, validity windows, allowlists, and contract identity.
    pub fn get_policy_configuration_digest(
        env: Env,
        agent: Address,
    ) -> Result<BytesN<32>, PolicyWalletError> {
        let config = read_config(&env)?;
        let policy = read_policy(&env, &agent)?;
        Ok(compute_policy_configuration_digest(
            &env,
            &config.owner,
            &policy,
        ))
    }

    pub fn get_policy_revision(env: Env, agent: Address) -> Result<u32, PolicyWalletError> {
        Ok(read_policy(&env, &agent)?.revision)
    }

    /// Explicit version of the example policy configuration format. Every
    /// decision, digest, and receipt is bound to this value.
    pub fn get_configuration_version(_env: Env) -> u32 {
        POLICY_CONFIGURATION_VERSION
    }

    /// Observable allowlist-count limits and current usage for an agent's
    /// policy. These are the same bounds enforced by `set_policy`.
    pub fn get_policy_limits(env: Env, agent: Address) -> Result<PolicyLimits, PolicyWalletError> {
        let policy = read_policy(&env, &agent)?;
        Ok(PolicyLimits {
            configuration_version: POLICY_CONFIGURATION_VERSION,
            max_allowed_assets: MAX_ALLOWED_ASSETS,
            max_allowed_resource_hashes: MAX_ALLOWED_RESOURCE_HASHES,
            allowed_asset_count: policy.allowed_assets.len(),
            allowed_resource_hash_count: policy.allowed_resource_hashes.len(),
        })
    }

    /// Returns a paginated view of policy IDs assigned to a specific agent.
    /// Results are deterministically ordered and bounded by MAX_POLICY_PAGE_SIZE.
    pub fn get_agent_policies(
        env: Env,
        agent: Address,
        cursor: Option<u32>,
        limit: Option<u32>,
    ) -> Result<PolicyPage, PolicyWalletError> {
        let page_limit = match limit {
            Some(l) => {
                if l == 0 || l > MAX_POLICY_PAGE_SIZE {
                    return Err(PolicyWalletError::InvalidPageLimit);
                }
                l
            }
            None => MAX_POLICY_PAGE_SIZE,
        };

        let stored_ids: Vec<BytesN<32>> = env
            .storage()
            .instance()
            .get(&DataKey::AgentPolicyIndex(agent))
            .unwrap_or(Vec::new(&env));

        let total_count = stored_ids.len();
        let start = cursor.unwrap_or(0);

        let mut page_ids = Vec::new(&env);
        if start < total_count {
            let end = (start + page_limit).min(total_count);
            for i in start..end {
                if let Some(id) = stored_ids.get(i) {
                    page_ids.push_back(id);
                }
            }
            let next_cursor = if end < total_count { Some(end) } else { None };
            Ok(PolicyPage {
                policy_ids: page_ids,
                next_cursor,
                total_count,
            })
        } else {
            Ok(PolicyPage {
                policy_ids: page_ids,
                next_cursor: None,
                total_count,
            })
        }
    }

    /// Returns a paginated view of configured allowed sellers for an agent's policy.
    /// Results are deterministically ordered matching the configured allowlist
    /// and page size is bounded by MAX_POLICY_PAGE_SIZE. Oversized pages and invalid
    /// cursors (cursor > total_count) are rejected.
    pub fn get_allowed_sellers(
        env: Env,
        agent: Address,
        cursor: Option<u32>,
        limit: Option<u32>,
    ) -> Result<SellerAllowlistPage, PolicyWalletError> {
        let policy = read_policy(&env, &agent)?;

        let page_limit = match limit {
            Some(l) => {
                if l == 0 || l > MAX_POLICY_PAGE_SIZE {
                    return Err(PolicyWalletError::InvalidPageLimit);
                }
                l
            }
            None => MAX_POLICY_PAGE_SIZE,
        };

        let sellers = policy.allowed_sellers;
        let total_count = sellers.len();

        let start = match cursor {
            Some(c) => {
                if c > total_count {
                    return Err(PolicyWalletError::InvalidCursor);
                }
                c
            }
            None => 0,
        };

        let mut page_sellers = Vec::new(&env);
        let end = (start + page_limit).min(total_count);
        for i in start..end {
            if let Some(seller) = sellers.get(i) {
                page_sellers.push_back(seller);
            }
        }
        let next_cursor = if end < total_count { Some(end) } else { None };

        Ok(SellerAllowlistPage {
            sellers: page_sellers,
            next_cursor,
            total_count,
        })
    }

    /// Read-only status query reporting whether an agent's policy is Pending, Active,
    /// Expired, or Revoked at the current ledger sequence, alongside the policy's
    /// active window and the next ledger boundary. Revocation takes precedence.
    pub fn get_policy_status(
        env: Env,
        agent: Address,
    ) -> Result<PolicyActiveWindowStatus, PolicyWalletError> {
        let current_ledger = env.ledger().sequence();
        if env
            .storage()
            .instance()
            .has(&DataKey::RevokedPolicy(agent.clone()))
        {
            let policy_opt = env
                .storage()
                .instance()
                .get::<_, SpendingPolicy>(&DataKey::Policy(agent));
            let (from, until) = match policy_opt {
                Some(p) => (p.valid_from_ledger, p.valid_until_ledger),
                None => (0, 0),
            };
            return Ok(PolicyActiveWindowStatus {
                status: PolicyStatus::Revoked,
                current_ledger,
                valid_from_ledger: from,
                valid_until_ledger: until,
                next_boundary_ledger: None,
            });
        }

        let policy = env
            .storage()
            .instance()
            .get::<_, SpendingPolicy>(&DataKey::Policy(agent.clone()))
            .ok_or(PolicyWalletError::PolicyNotFound)?;

        if policy_epoch(&env, &agent) != read_emergency_epoch(&env) {
            return Ok(PolicyActiveWindowStatus {
                status: PolicyStatus::Revoked,
                current_ledger,
                valid_from_ledger: policy.valid_from_ledger,
                valid_until_ledger: policy.valid_until_ledger,
                next_boundary_ledger: None,
            });
        }

        let from = policy.valid_from_ledger;
        let until = policy.valid_until_ledger;

        if current_ledger < from {
            Ok(PolicyActiveWindowStatus {
                status: PolicyStatus::Pending,
                current_ledger,
                valid_from_ledger: from,
                valid_until_ledger: until,
                next_boundary_ledger: Some(from),
            })
        } else if current_ledger <= until {
            let next_boundary = if until < u32::MAX {
                Some(until + 1)
            } else {
                None
            };
            Ok(PolicyActiveWindowStatus {
                status: PolicyStatus::Active,
                current_ledger,
                valid_from_ledger: from,
                valid_until_ledger: until,
                next_boundary_ledger: next_boundary,
            })
        } else {
            Ok(PolicyActiveWindowStatus {
                status: PolicyStatus::Expired,
                current_ledger,
                valid_from_ledger: from,
                valid_until_ledger: until,
                next_boundary_ledger: None,
            })
        }
    }

    /// Owner-only: replaces the agent's cross-contract call allowlist.
    ///
    /// The agent must hold an active (non-revoked) policy. At most
    /// `MAX_ALLOWED_CALL_TARGETS` unique targets are accepted, and the wallet's
    /// own address is rejected so the allowlist cannot be used to re-enter
    /// owner-gated wallet methods. An empty list clears the allowlist, which
    /// denies every target. There is no implicit allowance for the configured
    /// `upto_session_contract`.
    pub fn set_call_allowlist(
        env: Env,
        agent: Address,
        targets: Vec<Address>,
    ) -> Result<(), PolicyWalletError> {
        require_owner_auth(&env)?;
        read_policy(&env, &agent)?;

        if targets.len() > MAX_ALLOWED_CALL_TARGETS
            || has_duplicate_addresses(&targets)
            || targets.contains(env.current_contract_address())
        {
            return Err(PolicyWalletError::InvalidCallAllowlist);
        }

        let key = DataKey::CallAllowlist(agent);
        if targets.is_empty() {
            env.storage().instance().remove(&key);
        } else {
            env.storage().instance().set(&key, &targets);
        }
        extend_instance_ttl(&env);
        Ok(())
    }

    /// Configured cross-contract call targets for an agent, in configured order.
    /// Empty when none are configured, which means every target is denied.
    pub fn get_call_allowlist(env: Env, agent: Address) -> Vec<Address> {
        read_call_allowlist(&env, &agent)
    }

    /// Read-only check that `target` is callable by `agent` right now. Fails
    /// closed with the same policy errors as payments (`PolicyNotFound`,
    /// `PolicyRevoked`, `PolicyNotActive`, `PolicyExpired`) and with
    /// `CallTargetNotAllowed` for any target outside the allowlist.
    pub fn check_call_target(
        env: Env,
        agent: Address,
        target: Address,
    ) -> Result<(), PolicyWalletError> {
        validate_call_target(&env, &agent, &target)
    }

    /// Read-only decision for a proposed call target, mirroring
    /// `check_call_target` without mutating state or extending TTL.
    pub fn preview_call_target(env: Env, agent: Address, target: Address) -> PolicyPreviewResult {
        match validate_call_target(&env, &agent, &target) {
            Ok(()) => PolicyPreviewResult {
                allowed: true,
                denial_reason: PolicyDenialReason::None,
            },
            Err(err) => PolicyPreviewResult {
                allowed: false,
                denial_reason: denial_reason_for(&err),
            },
        }
    }

    /// Agent-authorized call authorization. Applies the same checks as
    /// `check_call_target` and emits `CrossContractCallAuthorized`.
    ///
    /// This is a stateless decision: it does not consume daily payment limits,
    /// counters or nonces, so repeating the same call is deterministic and
    /// cannot exhaust or alter payment state. Every success publishes an event.
    pub fn authorize_call(
        env: Env,
        agent: Address,
        target: Address,
    ) -> Result<(), PolicyWalletError> {
        agent.require_auth();
        validate_call_target(&env, &agent, &target)?;

        CrossContractCallAuthorized {
            agent,
            target,
            authorized_at_ledger: env.ledger().sequence(),
        }
        .publish(&env);
        Ok(())
    }

    pub fn check_payment(
        env: Env,
        agent: Address,
        seller: Address,
        asset: Address,
        amount: i128,
        resource_hash: BytesN<32>,
    ) -> Result<(), PolicyWalletError> {
        validate_payment(&env, &agent, &seller, &asset, amount, &resource_hash)?;
        Ok(())
    }

    /// Read-only decision explaining whether a proposed payment would satisfy
    /// the current wallet policy without mutating daily counters or extending TTL.
    pub fn preview_payment(
        env: Env,
        agent: Address,
        seller: Address,
        asset: Address,
        amount: i128,
        resource_hash: BytesN<32>,
    ) -> PolicyPreviewResult {
        match validate_payment(&env, &agent, &seller, &asset, amount, &resource_hash) {
            Ok(()) => PolicyPreviewResult {
                allowed: true,
                denial_reason: PolicyDenialReason::None,
                configuration_version: POLICY_CONFIGURATION_VERSION,
            },
            Err(err) => PolicyPreviewResult {
                allowed: false,
                denial_reason: denial_reason_for(&err),
            },
        }
    }

    /// Owner-only, read-only rehearsal of a policy migration for `agent`.
    /// Validates a candidate policy against the configured authorization
    /// boundary without mutating policy state, spend counters, or TTLs, and
    /// returns whether the migration would be accepted and why. Safe to
    /// repeat and replay across restarts and expiry; cannot bypass the owner
    /// authorization boundary.
    pub fn rehearse_policy_migration(
        env: Env,
        agent: Address,
        policy: SpendingPolicy,
    ) -> Result<PolicyMigrationRehearsal, PolicyWalletError> {
        require_owner_auth(&env)?;

        let current_revision = env
            .storage()
            .instance()
            .get::<_, SpendingPolicy>(&DataKey::Policy(agent.clone()))
            .map(|existing| existing.revision)
            .unwrap_or(0);

        let revoked = env
            .storage()
            .instance()
            .has(&DataKey::RevokedPolicy(agent.clone()));

        let proposed_revision = current_revision
            .checked_add(1)
            .ok_or(PolicyWalletError::RevisionOverflow)?;

        let (allowed, denial_reason) = if revoked {
            (false, PolicyDenialReason::PolicyRevoked)
        } else {
            let denial = rehearsal_denial_reason(&env, &policy);
            (denial == PolicyDenialReason::None, denial)
        };

        Ok(PolicyMigrationRehearsal {
            agent,
            allowed,
            denial_reason,
            current_revision,
            proposed_revision,
            valid_from_ledger: policy.valid_from_ledger,
            valid_until_ledger: policy.valid_until_ledger,
        })
    }

    pub fn authorize_payment(
        env: Env,
        agent: Address,
        seller: Address,
        asset: Address,
        amount: i128,
        resource_hash: BytesN<32>,
    ) -> Result<(), PolicyWalletError> {
        agent.require_auth();

        let ledger_day = current_ledger_day(&env);

        if let Err(err) = validate_payment(&env, &agent, &seller, &asset, amount, &resource_hash) {
            let denial_reason = map_error_to_denial_reason(&err);
            PolicyDenialCommitted {
                agent: agent.clone(),
                seller: seller.clone(),
                denial_reason,
                amount,
                ledger_day,
            }
            .publish(&env);
            return Err(err);
        }

        record_payment_spend(&env, &agent, &seller, &resource_hash, amount, ledger_day)?;
        extend_instance_ttl(&env);

        let policy = read_policy(&env, &agent)?;
        let mut digest_payload = soroban_sdk::Bytes::new(&env);
        digest_payload.append(&policy.revision.to_xdr(&env));
        digest_payload.append(&amount.to_xdr(&env));
        digest_payload.append(&ledger_day.to_xdr(&env));
        let decision_digest = env.crypto().sha256(&digest_payload).into();

        PolicyDecisionCommitted {
            agent,
            seller,
            decision_digest,
            amount,
            ledger_day,
        }
        .publish(&env);

        Ok(())
    }

    /// Same authorization boundary as `authorize_payment`, but returns an
    /// explicit decision receipt carrying the configuration version, the
    /// denial-reason code (`None` on success), the policy revision, and the
    /// resulting daily counters. This makes the example policy decision
    /// observable without changing the authorization rules.
    pub fn authorize_payment_with_receipt(
        env: Env,
        agent: Address,
        seller: Address,
        asset: Address,
        amount: i128,
        resource_hash: BytesN<32>,
    ) -> Result<DecisionReceipt, PolicyWalletError> {
        authorize_payment_inner(&env, &agent, &seller, &asset, amount, &resource_hash)
    }

    /// Authorizes a payment while binding a caller-provided nonce to prevent replay attacks
    /// or duplicate consumption.
    ///
    /// - If the nonce was not previously seen for this agent, validates and consumes policy allowances,
    ///   recording the authorization under the nonce. Returns `PaymentAuthorizationOutcome { replayed: false, ... }`.
    /// - If the exact same request is resubmitted with the same nonce, returns `PaymentAuthorizationOutcome { replayed: true, ... }`
    ///   deterministically without re-deducting spend or authorization counts.
    /// - If the nonce is reused for a distinct request (different seller, asset, amount, or resource hash),
    ///   fails with `PolicyWalletError::ReplayConflict`.
    pub fn authorize_payment_with_nonce(
        env: Env,
        agent: Address,
        seller: Address,
        asset: Address,
        amount: i128,
        resource_hash: BytesN<32>,
        nonce: BytesN<32>,
    ) -> Result<PaymentAuthorizationOutcome, PolicyWalletError> {
        agent.require_auth();

        // A replay must not outlive an emergency revoke-all.
        ensure_policy_current(&env, &agent)?;

        let request_hash = compute_request_hash(&env, &seller, &asset, amount, &resource_hash);
        let nonce_key = DataKey::AuthorizationNonce(agent.clone(), nonce);

        if let Some(record) = env
            .storage()
            .instance()
            .get::<_, AuthorizationRecord>(&nonce_key)
        {
            if record.request_hash != request_hash {
                return Err(PolicyWalletError::ReplayConflict);
            }
            extend_instance_ttl(&env);
            return Ok(PaymentAuthorizationOutcome {
                replayed: true,
                authorized_at_ledger: record.authorized_at_ledger,
            });
        }

        validate_payment(&env, &agent, &seller, &asset, amount, &resource_hash)?;

        let ledger_day = current_ledger_day(&env);
        record_payment_spend(&env, &agent, &seller, &resource_hash, amount, ledger_day)?;

        let current_ledger = env.ledger().sequence();
        let record = AuthorizationRecord {
            request_hash,
            authorized_at_ledger: current_ledger,
            amount,
        };
        env.storage().instance().set(&nonce_key, &record);
        extend_instance_ttl(&env);

        Ok(PaymentAuthorizationOutcome {
            replayed: false,
            authorized_at_ledger: current_ledger,
        })
    }

    /// Queries the recorded replay outcome for a given agent and authorization nonce.
    pub fn get_authorization_nonce(
        env: Env,
        agent: Address,
        nonce: BytesN<32>,
    ) -> Option<AuthorizationRecord> {
        env.storage()
            .instance()
            .get(&DataKey::AuthorizationNonce(agent, nonce))
    }

    pub fn spent_today(env: Env, agent: Address) -> i128 {
        read_daily_spend(&env, &agent, current_ledger_day(&env))
    }

    pub fn spent_today_seller(env: Env, agent: Address, seller: Address) -> i128 {
        read_daily_seller_spend(&env, &agent, &seller, current_ledger_day(&env))
    }

    pub fn spent_today_asset(env: Env, agent: Address, asset: Address) -> i128 {
        read_daily_asset_spend(&env, &agent, &asset, current_ledger_day(&env))
    }

    pub fn spent_today_resource(env: Env, agent: Address, resource_hash: BytesN<32>) -> i128 {
        read_daily_resource_spend(&env, &agent, &resource_hash, current_ledger_day(&env))
    }

    pub fn authorized_count_today(env: Env, agent: Address) -> u32 {
        read_daily_auth_count(&env, &agent, current_ledger_day(&env))
    }

    pub fn propose_owner(
        env: Env,
        pending_owner: Address,
        expires_at_ledger: u32,
    ) -> Result<(), PolicyWalletError> {
        let config = read_config(&env)?;
        config.owner.require_auth();

        if pending_owner == config.owner {
            return Err(PolicyWalletError::InvalidOwner);
        }

        if expires_at_ledger <= env.ledger().sequence() {
            return Err(PolicyWalletError::InvalidOwnerRotationExpiry);
        }

        if env.storage().instance().has(&DataKey::OwnerRotation) {
            return Err(PolicyWalletError::OwnerRotationPending);
        }

        let rotation = OwnerRotation {
            pending_owner,
            expires_at_ledger,
        };
        env.storage()
            .instance()
            .set(&DataKey::OwnerRotation, &rotation);

        Ok(())
    }

    pub fn accept_owner(env: Env) -> Result<(), PolicyWalletError> {
        let mut config = read_config(&env)?;
        let rotation: OwnerRotation = env
            .storage()
            .instance()
            .get(&DataKey::OwnerRotation)
            .ok_or(PolicyWalletError::OwnerRotationNotFound)?;

        if env.ledger().sequence() >= rotation.expires_at_ledger {
            return Err(PolicyWalletError::OwnerRotationExpired);
        }

        rotation.pending_owner.require_auth();

        config.owner = rotation.pending_owner;
        env.storage().instance().set(&DataKey::Config, &config);
        env.storage().instance().remove(&DataKey::OwnerRotation);

        Ok(())
    }

    pub fn cancel_owner_rotation(env: Env) -> Result<(), PolicyWalletError> {
        let config = read_config(&env)?;
        config.owner.require_auth();

        if !env.storage().instance().has(&DataKey::OwnerRotation) {
            return Err(PolicyWalletError::OwnerRotationNotFound);
        }

        env.storage().instance().remove(&DataKey::OwnerRotation);

        Ok(())
    }

    pub fn get_owner_rotation(env: Env) -> Option<OwnerRotation> {
        env.storage().instance().get(&DataKey::OwnerRotation)
    }

    pub fn get_owner(env: Env) -> Result<Address, PolicyWalletError> {
        Ok(read_config(&env)?.owner)
    }

    /// Test-only: `Instance::get_ttl` exists solely under the SDK `testutils` feature.
    #[cfg(test)]
    pub fn get_storage_ttl_health(env: Env) -> StorageTtlHealth {
        use soroban_sdk::testutils::storage::Instance as _;
        let instance_ttl = env.storage().instance().get_ttl();
        StorageTtlHealth {
            instance_ttl: 0,
            config_ttl: 0,
        }
    }

    pub fn example_only(_env: Env) -> bool {
        true
    }
}

fn authorize_payment_inner(
    env: &Env,
    agent: &Address,
    seller: &Address,
    asset: &Address,
    amount: i128,
    resource_hash: &BytesN<32>,
) -> Result<DecisionReceipt, PolicyWalletError> {
    agent.require_auth();
    validate_payment(env, agent, seller, asset, amount, resource_hash)?;

    let ledger_day = current_ledger_day(env);
    record_payment_spend(env, agent, seller, resource_hash, amount, ledger_day)?;
    extend_instance_ttl(env);

    let policy = read_policy(env, agent)?;
    let mut digest_payload = Bytes::new(env);
    digest_payload.append(&policy.revision.to_xdr(env));
    digest_payload.append(&POLICY_CONFIGURATION_VERSION.to_xdr(env));
    digest_payload.append(&amount.to_xdr(env));
    digest_payload.append(&ledger_day.to_xdr(env));
    let decision_digest = env.crypto().sha256(&digest_payload).into();

    PolicyDecisionCommitted {
        agent: agent.clone(),
        seller: seller.clone(),
        decision_digest,
        amount,
        ledger_day,
        configuration_version: POLICY_CONFIGURATION_VERSION,
        denial_reason: PolicyDenialReason::None,
    }
    .publish(env);

    Ok(DecisionReceipt {
        configuration_version: POLICY_CONFIGURATION_VERSION,
        denial_reason: PolicyDenialReason::None,
        policy_revision: policy.revision,
        agent: agent.clone(),
        seller: seller.clone(),
        asset: asset.clone(),
        amount,
        resource_hash: resource_hash.clone(),
        ledger_day,
        new_daily_spend: read_daily_spend(env, agent, ledger_day),
        new_seller_spend: read_daily_seller_spend(env, agent, seller, ledger_day),
        new_resource_spend: read_daily_resource_spend(env, agent, resource_hash, ledger_day),
        new_auth_count: read_daily_auth_count(env, agent, ledger_day),
    })
}

fn read_config(env: &Env) -> Result<WalletConfig, PolicyWalletError> {
    env.storage()
        .instance()
        .get(&DataKey::Config)
        .ok_or(PolicyWalletError::NotInitialized)
}

fn require_owner_auth(env: &Env) -> Result<(), PolicyWalletError> {
    read_config(env)?.owner.require_auth();
    Ok(())
}

fn read_policy(env: &Env, agent: &Address) -> Result<SpendingPolicy, PolicyWalletError> {
    if env
        .storage()
        .instance()
        .has(&DataKey::RevokedPolicy(agent.clone()))
    {
        return Err(PolicyWalletError::PolicyRevoked);
    }
    let policy: SpendingPolicy = env
        .storage()
        .instance()
        .get(&DataKey::Policy(agent.clone()))
        .ok_or(PolicyWalletError::PolicyNotFound)?;
    ensure_policy_current(env, agent)?;
    Ok(policy)
}

fn read_emergency_epoch(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::EmergencyEpoch)
        .unwrap_or(0)
}

fn bump_emergency_epoch(env: &Env) -> Result<u32, PolicyWalletError> {
    let next = read_emergency_epoch(env)
        .checked_add(1)
        .ok_or(PolicyWalletError::RevisionOverflow)?;
    env.storage()
        .instance()
        .set(&DataKey::EmergencyEpoch, &next);
    Ok(next)
}

fn policy_epoch(env: &Env, agent: &Address) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::PolicyEpoch(agent.clone()))
        .unwrap_or(0)
}

/// Fails closed when the agent's policy predates the latest emergency revoke-all.
fn ensure_policy_current(env: &Env, agent: &Address) -> Result<(), PolicyWalletError> {
    if env
        .storage()
        .instance()
        .has(&DataKey::Policy(agent.clone()))
        && policy_epoch(env, agent) != read_emergency_epoch(env)
    {
        return Err(PolicyWalletError::EmergencyRevoked);
    }
    Ok(())
}

/// The stored recovery request, only while it has not passed its expiry ledger.
fn live_recovery(env: &Env) -> Option<OwnerRecoveryRequest> {
    env.storage()
        .instance()
        .get::<_, OwnerRecoveryRequest>(&DataKey::OwnerRecovery)
        .filter(|request| env.ledger().sequence() < request.expires_at_ledger)
}

fn read_footprint_budget(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::FootprintBudget)
        .unwrap_or(DEFAULT_FOOTPRINT_BUDGET)
}

fn read_daily_footprint(env: &Env, agent: &Address, ledger_day: u32) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::DailyFootprint(agent.clone(), ledger_day))
        .unwrap_or(0)
}

/// Counts the daily counter entries a payment would create for the first time.
fn new_footprint_entries(
    env: &Env,
    agent: &Address,
    seller: &Address,
    resource_hash: &BytesN<32>,
    ledger_day: u32,
) -> u32 {
    let storage = env.storage().instance();
    let keys = [
        DataKey::DailyAuthCount(agent.clone(), ledger_day),
        DataKey::DailySpend(agent.clone(), ledger_day),
        DataKey::DailySellerSpend(agent.clone(), seller.clone(), ledger_day),
        DataKey::DailyResourceSpend(agent.clone(), resource_hash.clone(), ledger_day),
    ];
    keys.iter().filter(|key| !storage.has(*key)).count() as u32
}

fn has_duplicate_addresses(items: &Vec<Address>) -> bool {
    let len = items.len();
    for i in 0..len {
        if let Some(item) = items.get(i) {
            for j in (i + 1)..len {
                if let Some(other) = items.get(j) {
                    if item == other {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn has_duplicate_hashes(items: &Vec<BytesN<32>>) -> bool {
    let len = items.len();
    for i in 0..len {
        if let Some(item) = items.get(i) {
            for j in (i + 1)..len {
                if let Some(other) = items.get(j) {
                    if item == other {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn validate_policy(env: &Env, policy: &SpendingPolicy) -> Result<(), PolicyWalletError> {
    if policy.max_amount_per_payment <= 0
        || policy.max_amount_per_day <= 0
        || policy.max_authorizations_per_day == 0
        || policy.max_amount_per_payment > policy.max_amount_per_day
        || policy.valid_from_ledger > policy.valid_until_ledger
        || policy.allowed_sellers.is_empty()
        || policy.allowed_sellers.len() > MAX_ALLOWED_SELLERS
        || policy.max_allowed_sellers_count == 0
        || policy.max_allowed_sellers_count > MAX_ALLOWED_SELLERS
        || policy.allowed_sellers.len() > policy.max_allowed_sellers_count
        || has_duplicate_addresses(&policy.allowed_sellers)
        || policy.allowed_assets.is_empty()
        || has_duplicate_addresses(&policy.allowed_assets)
        || policy.allowed_resource_hashes.is_empty()
        || has_duplicate_hashes(&policy.allowed_resource_hashes)
    {
        return Err(PolicyWalletError::InvalidPolicy);
    }

    if policy.allowed_assets.len() > MAX_ALLOWED_ASSETS {
        return Err(PolicyWalletError::AllowedAssetCountExceeded);
    }
    if policy.allowed_resource_hashes.len() > MAX_ALLOWED_RESOURCE_HASHES {
        return Err(PolicyWalletError::ResourceHashCountExceeded);
    }

    if policy.valid_until_ledger <= env.ledger().sequence() {
        return Err(PolicyWalletError::PolicyExpired);
    }

    let seller_limits_len = policy.seller_limits.len();
    for i in 0..seller_limits_len {
        let limit = match policy.seller_limits.get(i) {
            Some(l) => l,
            None => return Err(PolicyWalletError::InvalidPolicy),
        };
        if !policy.allowed_sellers.contains(&limit.seller) {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        if limit.max_amount_per_payment <= 0
            || limit.max_amount_per_day <= 0
            || limit.max_amount_per_payment > limit.max_amount_per_day
            || limit.max_amount_per_payment > policy.max_amount_per_payment
            || limit.max_amount_per_day > policy.max_amount_per_day
        {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        for j in (i + 1)..seller_limits_len {
            if let Some(other) = policy.seller_limits.get(j) {
                if limit.seller == other.seller {
                    return Err(PolicyWalletError::InvalidPolicy);
                }
            }
        }
    }

    let asset_limits_len = policy.asset_limits.len();
    if asset_limits_len != policy.allowed_assets.len() {
        return Err(PolicyWalletError::InvalidPolicy);
    }
    for i in 0..asset_limits_len {
        let limit = policy
            .asset_limits
            .get(i)
            .ok_or(PolicyWalletError::InvalidPolicy)?;
        if !policy.allowed_assets.contains(&limit.asset) {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        if limit.max_amount_per_payment <= 0
            || limit.max_amount_per_day <= 0
            || limit.max_amount_per_payment > limit.max_amount_per_day
            || limit.max_amount_per_payment > policy.max_amount_per_payment
            || limit.max_amount_per_day > policy.max_amount_per_day
        {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        for j in (i + 1)..asset_limits_len {
            let other = policy
                .asset_limits
                .get(j)
                .ok_or(PolicyWalletError::InvalidPolicy)?;
            if limit.asset == other.asset {
                return Err(PolicyWalletError::InvalidPolicy);
            }
        }
    }

    let resource_limits_len = policy.resource_limits.len();
    for i in 0..resource_limits_len {
        let limit = match policy.resource_limits.get(i) {
            Some(l) => l,
            None => return Err(PolicyWalletError::InvalidPolicy),
        };
        if !policy
            .allowed_resource_hashes
            .contains(&limit.resource_hash)
        {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        if limit.max_amount_per_payment <= 0
            || limit.max_amount_per_day <= 0
            || limit.max_amount_per_payment > limit.max_amount_per_day
            || limit.max_amount_per_payment > policy.max_amount_per_payment
            || limit.max_amount_per_day > policy.max_amount_per_day
        {
            return Err(PolicyWalletError::InvalidPolicy);
        }
        for j in (i + 1)..resource_limits_len {
            if let Some(other) = policy.resource_limits.get(j) {
                if limit.resource_hash == other.resource_hash {
                    return Err(PolicyWalletError::InvalidPolicy);
                }
            }
        }
    }

    Ok(())
}

fn denial_reason_for(err: &PolicyWalletError) -> PolicyDenialReason {
    match err {
        PolicyWalletError::PolicyNotFound => PolicyDenialReason::PolicyNotFound,
        PolicyWalletError::PolicyRevoked => PolicyDenialReason::PolicyRevoked,
        PolicyWalletError::PolicyNotActive => PolicyDenialReason::PolicyNotActive,
        PolicyWalletError::PolicyExpired => PolicyDenialReason::PolicyExpired,
        PolicyWalletError::InvalidAmount => PolicyDenialReason::InvalidAmount,
        PolicyWalletError::AmountExceedsPaymentCap => PolicyDenialReason::AmountExceedsPaymentCap,
        PolicyWalletError::SellerNotAllowed => PolicyDenialReason::SellerNotAllowed,
        PolicyWalletError::AssetNotAllowed => PolicyDenialReason::AssetNotAllowed,
        PolicyWalletError::ResourceHashNotAllowed => PolicyDenialReason::ResourceHashNotAllowed,
        PolicyWalletError::AuthorizationLimitExceeded => {
            PolicyDenialReason::AuthorizationLimitExceeded
        }
        PolicyWalletError::AmountExceedsDailyCap => PolicyDenialReason::AmountExceedsDailyCap,
        PolicyWalletError::EmergencyRevoked => PolicyDenialReason::EmergencyRevoked,
        PolicyWalletError::FootprintBudgetExceeded => PolicyDenialReason::FootprintBudgetExceeded,
        PolicyWalletError::CallTargetNotAllowed => PolicyDenialReason::CallTargetNotAllowed,
        _ => PolicyDenialReason::None,
    }
}

fn read_call_allowlist(env: &Env, agent: &Address) -> Vec<Address> {
    env.storage()
        .instance()
        .get(&DataKey::CallAllowlist(agent.clone()))
        .unwrap_or(Vec::new(env))
}

fn validate_call_target(
    env: &Env,
    agent: &Address,
    target: &Address,
) -> Result<(), PolicyWalletError> {
    let policy = read_policy(env, agent)?;
    let ledger = env.ledger().sequence();
    if ledger < policy.valid_from_ledger {
        return Err(PolicyWalletError::PolicyNotActive);
    }
    if ledger > policy.valid_until_ledger {
        return Err(PolicyWalletError::PolicyExpired);
    }
    // The wallet itself is never a valid target, even if storage were tampered with.
    if *target == env.current_contract_address()
        || !read_call_allowlist(env, agent).contains(target)
    {
        return Err(PolicyWalletError::CallTargetNotAllowed);
    }
    Ok(())
}

fn validate_payment(
    env: &Env,
    agent: &Address,
    seller: &Address,
    asset: &Address,
    amount: i128,
    resource_hash: &BytesN<32>,
) -> Result<(), PolicyWalletError> {
    let policy = read_policy(env, agent)?;

    if env.ledger().sequence() < policy.valid_from_ledger {
        return Err(PolicyWalletError::PolicyNotActive);
    }
    if env.ledger().sequence() > policy.valid_until_ledger {
        return Err(PolicyWalletError::PolicyExpired);
    }
    if amount <= 0 {
        return Err(PolicyWalletError::InvalidAmount);
    }
    if amount > policy.max_amount_per_payment {
        return Err(PolicyWalletError::AmountExceedsPaymentCap);
    }
    if !policy.allowed_sellers.contains(seller) {
        return Err(PolicyWalletError::SellerNotAllowed);
    }
    if policy.allowed_sellers.len() > policy.max_allowed_sellers_count {
        return Err(PolicyWalletError::AllowedSellerCountExceeded);
    }
    if !policy.allowed_assets.contains(asset) {
        return Err(PolicyWalletError::AssetNotAllowed);
    }
    if !policy.allowed_resource_hashes.contains(resource_hash) {
        return Err(PolicyWalletError::ResourceHashNotAllowed);
    }

    let ledger_day = current_ledger_day(env);
    let auth_count = read_daily_auth_count(env, agent, ledger_day);
    if auth_count >= policy.max_authorizations_per_day {
        return Err(PolicyWalletError::AuthorizationLimitExceeded);
    }

    let spent = read_daily_spend(env, agent, ledger_day);
    let next_spent = spent
        .checked_add(amount)
        .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
    if next_spent > policy.max_amount_per_day {
        return Err(PolicyWalletError::AmountExceedsDailyCap);
    }

    for seller_limit in policy.seller_limits.iter() {
        if seller_limit.seller == *seller {
            if amount > seller_limit.max_amount_per_payment {
                return Err(PolicyWalletError::AmountExceedsPaymentCap);
            }
            let seller_spent = read_daily_seller_spend(env, agent, seller, ledger_day);
            let next_seller_spent = seller_spent
                .checked_add(amount)
                .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
            if next_seller_spent > seller_limit.max_amount_per_day {
                return Err(PolicyWalletError::AmountExceedsDailyCap);
            }
            break;
        }
    }

    for resource_limit in policy.resource_limits.iter() {
        if resource_limit.resource_hash == *resource_hash {
            if amount > resource_limit.max_amount_per_payment {
                return Err(PolicyWalletError::AmountExceedsPaymentCap);
            }
            let resource_spent = read_daily_resource_spend(env, agent, resource_hash, ledger_day);
            let next_resource_spent = resource_spent
                .checked_add(amount)
                .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
            if next_resource_spent > resource_limit.max_amount_per_day {
                return Err(PolicyWalletError::AmountExceedsDailyCap);
            }
            break;
        }
    }

    let new_entries = new_footprint_entries(env, agent, seller, resource_hash, ledger_day);
    let next_footprint = read_daily_footprint(env, agent, ledger_day)
        .checked_add(new_entries)
        .ok_or(PolicyWalletError::FootprintBudgetExceeded)?;
    if next_footprint > read_footprint_budget(env) {
        return Err(PolicyWalletError::FootprintBudgetExceeded);
    }

    Ok(())
}

/// Focused, deterministic validation for a rehearsed policy migration. Reports
/// the first boundary violation without mutating any state.
fn rehearsal_denial_reason(env: &Env, policy: &SpendingPolicy) -> PolicyDenialReason {
    if policy.max_amount_per_payment <= 0
        || policy.max_amount_per_day <= 0
        || policy.max_authorizations_per_day == 0
    {
        return PolicyDenialReason::InvalidAmount;
    }
    if policy.max_amount_per_payment > policy.max_amount_per_day {
        return PolicyDenialReason::AmountExceedsPaymentCap;
    }
    if policy.valid_from_ledger > policy.valid_until_ledger {
        return PolicyDenialReason::InvalidAmount;
    }
    if env.ledger().sequence() > policy.valid_until_ledger {
        return PolicyDenialReason::PolicyExpired;
    }
    if env.ledger().sequence() < policy.valid_from_ledger {
        return PolicyDenialReason::PolicyNotActive;
    }
    if policy.allowed_sellers.is_empty()
        || policy.allowed_sellers.len() > MAX_ALLOWED_SELLERS
        || has_duplicate_addresses(&policy.allowed_sellers)
    {
        return PolicyDenialReason::SellerNotAllowed;
    }
    if policy.allowed_assets.is_empty()
        || policy.allowed_assets.len() > MAX_ALLOWED_ASSETS
        || has_duplicate_addresses(&policy.allowed_assets)
    {
        return PolicyDenialReason::AssetNotAllowed;
    }
    if policy.allowed_resource_hashes.is_empty()
        || policy.allowed_resource_hashes.len() > MAX_ALLOWED_RESOURCE_HASHES
        || has_duplicate_hashes(&policy.allowed_resource_hashes)
    {
        return PolicyDenialReason::ResourceHashNotAllowed;
    }
    PolicyDenialReason::None
}

pub const POLICY_AUTHORIZATION_DOMAIN: &[u8] = b"lumenbazaar/policy-authorization";

fn compute_request_hash(
    env: &Env,
    seller: &Address,
    asset: &Address,
    amount: i128,
    resource_hash: &BytesN<32>,
) -> BytesN<32> {
    use soroban_sdk::xdr::ToXdr;
    use soroban_sdk::Bytes;
    let payload = (
        Bytes::from_slice(env, POLICY_AUTHORIZATION_DOMAIN),
        seller.clone(),
        asset.clone(),
        amount,
        resource_hash.clone(),
    );
    env.crypto().sha256(&payload.to_xdr(env)).to_bytes()
}

fn record_payment_spend(
    env: &Env,
    agent: &Address,
    seller: &Address,
    resource_hash: &BytesN<32>,
    amount: i128,
    ledger_day: u32,
) -> Result<(), PolicyWalletError> {
    let new_entries = new_footprint_entries(env, agent, seller, resource_hash, ledger_day);
    let next_footprint = read_daily_footprint(env, agent, ledger_day)
        .checked_add(new_entries)
        .ok_or(PolicyWalletError::FootprintBudgetExceeded)?;
    env.storage().instance().set(
        &DataKey::DailyFootprint(agent.clone(), ledger_day),
        &next_footprint,
    );

    let auth_count = read_daily_auth_count(env, agent, ledger_day);
    let next_auth_count = auth_count
        .checked_add(1)
        .ok_or(PolicyWalletError::AuthorizationLimitExceeded)?;
    env.storage().instance().set(
        &DataKey::DailyAuthCount(agent.clone(), ledger_day),
        &next_auth_count,
    );

    let spent = read_daily_spend(env, agent, ledger_day);
    let next_spent = spent
        .checked_add(amount)
        .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
    env.storage()
        .instance()
        .set(&DataKey::DailySpend(agent.clone(), ledger_day), &next_spent);

    let seller_spent = read_daily_seller_spend(env, agent, seller, ledger_day);
    let next_seller_spent = seller_spent
        .checked_add(amount)
        .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
    env.storage().instance().set(
        &DataKey::DailySellerSpend(agent.clone(), seller.clone(), ledger_day),
        &next_seller_spent,
    );

    let resource_spent = read_daily_resource_spend(env, agent, resource_hash, ledger_day);
    let next_resource_spent = resource_spent
        .checked_add(amount)
        .ok_or(PolicyWalletError::AmountExceedsDailyCap)?;
    env.storage().instance().set(
        &DataKey::DailyResourceSpend(agent.clone(), resource_hash.clone(), ledger_day),
        &next_resource_spent,
    );

    Ok(())
}

pub fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);
}

fn read_daily_seller_spend(env: &Env, agent: &Address, seller: &Address, ledger_day: u32) -> i128 {
    env.storage()
        .instance()
        .get(&DataKey::DailySellerSpend(
            agent.clone(),
            seller.clone(),
            ledger_day,
        ))
        .unwrap_or(0)
}

fn read_daily_asset_spend(env: &Env, agent: &Address, asset: &Address, ledger_day: u32) -> i128 {
    env.storage()
        .instance()
        .get(&DataKey::DailyAssetSpend(
            agent.clone(),
            asset.clone(),
            ledger_day,
        ))
        .unwrap_or(0)
}

fn read_daily_resource_spend(
    env: &Env,
    agent: &Address,
    resource_hash: &BytesN<32>,
    ledger_day: u32,
) -> i128 {
    env.storage()
        .instance()
        .get(&DataKey::DailyResourceSpend(
            agent.clone(),
            resource_hash.clone(),
            ledger_day,
        ))
        .unwrap_or(0)
}

fn read_daily_auth_count(env: &Env, agent: &Address, ledger_day: u32) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::DailyAuthCount(agent.clone(), ledger_day))
        .unwrap_or(0)
}

fn current_ledger_day(env: &Env) -> u32 {
    env.ledger().sequence() / LEDGERS_PER_DAY
}

/// Computes the canonical, versioned, domain-separated SHA-256 digest
/// over the wallet owner and policy configuration fields (owner, limits, windows, allowlists).
pub fn compute_policy_configuration_digest(
    env: &Env,
    owner: &Address,
    policy: &SpendingPolicy,
    contract_address: &Address,
) -> BytesN<32> {
    let domain = (
        Bytes::from_slice(env, POLICY_CONFIGURATION_DOMAIN),
        POLICY_CONFIGURATION_VERSION,
        env.ledger().network_id(),
        contract_address.clone(),
    )
        .to_xdr(env);
    let payload = (
        domain,
        owner.clone(),
        policy.agent.clone(),
        policy.max_amount_per_payment,
        policy.max_amount_per_day,
        policy.max_authorizations_per_day,
        policy.valid_from_ledger,
        policy.valid_until_ledger,
        policy.allowed_sellers.clone(),
        policy.allowed_assets.clone(),
        policy.allowed_resource_hashes.clone(),
        policy.seller_limits.clone(),
        policy.resource_limits.clone(),
    );
    env.crypto().sha256(&payload.to_xdr(env)).to_bytes()
}

fn update_agent_policy_index_on_upsert(
    env: &Env,
    agent: &Address,
    policy_id: &BytesN<32>,
) -> Result<(), PolicyWalletError> {
    let key = DataKey::AgentPolicyIndex(agent.clone());
    let mut stored: Vec<BytesN<32>> = env.storage().instance().get(&key).unwrap_or(Vec::new(env));

    // If ID already present (e.g. replacing identical configuration or re-granting same config), maintain idempotence
    for i in 0..stored.len() {
        if stored.get(i).as_ref() == Some(policy_id) {
            return Ok(());
        }
    }

    if stored.len() >= MAX_STORED_AGENT_POLICIES {
        return Err(PolicyWalletError::PolicyIndexFull);
    }

    stored.push_back(policy_id.clone());
    env.storage().instance().set(&key, &stored);
    env.storage()
        .instance()
        .extend_ttl(DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);
    Ok(())
}

fn update_agent_policy_index_on_revoke(env: &Env, agent: &Address) {
    let key = DataKey::AgentPolicyIndex(agent.clone());
    env.storage().instance().remove(&key);
}

#[cfg(test)]
mod test;
/// Reads the daily spend for an agent on a given ledger day.
/// Returns 0 if no record exists.
fn read_daily_spend(env: &Env, agent: &Address, ledger_day: u32) -> i128 {
    let key = DataKey::DailySpend(agent.clone(), ledger_day);
    env.storage().instance().get(&key).unwrap_or(0)
}
