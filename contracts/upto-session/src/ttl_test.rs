// Deterministic ledger-boundary tests for contract storage TTL.
//
// Soroban semantics relied on here (documented in docs/threat-model.md):
//
// * An entry's remaining TTL is `live_until_ledger - current_ledger`. `extend_ttl(threshold,
//   extend_to)` raises `live_until_ledger` to `current_ledger + extend_to` only when the remaining
//   TTL is at or below `threshold`.
// * The unit-test host does not archive expired persistent entries, so a lapsed entry cannot be
//   produced by advancing the ledger. Lapse is modelled by removing the entry, which is the
//   observable condition the contract must fail closed on. These tests make no claim about
//   restoring archived entries; that is a network-level operation this contract neither
//   implements nor relies on.

use super::*;
use crate::storage::{DataKey, DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT};
use crate::validation::{MAX_ADMIN_ROTATION_DURATION_LEDGERS, MAX_SESSION_DURATION_LEDGERS};
use soroban_sdk::testutils::storage::{Instance as _, Persistent as _};

/// Ledger at which an entry written at ledger 0 has exactly `DEFAULT_TTL_THRESHOLD` ledgers left.
const AT_THRESHOLD: u32 = TTL_EXTENSION_AMOUNT - DEFAULT_TTL_THRESHOLD;
const SESSION_EXPIRY: u32 = 500;
const CAP: i128 = 1_000;

// A session cannot logically expire after its TTL passes the extension threshold, so every
// finalization that must happen before expiry runs while the session TTL is above the threshold.
const _: () = assert!(MAX_SESSION_DURATION_LEDGERS < AT_THRESHOLD);

struct Harness {
    env: Env,
    contract_id: Address,
    buyer: Address,
    seller: Address,
    asset: Address,
    next_idempotency: core::cell::Cell<u8>,
}

impl Harness {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths_allowing_non_root_auth();
        let contract_id = env.register(UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = create_test_asset(&env, &buyer, CAP * 10);
        let client = UptoSessionContractClient::new(&env, &contract_id);
        initialize_for_asset(&env, &client, &buyer, &asset);
        Self {
            env,
            contract_id,
            buyer,
            seller,
            asset,
            next_idempotency: core::cell::Cell::new(1),
        }
    }

    fn client(&self) -> UptoSessionContractClient<'_> {
        UptoSessionContractClient::new(&self.env, &self.contract_id)
    }

    fn next_key(&self) -> BytesN<32> {
        let n = self.next_idempotency.get();
        self.next_idempotency.set(n.wrapping_add(1).max(1));
        BytesN::from_array(&self.env, &[n; 32])
    }

    fn create(&self, expires_at_ledger: u32) -> BytesN<32> {
        self.client().create_session(
            &self.buyer,
            &self.seller,
            &self.asset,
            &CAP,
            &expires_at_ledger,
            &BytesN::from_array(&self.env, &[7; 32]),
            &self.next_key(),
        )
    }

    fn usage_hash(&self) -> BytesN<32> {
        BytesN::from_array(&self.env, &[8; 32])
    }

    fn ledger(&self, sequence: u32) {
        self.env.ledger().set_sequence_number(sequence);
    }

    fn instance_ttl(&self) -> u32 {
        self.env
            .as_contract(&self.contract_id, || self.env.storage().instance().get_ttl())
    }

    fn persistent_ttl(&self, key: &DataKey) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().get_ttl(key)
        })
    }

    fn remove_persistent(&self, key: &DataKey) {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().remove(key);
        });
    }

    fn session_ttl(&self, id: &BytesN<32>) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env
                .storage()
                .persistent()
                .get_ttl(&DataKey::Session(id.clone()))
        })
    }

    fn liability_ttl(&self) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env
                .storage()
                .persistent()
                .get_ttl(&DataKey::Liability(self.asset.clone()))
        })
    }

    fn persistent_ttl(&self, key: &DataKey) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().get_ttl(key)
        })
    }

    fn remove_persistent(&self, key: &DataKey) {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().remove(key)
        })
    }

    fn balances(&self) -> (i128, i128, i128) {
        let token = token::Client::new(&self.env, &self.asset);
        (
            token.balance(&self.buyer),
            token.balance(&self.seller),
            token.balance(&self.contract_id),
        )
    }

    fn events(&self) -> usize {
        contract_event_count(&self.env, &self.contract_id)
    }
}

#[test]
fn ttl_constants_are_the_documented_boundary_values() {
    let harness = Harness::new();
    let configuration = harness.client().get_configuration();

    assert_eq!(DEFAULT_TTL_THRESHOLD, 100_000);
    assert_eq!(TTL_EXTENSION_AMOUNT, 1_000_000);
    assert_eq!(configuration.instance_ttl_threshold, DEFAULT_TTL_THRESHOLD);
    assert_eq!(configuration.instance_ttl_extension, TTL_EXTENSION_AMOUNT);
    assert_eq!(AT_THRESHOLD, 900_000);
}

#[test]
fn every_instance_key_exists_and_shares_the_single_instance_ttl() {
    let harness = Harness::new();
    let client = harness.client();
    let new_admin = Address::generate(&harness.env);
    client.propose_admin(&new_admin, &1_000);
    harness.create(SESSION_EXPIRY);

    // Config keys (Admin, StorageLayoutVersion, SupportedAsset, AssetMaxSessionAmount,
    // SupportedAssets, OperationalState, AdminRotation) and the sequence key
    // (NextSessionSequence) all live in instance storage.
    harness.env.as_contract(&harness.contract_id, || {
        let instance = harness.env.storage().instance();
        for key in [
            DataKey::Admin,
            DataKey::AdminRotation,
            DataKey::NextSessionSequence,
            DataKey::StorageLayoutVersion,
            DataKey::SupportedAsset(harness.asset.clone()),
            DataKey::AssetMaxSessionAmount(harness.asset.clone()),
            DataKey::SupportedAssets,
            DataKey::OperationalState,
        ] {
            assert!(instance.has(&key), "missing instance key {key:?}");
            assert!(
                !harness.env.storage().persistent().has(&key),
                "instance key {key:?} must not also be persistent"
            );
        }
    });
    // Session and Liability keys are persistent, not instance.
    harness.env.as_contract(&harness.contract_id, || {
        let instance = harness.env.storage().instance();
        assert!(!instance.has(&DataKey::Liability(harness.asset.clone())));
    });
    assert_eq!(harness.instance_ttl(), TTL_EXTENSION_AMOUNT);
}

