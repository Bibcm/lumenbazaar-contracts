use crate::{
    ActiveSessionIndexNode, AdminRotation, AssetStatus, ContractError, OperationalState, Session,
};
use soroban_sdk::{contracttype, Address, BytesN, Env, Vec};

pub const STORAGE_LAYOUT_VERSION: u32 = 4;
pub const DEFAULT_TTL_THRESHOLD: u32 = 100_000;
pub const TTL_EXTENSION_AMOUNT: u32 = 1_000_000;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Admin,
    AdminRotation,
    NextSessionSequence,
    Session(BytesN<32>),
    StorageLayoutVersion,
    SupportedAsset(Address),
    AssetMaxSessionAmount(Address),
    SupportedAssets,
    OperationalState,
    Liability(Address),
    ActiveSessionNode(BytesN<32>),
    ActiveSessionHead(Address),
    ActiveSessionTail(Address),
}

pub fn write_storage_layout_version(env: &Env) {
    env.storage()
        .instance()
        .set(&DataKey::StorageLayoutVersion, &STORAGE_LAYOUT_VERSION);
}

pub fn has_admin(env: &Env) -> bool {
    env.storage().instance().has(&DataKey::Admin)
}

pub fn write_admin(env: &Env, admin: &Address) {
    env.storage().instance().set(&DataKey::Admin, admin);
}

pub fn write_admin_rotation(env: &Env, rotation: &AdminRotation) {
    env.storage()
        .instance()
        .set(&DataKey::AdminRotation, rotation);
}

pub fn read_admin_rotation(env: &Env) -> Option<AdminRotation> {
    env.storage().instance().get(&DataKey::AdminRotation)
}

pub fn remove_admin_rotation(env: &Env) {
    env.storage().instance().remove(&DataKey::AdminRotation);
}

pub fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);
}

pub fn write_supported_asset(env: &Env, asset: &Address) {
    env.storage().instance().set(
        &DataKey::SupportedAsset(asset.clone()),
        &AssetStatus::Active,
    );
}

pub fn is_supported_asset(env: &Env, asset: &Address) -> bool {
    read_asset_status(env, asset) == Some(AssetStatus::Active)
}

pub fn read_asset_status(env: &Env, asset: &Address) -> Option<AssetStatus> {
    env.storage()
        .instance()
        .get(&DataKey::SupportedAsset(asset.clone()))
}

pub fn write_asset_status(env: &Env, asset: &Address, status: &AssetStatus) {
    env.storage()
        .instance()
        .set(&DataKey::SupportedAsset(asset.clone()), status);
}

pub fn remove_asset_status(env: &Env, asset: &Address) {
    env.storage()
        .instance()
        .remove(&DataKey::SupportedAsset(asset.clone()));
}

pub fn write_asset_max_session_amount(env: &Env, asset: &Address, amount: i128) {
    env.storage()
        .instance()
        .set(&DataKey::AssetMaxSessionAmount(asset.clone()), &amount);
}

pub fn read_asset_max_session_amount(env: &Env, asset: &Address) -> Option<i128> {
    env.storage()
        .instance()
        .get(&DataKey::AssetMaxSessionAmount(asset.clone()))
}

pub fn write_supported_assets(env: &Env, assets: &Vec<Address>) {
    env.storage()
        .instance()
        .set(&DataKey::SupportedAssets, assets);
}

pub fn read_supported_assets(env: &Env) -> Vec<Address> {
    env.storage()
        .instance()
        .get(&DataKey::SupportedAssets)
        .unwrap_or(Vec::new(env))
}

pub fn write_operational_state(env: &Env, state: &OperationalState) {
    env.storage()
        .instance()
        .set(&DataKey::OperationalState, state);
}

pub fn read_operational_state(env: &Env) -> OperationalState {
    env.storage()
        .instance()
        .get(&DataKey::OperationalState)
        .unwrap_or(OperationalState::Active)
}

pub fn read_liability(env: &Env, asset: &Address) -> i128 {
    env.storage()
        .persistent()
        .get(&DataKey::Liability(asset.clone()))
        .unwrap_or(0)
}

pub fn increase_liability(env: &Env, asset: &Address, amount: i128) -> Result<i128, ContractError> {
    let updated = read_liability(env, asset)
        .checked_add(amount)
        .ok_or(ContractError::LiabilityOverflow)?;
    env.storage()
        .persistent()
        .set(&DataKey::Liability(asset.clone()), &updated);
    Ok(updated)
}

pub fn decrease_liability(env: &Env, asset: &Address, amount: i128) -> Result<i128, ContractError> {
    let updated = read_liability(env, asset)
        .checked_sub(amount)
        .filter(|value| *value >= 0)
        .ok_or(ContractError::LiabilityUnderflow)?;
    env.storage()
        .persistent()
        .set(&DataKey::Liability(asset.clone()), &updated);
    Ok(updated)
}

pub fn read_admin(env: &Env) -> Option<Address> {
    env.storage().instance().get(&DataKey::Admin)
}