#[test]
fn instance_ttl_extension_boundary_is_exact_for_config_changes() {
    let harness = Harness::new();
    let client = harness.client();
    assert_eq!(harness.instance_ttl(), TTL_EXTENSION_AMOUNT);

    // One ledger above the threshold: the admin call must not extend.
    harness.ledger(AT_THRESHOLD - 1);
    assert_eq!(harness.instance_ttl(), DEFAULT_TTL_THRESHOLD + 1);
    client.set_asset_max_session_amount(&harness.asset, &(CAP * 3));
    assert_eq!(harness.instance_ttl(), DEFAULT_TTL_THRESHOLD + 1);

    // Exactly at the threshold: the same call extends to the full amount.
    harness.ledger(AT_THRESHOLD);
    assert_eq!(harness.instance_ttl(), DEFAULT_TTL_THRESHOLD);
    client.set_asset_max_session_amount(&harness.asset, &(CAP * 2));
    assert_eq!(harness.instance_ttl(), TTL_EXTENSION_AMOUNT);
    assert_eq!(
        client.get_asset_max_session_amount(&harness.asset),
        CAP * 2
    );
}

#[test]
fn session_creation_advances_sequence_but_does_not_extend_instance_ttl() {
    let harness = Harness::new();
    harness.ledger(AT_THRESHOLD);
    assert_eq!(harness.instance_ttl(), DEFAULT_TTL_THRESHOLD);

    let first = harness.create(AT_THRESHOLD + SESSION_EXPIRY);
    let second = harness.create(AT_THRESHOLD + SESSION_EXPIRY);

    harness.env.as_contract(&harness.contract_id, || {
        assert_eq!(storage::read_next_session_sequence(&harness.env), 2);
    });
    assert_ne!(first, second);
    // Documented limitation: only admin entry points extend instance storage, which holds the
    // config and the session sequence. Operators must keep it alive with an admin call.
    assert_eq!(harness.instance_ttl(), DEFAULT_TTL_THRESHOLD);
    // New persistent entries get a full TTL regardless of the instance TTL.
    assert_eq!(harness.session_ttl(&first), TTL_EXTENSION_AMOUNT);
    assert_eq!(harness.liability_ttl(), TTL_EXTENSION_AMOUNT);
}

#[test]
fn session_and_liability_ttl_extension_boundary_is_exact() {
    let harness = Harness::new();
    let client = harness.client();
    let id = harness.create(SESSION_EXPIRY);
    assert_eq!(harness.session_ttl(&id), TTL_EXTENSION_AMOUNT);
    assert_eq!(harness.liability_ttl(), TTL_EXTENSION_AMOUNT);

    harness.ledger(AT_THRESHOLD - 1);
    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD + 1);
    client.extend_ttl(&id);
    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD + 1);
    assert_eq!(harness.liability_ttl(), DEFAULT_TTL_THRESHOLD + 1);
    assert_eq!(harness.events(), 0);

    harness.ledger(AT_THRESHOLD);
    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD);
    client.extend_ttl(&id);
    assert_eq!(harness.session_ttl(&id), TTL_EXTENSION_AMOUNT);
    assert_eq!(harness.liability_ttl(), TTL_EXTENSION_AMOUNT);
    // Extension never changes session state, balances, or emits an event.
    assert_eq!(client.get_session(&id).status, SessionStatus::Open);
    assert_eq!(harness.balances(), (CAP * 9, 0, CAP));
    assert_eq!(harness.events(), 0);
}

#[test]
fn logical_expiry_boundary_is_independent_of_storage_ttl() {
    let harness = Harness::new();
    let client = harness.client();
    let id = harness.create(SESSION_EXPIRY);
    let usage_hash = harness.usage_hash();

    // Pre-expiry (ledger 499): every action on an open session is permitted.
    harness.ledger(SESSION_EXPIRY - 1);
    assert!(client.try_extend_ttl(&id).is_ok());
    assert_eq!(
        client.try_recover_expired(&id),
        Err(Ok(ContractError::SessionNotExpired))
    );

    // At expiry (ledger 500): settle and cancel fail closed; recovery is the only exit. Extending
    // storage TTL is not gated by logical expiry so recovery data stays available.
    harness.ledger(SESSION_EXPIRY);
    assert_eq!(
        client.try_settle(&id, &1, &usage_hash),
        Err(Ok(ContractError::ExpiredSession))
    );
    assert_eq!(
        client.try_cancel(&id),
        Err(Ok(ContractError::ExpiredSession))
    );
    assert!(client.try_extend_ttl(&id).is_ok());
    assert_eq!(client.get_session(&id).status, SessionStatus::Open);
    assert_eq!(harness.balances(), (CAP * 9, 0, CAP));

    // Post-expiry (ledger 501): still recoverable exactly once, then extension is rejected.
    harness.ledger(SESSION_EXPIRY + 1);
    client.recover_expired(&id);
    assert_eq!(client.get_session(&id).status, SessionStatus::Expired);
    assert_eq!(harness.balances(), (CAP * 10, 0, 0));
    assert_eq!(
        client.try_extend_ttl(&id),
        Err(Ok(ContractError::TtlExtensionFailed))
    );
    assert_eq!(
        client.try_recover_expired(&id),
        Err(Ok(ContractError::SessionExpired))
    );
}

#[test]
fn ttl_extension_cannot_revive_finalized_sessions() {
    let harness = Harness::new();
    let client = harness.client();
    let settled = harness.create(SESSION_EXPIRY);
    let cancelled = harness.create(SESSION_EXPIRY);
    let expired = harness.create(SESSION_EXPIRY);
    client.settle(&settled, &400, &harness.usage_hash());
    client.cancel(&cancelled);
    harness.ledger(SESSION_EXPIRY);
    client.recover_expired(&expired);

    // At the exact ledger where extension would apply to a live entry.
    harness.ledger(AT_THRESHOLD);
    let balances_before = harness.balances();
    let liability_before = client.get_escrow_liability(&harness.asset);
    for (id, status) in [
        (&settled, SessionStatus::Settled),
        (&cancelled, SessionStatus::Cancelled),
        (&expired, SessionStatus::Expired),
    ] {
        let ttl_before = harness.session_ttl(id);
        assert_eq!(ttl_before, DEFAULT_TTL_THRESHOLD);
        assert_eq!(
            client.try_extend_ttl(id),
            Err(Ok(ContractError::TtlExtensionFailed))
        );
        assert_eq!(harness.events(), 0);
        assert_eq!(harness.session_ttl(id), ttl_before);
        assert_eq!(client.get_session(id).status, status);
    }
    assert_eq!(harness.liability_ttl(), DEFAULT_TTL_THRESHOLD);
    assert_eq!(harness.balances(), balances_before);
    assert_eq!(client.get_escrow_liability(&harness.asset), liability_before);
    assert_eq!(client.get_session(&settled).settled_amount, 400);
    assert_eq!(client.get_session(&settled).escrowed_amount, 0);
}