pub fn read_storage_layout_version(env: &Env) -> Option<u32> {
    env.storage().instance().get(&DataKey::StorageLayoutVersion)
}

pub fn read_next_session_sequence(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::NextSessionSequence)
        .unwrap_or(0)
}

pub fn take_next_session_sequence(env: &Env) -> u64 {
    let sequence = read_next_session_sequence(env);
    env.storage()
        .instance()
        .set(&DataKey::NextSessionSequence, &(sequence + 1));
    sequence
}

pub fn write_session(env: &Env, session: &Session) {
    env.storage()
        .persistent()
        .set(&DataKey::Session(session.id.clone()), session);
    extend_session_and_liability_ttl(env, session);
}

pub fn extend_session_and_liability_ttl(env: &Env, session: &Session) {
    extend_session_ttl(env, &session.id);
    extend_active_index_ttl(env, &session.asset);
    let liability_key = DataKey::Liability(session.asset.clone());
    if env.storage().persistent().has(&liability_key) {
        env.storage().persistent().extend_ttl(
            &liability_key,
            DEFAULT_TTL_THRESHOLD,
            TTL_EXTENSION_AMOUNT,
        );
    }
}

pub fn read_session(env: &Env, session_id: &BytesN<32>) -> Option<Session> {
    env.storage()
        .persistent()
        .get(&DataKey::Session(session_id.clone()))
}

pub fn has_session(env: &Env, session_id: &BytesN<32>) -> bool {
    env.storage()
        .persistent()
        .has(&DataKey::Session(session_id.clone()))
}

pub fn extend_session_ttl(env: &Env, session_id: &BytesN<32>) {
    env.storage().persistent().extend_ttl(
        &DataKey::Session(session_id.clone()),
        DEFAULT_TTL_THRESHOLD,
        TTL_EXTENSION_AMOUNT,
    );
}

pub fn read_active_session_node(
    env: &Env,
    session_id: &BytesN<32>,
) -> Option<ActiveSessionIndexNode> {
    env.storage()
        .persistent()
        .get(&DataKey::ActiveSessionNode(session_id.clone()))
}

fn write_active_session_node(env: &Env, session_id: &BytesN<32>, node: &ActiveSessionIndexNode) {
    env.storage()
        .persistent()
        .set(&DataKey::ActiveSessionNode(session_id.clone()), node);
}

fn remove_active_session_node(env: &Env, session_id: &BytesN<32>) {
    env.storage()
        .persistent()
        .remove(&DataKey::ActiveSessionNode(session_id.clone()));
}

pub fn read_active_session_head(env: &Env, asset: &Address) -> Option<BytesN<32>> {
    env.storage()
        .persistent()
        .get(&DataKey::ActiveSessionHead(asset.clone()))
}

pub fn read_active_session_tail(env: &Env, asset: &Address) -> Option<BytesN<32>> {
    env.storage()
        .persistent()
        .get(&DataKey::ActiveSessionTail(asset.clone()))
}

fn write_active_session_endpoint(
    env: &Env,
    key: DataKey,
    session_id: Option<BytesN<32>>,
) {
    match session_id {
        Some(id) => env.storage().persistent().set(&key, &id),
        None => env.storage().persistent().remove(&key),
    }
}

fn write_active_session_head(env: &Env, asset: &Address, session_id: Option<BytesN<32>>) {
    write_active_session_endpoint(env, DataKey::ActiveSessionHead(asset.clone()), session_id);
}

fn write_active_session_tail(env: &Env, asset: &Address, session_id: Option<BytesN<32>>) {
    write_active_session_endpoint(env, DataKey::ActiveSessionTail(asset.clone()), session_id);
}

/// Appends an open session to its asset's active-session index.
pub fn link_active_session(env: &Env, session: &Session) {
    let asset = session.asset.clone();
    let tail = read_active_session_tail(env, &asset);
    write_active_session_node(
        env,
        &session.id,
        &ActiveSessionIndexNode {
            prev: tail.clone(),
            next: None,
        },
    );
    match tail {
        Some(previous_tail) => {
            if let Some(mut previous_node) = read_active_session_node(env, &previous_tail) {
                previous_node.next = Some(session.id.clone());
                write_active_session_node(env, &previous_tail, &previous_node);
            }
        }
        None => write_active_session_head(env, &asset, Some(session.id.clone())),
    }
    write_active_session_tail(env, &asset, Some(session.id.clone()));
    extend_active_index_ttl(env, &asset);
}

/// Removes a session from its asset's active-session index. Missing nodes are
/// ignored so terminal replays stay idempotent.
pub fn unlink_active_session(env: &Env, session: &Session) {
    let asset = session.asset.clone();
    let Some(node) = read_active_session_node(env, &session.id) else {
        return;
    };
    match node.prev.clone() {
        Some(previous) => {
            if let Some(mut previous_node) = read_active_session_node(env, &previous) {
                previous_node.next = node.next.clone();
                write_active_session_node(env, &previous, &previous_node);
            }
        }
        None => write_active_session_head(env, &asset, node.next.clone()),
    }
    match node.next.clone() {
        Some(next) => {
            if let Some(mut next_node) = read_active_session_node(env, &next) {
                next_node.prev = node.prev.clone();
                write_active_session_node(env, &next, &next_node);
            }
        }
        None => write_active_session_tail(env, &asset, node.prev.clone()),
    }
    remove_active_session_node(env, &session.id);
    extend_active_index_ttl(env, &asset);
}