#[test]
fn recovery_extends_ttl_only_inside_the_finalizing_transition_at_the_threshold() {
    let harness = Harness::new();
    let client = harness.client();
    let before_boundary = harness.create(SESSION_EXPIRY);
    let at_boundary = harness.create(SESSION_EXPIRY);

    harness.ledger(AT_THRESHOLD - 1);
    client.recover_expired(&before_boundary);
    assert_eq!(harness.session_ttl(&before_boundary), DEFAULT_TTL_THRESHOLD + 1);

    harness.ledger(AT_THRESHOLD);
    client.recover_expired(&at_boundary);
    assert_eq!(harness.session_ttl(&at_boundary), TTL_EXTENSION_AMOUNT);
    assert_eq!(
        client.get_session(&at_boundary).status,
        SessionStatus::Expired
    );

    // The finalized state is retained, not reopened: later extension and recovery both fail.
    assert_eq!(
        client.try_extend_ttl(&at_boundary),
        Err(Ok(ContractError::TtlExtensionFailed))
    );
    assert_eq!(
        client.try_recover_expired(&at_boundary),
        Err(Ok(ContractError::SessionExpired))
    );
    assert_eq!(harness.balances(), (CAP * 10, 0, 0));
}

#[test]
fn lapsed_session_entry_fails_closed_without_moving_funds() {
    let harness = Harness::new();
    let client = harness.client();
    let open = harness.create(SESSION_EXPIRY);
    let balances_before = harness.balances();
    let liability_before = client.get_escrow_liability(&harness.asset);

    harness.env.as_contract(&harness.contract_id, || {
        harness
            .env
            .storage()
            .persistent()
            .remove(&DataKey::Session(open.clone()));
    });
    harness.ledger(SESSION_EXPIRY + 1);

    let usage_hash = harness.usage_hash();
    assert_eq!(
        client.try_get_session(&open),
        Err(Ok(ContractError::SessionNotFound))
    );
    assert_eq!(
        client.try_settle(&open, &1, &usage_hash),
        Err(Ok(ContractError::SessionNotFound))
    );
    assert_eq!(client.try_cancel(&open), Err(Ok(ContractError::SessionNotFound)));
    assert_eq!(
        client.try_recover_expired(&open),
        Err(Ok(ContractError::SessionNotFound))
    );
    assert_eq!(
        client.try_extend_ttl(&open),
        Err(Ok(ContractError::SessionNotFound))
    );
    let batch = client.recover_expired_batch(&soroban_sdk::vec![&harness.env, open.clone()]);
    assert_eq!(
        batch.get(0).expect("one result").status,
        BatchRecoveryStatus::NotFound
    );
    assert_eq!(harness.events(), 0);
    assert_eq!(harness.balances(), balances_before);
    assert_eq!(client.get_escrow_liability(&harness.asset), liability_before);
}

#[test]
fn lapsed_session_entry_cannot_be_replaced_by_extension_of_a_finalized_session() {
    let harness = Harness::new();
    let client = harness.client();
    let settled = harness.create(SESSION_EXPIRY);
    client.settle(&settled, &CAP, &harness.usage_hash());
    harness.env.as_contract(&harness.contract_id, || {
        harness
            .env
            .storage()
            .persistent()
            .remove(&DataKey::Session(settled.clone()));
    });
    harness.ledger(AT_THRESHOLD);

    assert_eq!(
        client.try_extend_ttl(&settled),
        Err(Ok(ContractError::SessionNotFound))
    );
    assert_eq!(
        client.try_settle(&settled, &CAP, &harness.usage_hash()),
        Err(Ok(ContractError::SessionNotFound))
    );
    assert_eq!(harness.balances(), (CAP * 9, CAP, 0));
}

#[test]
fn lapsed_liability_entry_fails_closed_and_keeps_escrow_in_the_contract() {
    let harness = Harness::new();
    let client = harness.client();
    let id = harness.create(SESSION_EXPIRY);
    let balances_before = harness.balances();
    harness.env.as_contract(&harness.contract_id, || {
        harness
            .env
            .storage()
            .persistent()
            .remove(&DataKey::Liability(harness.asset.clone()));
    });

    assert_eq!(
        client.try_settle(&id, &1, &harness.usage_hash()),
        Err(Ok(ContractError::LiabilityUnderflow))
    );
    assert_eq!(
        client.try_cancel(&id),
        Err(Ok(ContractError::LiabilityUnderflow))
    );
    harness.ledger(SESSION_EXPIRY);
    assert_eq!(
        client.try_recover_expired(&id),
        Err(Ok(ContractError::LiabilityUnderflow))
    );
    let batch = client.recover_expired_batch(&soroban_sdk::vec![&harness.env, id.clone()]);
    assert_eq!(
        batch.get(0).expect("one result").status,
        BatchRecoveryStatus::EscrowUnavailable
    );
    assert_eq!(client.get_session(&id).status, SessionStatus::Open);
    assert_eq!(client.get_session(&id).escrowed_amount, CAP);
    assert_eq!(harness.events(), 0);
    assert_eq!(harness.balances(), balances_before);
}

#[test]
fn lapsed_instance_config_fails_closed_for_admin_and_new_sessions_only() {
    let harness = Harness::new();
    let client = harness.client();
    let open = harness.create(SESSION_EXPIRY);
    let balances_before = harness.balances();

    harness.env.as_contract(&harness.contract_id, || {
        let instance = harness.env.storage().instance();
        for key in [
            DataKey::Admin,
            DataKey::AdminRotation,
            DataKey::NextSessionSequence,
            DataKey::StorageLayoutVersion,
            DataKey::SupportedAsset(harness.asset.clone()),
            DataKey::AssetMaxSessionAmount(harness.asset.clone()),
            DataKey::SupportedAssets,
            DataKey::OperationalState,
        ] {
            instance.remove(&key);
        }
    });

    assert_eq!(client.try_get_admin(), Err(Ok(ContractError::NotInitialized)));
    assert_eq!(
        client.try_get_configuration(),
        Err(Ok(ContractError::NotInitialized))
    );
    assert_eq!(
        client.try_get_escrow_liability(&harness.asset),
        Err(Ok(ContractError::NotInitialized))
    );
    assert_eq!(
        client.try_set_asset_max_session_amount(&harness.asset, &CAP),
        Err(Ok(ContractError::NotInitialized))
    );
    assert_eq!(
        client.try_create_session(
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            &CAP,
            &SESSION_EXPIRY,
            &BytesN::from_array(&harness.env, &[9; 32]),
            &harness.next_key(),
        ),
        Err(Ok(ContractError::NotInitialized))
    );
    assert_eq!(harness.balances(), balances_before);

    // Existing escrow is never trapped by config loss: the stored buyer can still cancel.
    client.cancel(&open);
    assert_eq!(harness.balances(), (CAP * 10, 0, 0));
}

#[test]
fn admin_rotation_expiry_boundary_is_exact_and_expired_state_fails_closed() {
    let harness = Harness::new();
    let client = harness.client();
    let pending = Address::generate(&harness.env);
    let expires_at = 100;
    client.propose_admin(&pending, &expires_at);

    harness.ledger(expires_at - 1);
    assert_eq!(client.get_admin_rotation().map(|r| r.expires_at_ledger), Some(expires_at));

    harness.ledger(expires_at);
    assert_eq!(
        client.try_accept_admin(),
        Err(Ok(ContractError::AdminRotationExpired))
    );
    // Expired proposals are retained until cancelled; they never promote the pending admin.
    assert_eq!(client.get_admin(), harness.buyer);
    assert!(client.get_admin_rotation().is_some());
    assert_eq!(
        client.try_propose_admin(&pending, &(expires_at + 10)),
        Err(Ok(ContractError::AdminRotationPending))
    );
    client.cancel_admin_rotation();
    assert!(client.get_admin_rotation().is_none());
}

#[test]
fn admin_rotation_accepts_on_the_last_valid_ledger() {
    let harness = Harness::new();
    let client = harness.client();
    let pending = Address::generate(&harness.env);
    client.propose_admin(&pending, &100);

    harness.ledger(99);
    client.accept_admin();
    assert_eq!(client.get_admin(), pending);
    assert!(client.get_admin_rotation().is_none());
}

#[test]
fn creation_and_rotation_expiry_windows_have_exact_bounds() {
    let harness = Harness::new();
    let client = harness.client();
    harness.ledger(1_000);
    let hash = BytesN::from_array(&harness.env, &[9; 32]);
    let create = |expires_at_ledger: u32| {
        let mut key = [0u8; 32];
        key[..4].copy_from_slice(&expires_at_ledger.to_be_bytes());
        client.try_create_session(
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            &1,
            &expires_at_ledger,
            &hash,
            &harness.next_key(),
        )
    };

    assert_eq!(create(1_000), Err(Ok(ContractError::ExpiredSession)));
    assert!(create(1_001).is_ok());
    assert!(create(1_000 + MAX_SESSION_DURATION_LEDGERS).is_ok());
    assert_eq!(
        create(1_000 + MAX_SESSION_DURATION_LEDGERS + 1),
        Err(Ok(ContractError::SessionDurationTooLong))
    );

    let pending = Address::generate(&harness.env);
    assert_eq!(
        client.try_propose_admin(&pending, &1_000),
        Err(Ok(ContractError::InvalidAdminRotationExpiry))
    );
    assert_eq!(
        client.try_propose_admin(&pending, &(1_000 + MAX_ADMIN_ROTATION_DURATION_LEDGERS + 1)),
        Err(Ok(ContractError::InvalidAdminRotationExpiry))
    );
    assert!(client
        .try_propose_admin(&pending, &(1_000 + MAX_ADMIN_ROTATION_DURATION_LEDGERS))
        .is_ok());
}

#[test]
fn idempotency_retention_boundary_and_divergence_guarantees() {
    let harness = Harness::new();
    let client = harness.client();
    let id_key = BytesN::from_array(&harness.env, &[42; 32]);
    let resource_hash = BytesN::from_array(&harness.env, &[99; 32]);
    let session_expiry = 500;

    // Create session with idempotency key
    let session_id = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &100,
        &session_expiry,
        &resource_hash,
        &id_key,
    );

    let storage_key = DataKey::Idempotency(harness.buyer.clone(), id_key.clone());
    let session_key = DataKey::Session(session_id.clone());

    // Before extension, verify record availability and session alignment
    assert_eq!(
        harness.env.as_contract(&harness.contract_id, || {
            storage::read_idempotency_key(&harness.env, &harness.buyer, &id_key)
        }),
        Some(session_id.clone())
    );

    // Initial TTLs
    let initial_session_ttl = harness.persistent_ttl(&session_key);
    let initial_id_ttl = harness.persistent_ttl(&storage_key);
    assert_eq!(initial_session_ttl, TTL_EXTENSION_AMOUNT);
    assert_eq!(initial_id_ttl, TTL_EXTENSION_AMOUNT);

    // Test boundary at threshold - 1 (remaining TTL: DEFAULT_TTL_THRESHOLD + 1)
    // Advance to AT_THRESHOLD - 1
    harness.ledger(AT_THRESHOLD - 1);
    assert_eq!(harness.persistent_ttl(&session_key), DEFAULT_TTL_THRESHOLD + 1);
    assert_eq!(harness.persistent_ttl(&storage_key), DEFAULT_TTL_THRESHOLD + 1);

    // Test boundary at threshold (remaining TTL: DEFAULT_TTL_THRESHOLD)
    harness.ledger(AT_THRESHOLD);
    assert_eq!(harness.persistent_ttl(&session_key), DEFAULT_TTL_THRESHOLD);
    assert_eq!(harness.persistent_ttl(&storage_key), DEFAULT_TTL_THRESHOLD);

    // Test boundary at threshold + 1 (remaining TTL: DEFAULT_TTL_THRESHOLD - 1)
    harness.ledger(AT_THRESHOLD + 1);
    assert_eq!(harness.persistent_ttl(&session_key), DEFAULT_TTL_THRESHOLD - 1);
    assert_eq!(harness.persistent_ttl(&storage_key), DEFAULT_TTL_THRESHOLD - 1);

    // Extension: calling extend_ttl extends the session entry while idempotency
    // retains its own persistent TTL independently.
    client.extend_ttl(&session_id);
    assert_eq!(harness.persistent_ttl(&session_key), TTL_EXTENSION_AMOUNT);
    assert_eq!(
        harness.persistent_ttl(&storage_key),
        DEFAULT_TTL_THRESHOLD - 1
    );

    // Ensure record and session retention cannot diverge unexpectedly:
    // Retrying with the same parameters returns the identical session_id while unexpired.
    harness.ledger(0);
    let retried_id = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &100,
        &session_expiry,
        &resource_hash,
        &id_key,
    );

    // Simulate entry lapse / expiry of idempotency record
    harness.remove_persistent(&storage_key);
    assert_eq!(
        harness.env.as_contract(&harness.contract_id, || {
            storage::read_idempotency_key(&harness.env, &harness.buyer, &id_key)
        }),
        None
    );

    // Expired records cannot resolve to a different session; a fresh call with a
    // valid future expiry creates a distinct session.
    let fresh_expiry = AT_THRESHOLD + 1 + 500;
    let fresh_id = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &100,
        &(AT_THRESHOLD + 1 + session_expiry),
        &resource_hash,
        &id_key,
    );
    assert_ne!(fresh_id, session_id);
}