pub fn extend_active_index_ttl(env: &Env, asset: &Address) {
    for key in [
        DataKey::ActiveSessionHead(asset.clone()),
        DataKey::ActiveSessionTail(asset.clone()),
    ] {
        if env.storage().persistent().has(&key) {
            env.storage()
                .persistent()
                .extend_ttl(&key, DEFAULT_TTL_THRESHOLD, TTL_EXTENSION_AMOUNT);
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::SessionStatus;
    use soroban_sdk::{testutils::Address as _, Address, BytesN, Env};

    fn sample_session(env: &Env) -> Session {
        let id = BytesN::from_array(env, &[1; 32]);
        Session {
            id,
            buyer: Address::generate(env),
            seller: Address::generate(env),
            asset: Address::generate(env),
            max_amount: 100,
            escrowed_amount: 100,
            settled_amount: 0,
            expires_at_ledger: 50,
            resource_hash: BytesN::from_array(env, &[2; 32]),
            usage_hash: None,
            status: SessionStatus::Open,
        }
    }

    #[test]
    fn storage_layout_version_round_trips() {
        let env = Env::default();
        let contract_id = env.register(crate::UptoSessionContract, ());

        env.as_contract(&contract_id, || {
            assert_eq!(read_storage_layout_version(&env), None);
            write_storage_layout_version(&env);

            assert_eq!(
                read_storage_layout_version(&env),
                Some(STORAGE_LAYOUT_VERSION)
            );
        });
    }

    #[test]
    fn session_sequence_increments() {
        let env = Env::default();
        let contract_id = env.register(crate::UptoSessionContract, ());

        env.as_contract(&contract_id, || {
            assert_eq!(take_next_session_sequence(&env), 0);
            assert_eq!(take_next_session_sequence(&env), 1);
            assert_eq!(read_next_session_sequence(&env), 2);
        });
    }

    #[test]
    fn session_state_round_trips() {
        let env = Env::default();
        let contract_id = env.register(crate::UptoSessionContract, ());

        env.as_contract(&contract_id, || {
            let session = sample_session(&env);

            assert!(!has_session(&env, &session.id));
            write_session(&env, &session);

            assert!(has_session(&env, &session.id));
            assert_eq!(read_session(&env, &session.id), Some(session));
        });
    }

    #[test]
    fn active_session_index_links_and_unlinks_in_creation_order() {
        let env = Env::default();
        let contract_id = env.register(crate::UptoSessionContract, ());

        env.as_contract(&contract_id, || {
            let mut sessions = [sample_session(&env), sample_session(&env), sample_session(&env)];
            for (index, session) in sessions.iter_mut().enumerate() {
                session.id = BytesN::from_array(&env, &[u8::try_from(index + 1).unwrap(); 32]);
            }
            let asset = sessions[0].asset.clone();

            assert_eq!(read_active_session_head(&env, &asset), None);
            assert_eq!(read_active_session_tail(&env, &asset), None);

            for session in sessions.iter() {
                link_active_session(&env, session);
            }
            assert_eq!(read_active_session_head(&env, &asset), Some(sessions[0].id.clone()));
            assert_eq!(read_active_session_tail(&env, &asset), Some(sessions[2].id.clone()));
            assert_eq!(
                read_active_session_node(&env, &sessions[1].id),
                Some(ActiveSessionIndexNode {
                    prev: Some(sessions[0].id.clone()),
                    next: Some(sessions[2].id.clone()),
                })
            );

            unlink_active_session(&env, &sessions[1]);
            assert_eq!(
                read_active_session_node(&env, &sessions[0].id),
                Some(ActiveSessionIndexNode {
                    prev: None,
                    next: Some(sessions[2].id.clone()),
                })
            );
            assert_eq!(
                read_active_session_node(&env, &sessions[2].id),
                Some(ActiveSessionIndexNode {
                    prev: Some(sessions[0].id.clone()),
                    next: None,
                })
            );
            assert_eq!(read_active_session_node(&env, &sessions[1].id), None);

            unlink_active_session(&env, &sessions[0]);
            assert_eq!(read_active_session_head(&env, &asset), Some(sessions[2].id.clone()));
            assert_eq!(
                read_active_session_node(&env, &sessions[2].id),
                Some(ActiveSessionIndexNode { prev: None, next: None })
            );

            unlink_active_session(&env, &sessions[2]);
            assert_eq!(read_active_session_head(&env, &asset), None);
            assert_eq!(read_active_session_tail(&env, &asset), None);

            unlink_active_session(&env, &sessions[2]);
            assert_eq!(read_active_session_head(&env, &asset), None);
        });
    }
}