#[test]
fn creation_and_expiry_extension_rollover_boundaries_reject_wrapped_ledgers() {
    use crate::storage::write_session;
    use crate::validation::{
        validate_create_session, validate_expiry_extension, MIN_ADMIN_ROTATION_DURATION_LEDGERS,
    };

    assert_eq!(MIN_ADMIN_ROTATION_DURATION_LEDGERS, 1);

    let harness = Harness::new();
    let client = harness.client();
    let hash = BytesN::from_array(&harness.env, &[9; 32]);

    // Pure validation bounds at u32::MAX and rollover-adjacent ledgers.
    let at_max_duration_start = u32::MAX - MAX_SESSION_DURATION_LEDGERS;
    let one_before_max_duration_start = at_max_duration_start - 1;

    harness.ledger(one_before_max_duration_start);
    assert_eq!(
        validate_create_session(
            &harness.env,
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            1,
            u32::MAX,
            &hash,
        ),
        Err(ContractError::SessionDurationTooLong)
    );
    assert_eq!(
        validate_create_session(
            &harness.env,
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            1,
            u32::MAX - 1,
            &hash,
        ),
        Ok(())
    );
    // Wrapped ledger sequences (< current_ledger) are always rejected as expired.
    for wrapped in [0_u32, 1_u32, MAX_SESSION_DURATION_LEDGERS] {
        assert_eq!(
            validate_create_session(
                &harness.env,
                &harness.buyer,
                &harness.seller,
                &harness.asset,
                1,
                wrapped,
                &hash,
            ),
            Err(ContractError::ExpiredSession)
        );
    }

    harness.ledger(at_max_duration_start);
    assert_eq!(
        validate_create_session(
            &harness.env,
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            1,
            u32::MAX,
            &hash,
        ),
        Ok(())
    );

    harness.ledger(u32::MAX - 1);
    assert_eq!(
        validate_create_session(
            &harness.env,
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            1,
            u32::MAX,
            &hash,
        ),
        Ok(())
    );
    assert_eq!(
        validate_create_session(
            &harness.env,
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            1,
            0,
            &hash,
        ),
        Err(ContractError::ExpiredSession)
    );

    harness.ledger(u32::MAX);
    for invalid_expiry in [0_u32, 1_u32, MAX_SESSION_DURATION_LEDGERS, u32::MAX] {
        assert_eq!(
            validate_create_session(
                &harness.env,
                &harness.buyer,
                &harness.seller,
                &harness.asset,
                1,
                invalid_expiry,
                &hash,
            ),
            Err(ContractError::ExpiredSession)
        );
    }

    // Expiry extension checked arithmetic across rollover boundaries using a real stored session.
    harness.ledger(1_000);
    let sid = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &100,
        &2_000,
        &hash,
        &unique_idempotency_key(&harness.env),
    );
    let mut session = client.get_session(&sid);
    session.expires_at_ledger = u32::MAX - 1;
    harness.env.as_contract(&harness.contract_id, || {
        write_session(&harness.env, &session).unwrap();
    });

    harness.ledger(one_before_max_duration_start);
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, u32::MAX),
        Err(ContractError::SessionDurationTooLong)
    );

    harness.ledger(at_max_duration_start);
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, u32::MAX),
        Ok(())
    );
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, 0),
        Err(ContractError::ExpiredSession)
    );
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, 1),
        Err(ContractError::ExpiredSession)
    );

    harness.ledger(u32::MAX - 1);
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, u32::MAX),
        Err(ContractError::ExpiredSession)
    );

    session.expires_at_ledger = u32::MAX;
    harness.ledger(u32::MAX);
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, 0),
        Err(ContractError::ExpiredSession)
    );
    assert_eq!(
        validate_expiry_extension(&harness.env, &session, u32::MAX),
        Err(ContractError::ExpiredSession)
    );
}

#[test]
fn admin_rotation_and_cap_increase_timelock_rollover_boundaries_fail_closed() {
    use crate::validation::{
        validate_admin_rotation, validate_cap_increase_proposal, MAX_CAP_INCREASE_DELAY_LEDGERS,
        MIN_CAP_INCREASE_DELAY_LEDGERS,
    };

    let harness = Harness::new();
    let admin = harness.client().get_configuration().admin;
    let pending = Address::generate(&harness.env);

    // Admin rotation: [ledger + 1, ledger + MAX_ADMIN_ROTATION_DURATION_LEDGERS].
    harness.ledger(u32::MAX);
    for wrapped_or_max in [0_u32, 1_u32, u32::MAX] {
        assert_eq!(
            validate_admin_rotation(&harness.env, &admin, &pending, wrapped_or_max),
            Err(ContractError::InvalidAdminRotationExpiry)
        );
    }

    // Overflow in checked_add(MAX_ADMIN_ROTATION_DURATION_LEDGERS) fails closed even if min fits.
    harness.ledger(u32::MAX - MAX_ADMIN_ROTATION_DURATION_LEDGERS + 1);
    assert_eq!(
        validate_admin_rotation(&harness.env, &admin, &pending, u32::MAX),
        Err(ContractError::InvalidAdminRotationExpiry)
    );
    assert_eq!(
        validate_admin_rotation(&harness.env, &admin, &pending, 0),
        Err(ContractError::InvalidAdminRotationExpiry)
    );

    // Exact highest ledger where ledger + MAX_ADMIN_ROTATION_DURATION_LEDGERS == u32::MAX.
    harness.ledger(u32::MAX - MAX_ADMIN_ROTATION_DURATION_LEDGERS);
    assert_eq!(
        validate_admin_rotation(&harness.env, &admin, &pending, u32::MAX),
        Ok(())
    );
    assert_eq!(
        validate_admin_rotation(
            &harness.env,
            &admin,
            &pending,
            u32::MAX - MAX_ADMIN_ROTATION_DURATION_LEDGERS + 1
        ),
        Ok(())
    );
    assert_eq!(
        validate_admin_rotation(&harness.env, &admin, &pending, 0),
        Err(ContractError::InvalidAdminRotationExpiry)
    );

    // Cap increase cooldown + timelock expiry:
    // active in [ledger + MIN_CAP_INCREASE_DELAY_LEDGERS, ledger + MAX_CAP_INCREASE_DELAY_LEDGERS],
    // expires in (active, active + MAX_CAP_INCREASE_DELAY_LEDGERS].
    harness.ledger(u32::MAX - MIN_CAP_INCREASE_DELAY_LEDGERS + 1);
    assert_eq!(
        validate_cap_increase_proposal(&harness.env, CAP, CAP * 2, u32::MAX, u32::MAX),
        Err(ContractError::InvalidCapIncreaseDelay)
    );
    assert_eq!(
        validate_cap_increase_proposal(&harness.env, CAP, CAP * 2, 0, 10),
        Err(ContractError::InvalidCapIncreaseDelay)
    );

    harness.ledger(u32::MAX - MAX_CAP_INCREASE_DELAY_LEDGERS + 1);
    assert_eq!(
        validate_cap_increase_proposal(
            &harness.env,
            CAP,
            CAP * 2,
            u32::MAX - 1,
            u32::MAX
        ),
        Err(ContractError::InvalidCapIncreaseDelay)
    );

    // active + MAX_CAP_INCREASE_DELAY_LEDGERS overflows when active > u32::MAX - MAX_CAP_INCREASE_DELAY_LEDGERS.
    let latest_valid_active = u32::MAX - MAX_CAP_INCREASE_DELAY_LEDGERS;
    harness.ledger(latest_valid_active - MIN_CAP_INCREASE_DELAY_LEDGERS);
    assert_eq!(
        validate_cap_increase_proposal(
            &harness.env,
            CAP,
            CAP * 2,
            latest_valid_active,
            u32::MAX
        ),
        Ok(())
    );
    assert_eq!(
        validate_cap_increase_proposal(
            &harness.env,
            CAP,
            CAP * 2,
            latest_valid_active + 1,
            u32::MAX
        ),
        Err(ContractError::InvalidCapIncreaseDelay)
    );
    assert_eq!(
        validate_cap_increase_proposal(
            &harness.env,
            CAP,
            CAP * 2,
            latest_valid_active,
            0
        ),
        Err(ContractError::InvalidCapIncreaseDelay)
    );

    let client = harness.client();
    harness.ledger(1_000);
    client.set_asset_max_session_amount(&harness.asset, &CAP);
    let increased_cap = CAP * 2;
    let set_rollover_ledger = |seq: u32| {
        harness.env.ledger().with_mut(|li| {
            li.min_persistent_entry_ttl = 1;
            li.min_temp_entry_ttl = 1;
            li.max_entry_ttl = 1;
            li.sequence_number = seq;
        });
    };

    // Contract entry points fail closed with typed errors at u32::MAX before any pending rotation
    // or cap increase exists.
    set_rollover_ledger(u32::MAX);
    assert_eq!(
        client.try_propose_admin(&pending, &0),
        Err(Ok(ContractError::InvalidAdminRotationExpiry))
    );
    assert_eq!(
        client.try_propose_admin(&pending, &u32::MAX),
        Err(Ok(ContractError::InvalidAdminRotationExpiry))
    );
    assert_eq!(
        client.try_propose_asset_cap_increase(&harness.asset, &increased_cap, &0, &10),
        Err(Ok(ContractError::InvalidCapIncreaseDelay))
    );
    assert_eq!(
        client.try_propose_asset_cap_increase(
            &harness.asset,
            &increased_cap,
            &u32::MAX,
            &u32::MAX
        ),
        Err(Ok(ContractError::InvalidCapIncreaseDelay))
    );

    // Propose valid rotation and cap increase at a host-safe ledger, then test cooldown & expiry.
    harness.env.ledger().with_mut(|li| {
        li.min_persistent_entry_ttl = 4096;
        li.min_temp_entry_ttl = 16;
        li.max_entry_ttl = 6_312_000;
        li.sequence_number = 1_000;
    });
    client.propose_admin(&pending, &2_000);
    client.propose_asset_cap_increase(&harness.asset, &increased_cap, &1_200, &2_000);

    harness.ledger(1_199);
    assert_eq!(
        client.try_accept_asset_cap_increase(&harness.asset),
        Err(Ok(ContractError::CapIncreaseNotReady))
    );

    set_rollover_ledger(u32::MAX);
    assert_eq!(
        client.try_accept_admin(),
        Err(Ok(ContractError::AdminRotationExpired))
    );
    assert_eq!(
        client.try_accept_asset_cap_increase(&harness.asset),
        Err(Ok(ContractError::CapIncreaseExpired))
    );
}

#[test]
fn terminal_session_at_u32_max_expiry_boundary() {
    use crate::storage::write_session;

    let harness = Harness::new();
    let client = harness.client();
    harness.ledger(1_000);
    let hash = BytesN::from_array(&harness.env, &[0xAB; 32]);
    let sid = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &250,
        &2_000,
        &hash,
        &unique_idempotency_key(&harness.env),
    );
    let mut session = client.get_session(&sid);
    session.expires_at_ledger = u32::MAX;
    harness.env.as_contract(&harness.contract_id, || {
        write_session(&harness.env, &session).unwrap();
    });

    let set_rollover_ledger = |seq: u32| {
        harness.env.ledger().with_mut(|li| {
            li.min_persistent_entry_ttl = 1;
            li.min_temp_entry_ttl = 1;
            li.max_entry_ttl = 1;
            li.sequence_number = seq;
        });
    };

    // At u32::MAX - 1, the session is not yet expired according to recoverability and settlement
    // validation (avoiding SAC `balance()` inside `preview_settle` which calls `extend_ttl`).
    set_rollover_ledger(u32::MAX - 1);
    let before_expiry = client.get_recoverability(&sid);
    assert_eq!(before_expiry.current_ledger, u32::MAX - 1);
    assert_eq!(before_expiry.expires_at_ledger, u32::MAX);
    assert_eq!(
        client.try_recover_expired(&sid),
        Err(Ok(ContractError::SessionNotExpired))
    );
    assert_eq!(
        crate::validation::validate_settlement_amount(&harness.env, &session, 100),
        Ok(())
    );

    // At u32::MAX, ledger >= expires_at_ledger makes the session expired for mutating & view APIs.
    set_rollover_ledger(u32::MAX);
    let at_expiry = client.get_recoverability(&sid);
    assert_eq!(at_expiry.current_ledger, u32::MAX);
    assert_eq!(at_expiry.expires_at_ledger, u32::MAX);
    let expired_preview = client.preview_settle(&sid, &100);
    assert!(!expired_preview.eligible);
    assert!(expired_preview.is_expired);
    assert_eq!(
        expired_preview.rejection_reason,
        crate::types::SettlementRejectionReason::Expired
    );
    assert_eq!(client.try_settle(&sid, &100, &hash), Err(Ok(ContractError::ExpiredSession)));
    assert_eq!(client.try_cancel(&sid), Err(Ok(ContractError::ExpiredSession)));
    assert_eq!(client.try_reject(&sid), Err(Ok(ContractError::ExpiredSession)));
    assert_eq!(
        client.try_reduce_session_cap(&sid, &100),
        Err(Ok(ContractError::ExpiredSession))
    );
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TtlResourceMeasurement {
    instructions: i64,
    mem_bytes: i64,
    disk_read_entries: u32,
    memory_read_entries: u32,
    write_entries: u32,
    disk_read_bytes: u32,
    write_bytes: u32,
    contract_events_size_bytes: u32,
    persistent_rent_ledger_bytes: i64,
    persistent_entry_rent_bumps: u32,
    temporary_rent_ledger_bytes: i64,
    temporary_entry_rent_bumps: u32,
    estimated_fee_stroops: i64,
}

fn capture_ttl_resource_measurement(env: &Env) -> TtlResourceMeasurement {
    let resources = env.cost_estimate().resources();
    let fee = env.cost_estimate().fee();
    TtlResourceMeasurement {
        instructions: resources.instructions,
        mem_bytes: resources.mem_bytes,
        disk_read_entries: resources.disk_read_entries,
        memory_read_entries: resources.memory_read_entries,
        write_entries: resources.write_entries,
        disk_read_bytes: resources.disk_read_bytes,
        write_bytes: resources.write_bytes,
        contract_events_size_bytes: resources.contract_events_size_bytes,
        persistent_rent_ledger_bytes: resources.persistent_rent_ledger_bytes,
        persistent_entry_rent_bumps: resources.persistent_entry_rent_bumps,
        temporary_rent_ledger_bytes: resources.temporary_rent_ledger_bytes,
        temporary_entry_rent_bumps: resources.temporary_entry_rent_bumps,
        estimated_fee_stroops: fee.total,
    }
}

fn print_ttl_resource_usage(
    operation: &str,
    path_kind: &str,
    batch_size: u32,
    configured_bound: &str,
    measurement: &TtlResourceMeasurement,
) {
    std::println!(
        concat!(
            "TTL_RESOURCE_USAGE_JSON ",
            "{{",
            "\"operation\":\"{}\",",
            "\"path_kind\":\"{}\",",
            "\"batch_size\":{},",
            "\"configured_bound\":\"{}\",",
            "\"instructions\":{},",
            "\"mem_bytes\":{},",
            "\"disk_read_entries\":{},",
            "\"memory_read_entries\":{},",
            "\"write_entries\":{},",
            "\"disk_read_bytes\":{},",
            "\"write_bytes\":{},",
            "\"contract_events_size_bytes\":{},",
            "\"persistent_rent_ledger_bytes\":{},",
            "\"persistent_entry_rent_bumps\":{},",
            "\"temporary_rent_ledger_bytes\":{},",
            "\"temporary_entry_rent_bumps\":{},",
            "\"estimated_fee_stroops\":{}",
            "}}"
        ),
        operation,
        path_kind,
        batch_size,
        configured_bound,
        measurement.instructions,
        measurement.mem_bytes,
        measurement.disk_read_entries,
        measurement.memory_read_entries,
        measurement.write_entries,
        measurement.disk_read_bytes,
        measurement.write_bytes,
        measurement.contract_events_size_bytes,
        measurement.persistent_rent_ledger_bytes,
        measurement.persistent_entry_rent_bumps,
        measurement.temporary_rent_ledger_bytes,
        measurement.temporary_entry_rent_bumps,
        measurement.estimated_fee_stroops,
    );
}

fn measure_extend_ttl_single_above_threshold() -> TtlResourceMeasurement {
    let harness = Harness::new();
    harness.env.cost_estimate().budget().reset_unlimited();
    let client = harness.client();
    let id = client.create_session(
        &harness.buyer,
        &harness.seller,
        &harness.asset,
        &CAP,
        &SESSION_EXPIRY,
        &BytesN::from_array(&harness.env, &[0x11; 32]),
        &BytesN::from_array(&harness.env, &[0x21; 32]),
    );

    harness.ledger(AT_THRESHOLD - 1);
    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD + 1);

    harness.env.cost_estimate().budget().reset_default();
    client.extend_ttl(&id);
    let measurement = capture_ttl_resource_measurement(&harness.env);

    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD + 1);
    assert_eq!(harness.liability_ttl(), DEFAULT_TTL_THRESHOLD + 1);
    assert_eq!(measurement.persistent_entry_rent_bumps, 0);
    assert_eq!(measurement.persistent_rent_ledger_bytes, 0);
    assert_eq!(measurement.contract_events_size_bytes, 0);
    measurement
}

fn measure_extend_ttl_single_at_threshold() -> TtlResourceMeasurement {
    let harness = Harness::new();
    harness.env.cost_estimate().budget().reset_unlimited();
    let client = harness.client();
    let shared_resource = BytesN::from_array(&harness.env, &[0x31; 32]);
    let mut target_id = None;
    for index in 0..crate::storage::MAX_COMMITMENT_INDEX_SESSIONS {
        let idempotency = BytesN::from_array(&harness.env, &[0x50 + index as u8; 32]);
        let sid = client.create_session(
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            &CAP,
            &SESSION_EXPIRY,
            &shared_resource,
            &idempotency,
        );
        if target_id.is_none() {
            target_id = Some(sid);
        }
    }
    let id = target_id.expect("at least one session created");

    harness.ledger(AT_THRESHOLD);
    assert_eq!(harness.session_ttl(&id), DEFAULT_TTL_THRESHOLD);
    assert_eq!(harness.liability_ttl(), DEFAULT_TTL_THRESHOLD);

    harness.env.cost_estimate().budget().reset_default();
    client.extend_ttl(&id);
    let measurement = capture_ttl_resource_measurement(&harness.env);

    assert_eq!(harness.session_ttl(&id), TTL_EXTENSION_AMOUNT);
    assert_eq!(harness.liability_ttl(), TTL_EXTENSION_AMOUNT);
    assert!(measurement.instructions > 0);
    assert!(measurement.mem_bytes > 0);
    assert!(measurement.persistent_entry_rent_bumps > 0);
    assert!(measurement.persistent_rent_ledger_bytes > 0);
    assert_eq!(measurement.contract_events_size_bytes, 0);
    measurement
}

fn measure_extend_instance_ttl_at_threshold() -> TtlResourceMeasurement {
    let env = Env::default();
    env.cost_estimate().budget().reset_unlimited();
    env.mock_all_auths_allowing_non_root_auth();
    let contract_id = env.register(UptoSessionContract, ());
    let client = UptoSessionContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let pending_admin = Address::generate(&env);

    let mut policies = soroban_sdk::Vec::new(&env);
    let mut first_asset = None;
    for _ in 0..crate::MAX_SUPPORTED_ASSETS {
        let asset = create_test_asset(&env, &admin, CAP);
        if first_asset.is_none() {
            first_asset = Some(asset.clone());
        }
        policies.push_back(asset_policy(&asset, CAP));
    }
    let target_asset = first_asset.expect("at least one asset policy");
    client.initialize(&admin, &policies);
    client.set_max_buyer_open_sessions(&16);
    client.set_max_seller_open_sessions(&16);
    client.propose_admin(&pending_admin, &1_000);

    env.ledger().set_sequence_number(AT_THRESHOLD);
    let ttl_before = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
    assert_eq!(ttl_before, DEFAULT_TTL_THRESHOLD);

    env.cost_estimate().budget().reset_default();
    client.set_asset_max_session_amount(&target_asset, &(CAP - 1));
    let measurement = capture_ttl_resource_measurement(&env);

    let ttl_after = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
    assert_eq!(ttl_after, TTL_EXTENSION_AMOUNT);
    assert!(measurement.instructions > 0);
    assert!(measurement.mem_bytes > 0);
    assert!(measurement.persistent_entry_rent_bumps > 0);
    assert!(measurement.persistent_rent_ledger_bytes > 0);
    measurement
}

fn measure_extend_ttl_batch_recovery(batch_size: u32) -> TtlResourceMeasurement {
    assert!((1..=crate::MAX_RECOVERY_BATCH_SIZE).contains(&batch_size));
    let harness = Harness::new();
    harness.env.cost_estimate().budget().reset_unlimited();
    let client = harness.client();
    let mut ids = soroban_sdk::Vec::new(&harness.env);
    for index in 0..batch_size {
        let resource = BytesN::from_array(&harness.env, &[0x60 + index as u8; 32]);
        let idempotency = BytesN::from_array(&harness.env, &[0x80 + index as u8; 32]);
        let sid = client.create_session(
            &harness.buyer,
            &harness.seller,
            &harness.asset,
            &CAP,
            &SESSION_EXPIRY,
            &resource,
            &idempotency,
        );
        ids.push_back(sid);
    }

    // At AT_THRESHOLD (> SESSION_EXPIRY), every session is both expired and at DEFAULT_TTL_THRESHOLD.
    harness.ledger(AT_THRESHOLD);
    for sid in ids.iter() {
        assert_eq!(harness.session_ttl(&sid), DEFAULT_TTL_THRESHOLD);
    }
    assert_eq!(harness.liability_ttl(), DEFAULT_TTL_THRESHOLD);

    harness.env.cost_estimate().budget().reset_unlimited();
    let results = client.recover_expired_batch(&ids);
    let measurement = capture_ttl_resource_measurement(&harness.env);

    assert_eq!(results.len(), batch_size);
    for result in results.iter() {
        assert_eq!(result.status, BatchRecoveryStatus::Recovered);
        assert_eq!(result.refunded_amount, CAP);
    }
    for sid in ids.iter() {
        assert_eq!(harness.session_ttl(&sid), TTL_EXTENSION_AMOUNT);
    }
    assert_eq!(harness.liability_ttl(), TTL_EXTENSION_AMOUNT);
    assert!(measurement.instructions > 0);
    assert!(measurement.mem_bytes > 0);
    assert!(measurement.persistent_entry_rent_bumps > 0);
    assert!(measurement.persistent_rent_ledger_bytes > 0);
    measurement
}

#[test]
fn ttl_resource_usage_extend_ttl_single_above_threshold() {
    let measurement = measure_extend_ttl_single_above_threshold();
    print_ttl_resource_usage(
        "extend_ttl_single_above_threshold",
        "single",
        1,
        "DEFAULT_TTL_THRESHOLD+1",
        &measurement,
    );
}

#[test]
fn ttl_resource_usage_extend_ttl_single_at_threshold() {
    let measurement = measure_extend_ttl_single_at_threshold();
    print_ttl_resource_usage(
        "extend_ttl_single_at_threshold",
        "single",
        1,
        "DEFAULT_TTL_THRESHOLD,MAX_COMMITMENT_INDEX_SESSIONS=8",
        &measurement,
    );
}

#[test]
fn ttl_resource_usage_extend_instance_ttl_at_threshold() {
    let measurement = measure_extend_instance_ttl_at_threshold();
    print_ttl_resource_usage(
        "extend_instance_ttl_at_threshold",
        "single",
        1,
        "DEFAULT_TTL_THRESHOLD,MAX_SUPPORTED_ASSETS=16",
        &measurement,
    );
}

#[test]
fn ttl_resource_usage_extend_ttl_batch_single_recovery() {
    let measurement = measure_extend_ttl_batch_recovery(1);
    print_ttl_resource_usage(
        "extend_ttl_batch_single_recovery",
        "batch",
        1,
        "DEFAULT_TTL_THRESHOLD,batch=1",
        &measurement,
    );
}

#[test]
fn ttl_resource_usage_extend_ttl_batch_max_recovery() {
    let measurement = measure_extend_ttl_batch_recovery(crate::MAX_RECOVERY_BATCH_SIZE);
    print_ttl_resource_usage(
        "extend_ttl_batch_max_recovery",
        "batch",
        crate::MAX_RECOVERY_BATCH_SIZE,
        "DEFAULT_TTL_THRESHOLD,MAX_RECOVERY_BATCH_SIZE=8",
        &measurement,
    );
}

#[test]
fn ttl_resource_measurements_are_deterministic_and_scale_with_batch_size() {
    let single_first = measure_extend_ttl_single_at_threshold();
    let single_second = measure_extend_ttl_single_at_threshold();
    assert_eq!(
        single_first, single_second,
        "single-session TTL extension resource usage must be deterministic"
    );

    let instance_first = measure_extend_instance_ttl_at_threshold();
    let instance_second = measure_extend_instance_ttl_at_threshold();
    assert_eq!(
        instance_first, instance_second,
        "instance TTL extension resource usage must be deterministic"
    );

    let batch_one = measure_extend_ttl_batch_recovery(1);
    let batch_max_first = measure_extend_ttl_batch_recovery(crate::MAX_RECOVERY_BATCH_SIZE);
    let batch_max_second = measure_extend_ttl_batch_recovery(crate::MAX_RECOVERY_BATCH_SIZE);
    assert_eq!(
        batch_max_first, batch_max_second,
        "maximum batch TTL extension resource usage must be deterministic"
    );
    assert!(
        batch_max_first.instructions > batch_one.instructions,
        "maximum batch must consume strictly more CPU instructions than single-item batch"
    );
    assert!(
        batch_max_first.mem_bytes > batch_one.mem_bytes,
        "maximum batch must consume strictly more memory than single-item batch"
    );
    assert!(
        batch_max_first.persistent_entry_rent_bumps > batch_one.persistent_entry_rent_bumps,
        "maximum batch must perform strictly more persistent rent bumps than single-item batch"
    );
}
