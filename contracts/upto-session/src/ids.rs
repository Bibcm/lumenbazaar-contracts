use crate::{AssetPolicy, CommitmentKind};
use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env, Vec};

pub const SESSION_ID_DOMAIN: &[u8] = b"lumenbazaar/session-id";
pub const USAGE_COMMITMENT_DOMAIN: &[u8] = b"lumenbazaar/usage-commitment";
pub const COMMITMENT_INDEX_DOMAIN: &[u8] = b"lumenbazaar/commitment-index";
pub const INITIALIZATION_CONFIGURATION_DOMAIN: &[u8] = b"lumenbazaar/initialization-config";
pub const TERMINAL_EVIDENCE_DOMAIN: &[u8] = b"lumenbazaar/terminal-evidence";
pub const USAGE_RECEIPT_DOMAIN: &[u8] = b"lumenbazaar/usage-receipt";
pub const IMMUTABLE_TERMS_DOMAIN: &[u8] = b"lumenbazaar/immutable-session-terms";

pub struct SessionIdInput<'a> {
    pub buyer: &'a Address,
    pub seller: &'a Address,
    pub asset: &'a Address,
    pub max_amount: i128,
    pub expires_at_ledger: u32,
    pub resource_hash: &'a BytesN<32>,
    pub sequence: u64,
    pub idempotency_key: &'a BytesN<32>,
}

pub struct UsageCommitmentInput<'a> {
    pub session_id: &'a BytesN<32>,
    pub actual_amount: i128,
    pub resource_hash: &'a BytesN<32>,
    pub measurement_hash: &'a BytesN<32>,
    pub receipt_schema_version: u32,
}

pub fn derive_session_id(env: &Env, input: &SessionIdInput<'_>) -> BytesN<32> {
    derive_session_id_for_version(env, input, crate::INTERFACE_VERSION)
}

pub fn derive_usage_commitment(env: &Env, input: &UsageCommitmentInput<'_>) -> BytesN<32> {
    derive_usage_commitment_for_version(env, input, crate::INTERFACE_VERSION)
}

pub fn session_id_domain_hash(env: &Env) -> BytesN<32> {
    env.crypto()
        .sha256(&domain_preimage(
            env,
            SESSION_ID_DOMAIN,
            crate::INTERFACE_VERSION,
        ))
        .to_bytes()
}

pub fn usage_commitment_domain_hash(env: &Env) -> BytesN<32> {
    env.crypto()
        .sha256(&domain_preimage(
            env,
            USAGE_COMMITMENT_DOMAIN,
            crate::INTERFACE_VERSION,
        ))
        .to_bytes()
}

pub fn commitment_index_key(
    env: &Env,
    kind: &CommitmentKind,
    commitment: &BytesN<32>,
) -> BytesN<32> {
    let domain = domain_preimage(env, COMMITMENT_INDEX_DOMAIN, crate::INTERFACE_VERSION);
    env.crypto()
        .sha256(&(domain, kind.clone(), commitment.clone()).to_xdr(env))
        .to_bytes()
}

pub fn initialization_configuration_digest(
    env: &Env,
    admin: &Address,
    asset_policies: &Vec<AssetPolicy>,
) -> BytesN<32> {
    let domain = domain_preimage(
        env,
        INITIALIZATION_CONFIGURATION_DOMAIN,
        crate::INTERFACE_VERSION,
    );
    env.crypto()
        .sha256(&(domain, admin.clone(), asset_policies.clone()).to_xdr(env))
        .to_bytes()
}

pub fn session_id_preimage(env: &Env, input: &SessionIdInput<'_>) -> Bytes {
    session_id_preimage_for_version(env, input, crate::INTERFACE_VERSION)
}

pub fn usage_commitment_preimage(env: &Env, input: &UsageCommitmentInput<'_>) -> Bytes {
    usage_commitment_preimage_for_version(env, input, crate::INTERFACE_VERSION)
}

pub fn terminal_evidence_digest(
    env: &Env,
    session_id: &BytesN<32>,
    status: &crate::SessionStatus,
    finalized_ledger: u32,
    usage_hash: &Option<BytesN<32>>,
) -> BytesN<32> {
    let payload = (
        Bytes::from_slice(env, TERMINAL_EVIDENCE_DOMAIN),
        crate::TERMINAL_EVIDENCE_VERSION,
        env.current_contract_address(),
        session_id.clone(),
        status.clone(),
        finalized_ledger,
        usage_hash.clone(),
    );
    env.crypto().sha256(&payload.to_xdr(env)).to_bytes()
}

pub fn usage_receipt_digest(
    env: &Env,
    session_id: &BytesN<32>,
    usage_hash: &BytesN<32>,
    schema_version: u32,
    receipt: &Bytes,
) -> BytesN<32> {
    let domain = domain_preimage(env, USAGE_RECEIPT_DOMAIN, crate::INTERFACE_VERSION);
    let payload = (
        schema_version,
        session_id.clone(),
        usage_hash.clone(),
        receipt.clone(),
    )
        .to_xdr(env);
    env.crypto()
        .sha256(&(domain, payload).to_xdr(env))
        .to_bytes()
}

pub fn immutable_session_terms_digest(
    env: &Env,
    session_id: &BytesN<32>,
    buyer: &Address,
    seller: &Address,
    asset: &Address,
    max_amount: i128,
    creation_ledger: u32,
    resource_hash: &BytesN<32>,
    resource_scheme_version: u32,
) -> BytesN<32> {
    let domain = domain_preimage(env, IMMUTABLE_TERMS_DOMAIN, crate::INTERFACE_VERSION);
    let payload = (
        session_id.clone(),
        buyer.clone(),
        seller.clone(),
        asset.clone(),
        max_amount,
        creation_ledger,
        resource_hash.clone(),
        resource_scheme_version,
    )
        .to_xdr(env);
    env.crypto()
        .sha256(&(domain, payload).to_xdr(env))
        .to_bytes()
}

fn derive_session_id_for_version(
    env: &Env,
    input: &SessionIdInput<'_>,
    interface_version: u32,
) -> BytesN<32> {
    env.crypto()
        .sha256(&session_id_preimage_for_version(
            env,
            input,
            interface_version,
        ))
        .to_bytes()
}

fn derive_usage_commitment_for_version(
    env: &Env,
    input: &UsageCommitmentInput<'_>,
    interface_version: u32,
) -> BytesN<32> {
    env.crypto()
        .sha256(&usage_commitment_preimage_for_version(
            env,
            input,
            interface_version,
        ))
        .to_bytes()
}

fn session_id_preimage_for_version(
    env: &Env,
    input: &SessionIdInput<'_>,
    interface_version: u32,
) -> Bytes {
    let domain = domain_preimage(env, SESSION_ID_DOMAIN, interface_version);
    let payload = (
        input.buyer.clone(),
        input.seller.clone(),
        input.asset.clone(),
        input.max_amount,
        input.expires_at_ledger,
        input.resource_hash.clone(),
        input.sequence,
        input.idempotency_key.clone(),
    )
        .to_xdr(env);

    (domain, payload).to_xdr(env)
}

fn usage_commitment_preimage_for_version(
    env: &Env,
    input: &UsageCommitmentInput<'_>,
    interface_version: u32,
) -> Bytes {
    let domain = domain_preimage(env, USAGE_COMMITMENT_DOMAIN, interface_version);
    let payload = (
        input.receipt_schema_version,
        input.session_id.clone(),
        input.actual_amount,
        input.resource_hash.clone(),
        input.measurement_hash.clone(),
    )
        .to_xdr(env);

    (domain, payload).to_xdr(env)
}

fn domain_preimage(env: &Env, label: &[u8], interface_version: u32) -> Bytes {
    (
        Bytes::from_slice(env, label),
        interface_version,
        env.ledger().network_id(),
        env.current_contract_address(),
    )
        .to_xdr(env)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger as _},
        Address,
    };
    use std::string::ToString as _;

    #[test]
    fn sequence_changes_session_id_for_identical_inputs() {
        let env = Env::default();
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let idempotency_key = BytesN::from_array(&env, &[8; 32]);

        let (first, second) = env.as_contract(&contract, || {
            (
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 0,
                        idempotency_key: &idempotency_key,
                    },
                ),
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 1,
                        idempotency_key: &idempotency_key,
                    },
                ),
            )
        });

        assert_ne!(first, second);
    }

    #[test]
    fn idempotency_key_changes_session_id_for_identical_inputs() {
        let env = Env::default();
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let first_key = BytesN::from_array(&env, &[8; 32]);
        let second_key = BytesN::from_array(&env, &[9; 32]);

        let (first, second) = env.as_contract(&contract, || {
            (
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 0,
                        idempotency_key: &first_key,
                    },
                ),
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 0,
                        idempotency_key: &second_key,
                    },
                ),
            )
        });

        assert_ne!(first, second);
    }

    #[test]
    fn changing_bound_fields_changes_session_id() {
        let env = Env::default();
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let other_seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let idempotency_key = BytesN::from_array(&env, &[8; 32]);

        let (first, second) = env.as_contract(&contract, || {
            (
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 0,
                        idempotency_key: &idempotency_key,
                    },
                ),
                derive_session_id(
                    &env,
                    &SessionIdInput {
                        buyer: &buyer,
                        seller: &other_seller,
                        asset: &asset,
                        max_amount: 100,
                        expires_at_ledger: 50,
                        resource_hash: &resource_hash,
                        sequence: 0,
                        idempotency_key: &idempotency_key,
                    },
                ),
            )
        });

        assert_ne!(first, second);
    }

    #[test]
    fn domains_prevent_network_contract_and_version_reuse() {
        let env = Env::default();
        env.ledger().set_network_id([7; 32]);
        let first_contract = Address::generate(&env);
        let second_contract = Address::generate(&env);
        env.register_at(&first_contract, crate::UptoSessionContract, ());
        env.register_at(&second_contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let idempotency_key = BytesN::from_array(&env, &[8; 32]);
        let input = SessionIdInput {
            buyer: &buyer,
            seller: &seller,
            asset: &asset,
            max_amount: 100,
            expires_at_ledger: 50,
            resource_hash: &resource_hash,
            sequence: 0,
            idempotency_key: &idempotency_key,
        };

        let first = env.as_contract(&first_contract, || derive_session_id(&env, &input));
        let other_contract = env.as_contract(&second_contract, || derive_session_id(&env, &input));
        assert_ne!(first, other_contract);

        let old_version = env.as_contract(&first_contract, || {
            derive_session_id_for_version(&env, &input, crate::INTERFACE_VERSION - 1)
        });
        assert_ne!(first, old_version);

        env.ledger().set_network_id([8; 32]);
        let other_network = env.as_contract(&first_contract, || derive_session_id(&env, &input));
        assert_ne!(first, other_network);
    }

    #[test]
    fn field_boundaries_and_usage_domains_are_unambiguous() {
        let env = Env::default();
        env.ledger().set_network_id([7; 32]);
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let measurement_hash = BytesN::from_array(&env, &[10; 32]);
        let idempotency_key = BytesN::from_array(&env, &[8; 32]);
        let first_input = SessionIdInput {
            buyer: &buyer,
            seller: &seller,
            asset: &asset,
            max_amount: 1,
            expires_at_ledger: 23,
            resource_hash: &resource_hash,
            sequence: 4,
            idempotency_key: &idempotency_key,
        };
        let second_input = SessionIdInput {
            max_amount: 12,
            expires_at_ledger: 3,
            ..first_input
        };
        let (first, second, usage, old_usage) = env.as_contract(&contract, || {
            let first = derive_session_id(&env, &first_input);
            let second = derive_session_id(&env, &second_input);
            let usage_input = UsageCommitmentInput {
                session_id: &first,
                actual_amount: 1,
                resource_hash: &resource_hash,
                measurement_hash: &measurement_hash,
                receipt_schema_version: 1,
            };
            (
                first.clone(),
                second,
                derive_usage_commitment(&env, &usage_input),
                derive_usage_commitment_for_version(
                    &env,
                    &usage_input,
                    crate::INTERFACE_VERSION - 1,
                ),
            )
        });
        assert_ne!(first, second);
        assert_ne!(usage, old_usage);
        assert_ne!(first, usage);
    }

    #[test]
    fn domain_compatibility_vectors_match_artifact() {
        let env = Env::default();
        env.ledger().set_network_id([7; 32]);
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let resource_hash = BytesN::from_array(&env, &[9; 32]);
        let idempotency_key = BytesN::from_array(&env, &[8; 32]);
        let measurement_hash = BytesN::from_array(
            &env,
            &[
                0x67, 0x46, 0x38, 0x31, 0x87, 0x29, 0xbd, 0x03, 0x42, 0x4e, 0xaf, 0x36, 0x4a, 0xcb,
                0xeb, 0x12, 0x74, 0xd2, 0x05, 0xce, 0x27, 0x11, 0x25, 0x73, 0x7e, 0x47, 0x4c, 0x1e,
                0x50, 0x7c, 0x63, 0xc2,
            ],
        );
        env.as_contract(&contract, || {
            let session_input = SessionIdInput {
                buyer: &buyer,
                seller: &seller,
                asset: &asset,
                max_amount: 420_000_000,
                expires_at_ledger: 5_067_600,
                resource_hash: &resource_hash,
                sequence: 7,
                idempotency_key: &idempotency_key,
            };
            let session_id = derive_session_id(&env, &session_input);
            let usage_input = UsageCommitmentInput {
                session_id: &session_id,
                actual_amount: 210_000_000,
                resource_hash: &resource_hash,
                measurement_hash: &measurement_hash,
                receipt_schema_version: 1,
            };
            let fixture: serde_json::Value = serde_json::from_str(include_str!(
                "../../../artifacts/backend-handoff/domain-separation-v3.json"
            ))
            .expect("domain fixture must decode");
            assert_eq!(fixture["contractId"], contract.to_string().to_string());
            assert_eq!(fixture["sessionId"]["buyer"], buyer.to_string().to_string());
            assert_eq!(
                fixture["sessionId"]["seller"],
                seller.to_string().to_string()
            );
            assert_eq!(fixture["sessionId"]["asset"], asset.to_string().to_string());
            assert_eq!(
                fixture["sessionId"]["idempotencyKeyHex"],
                hex_array(idempotency_key.to_array())
            );
            assert_eq!(
                fixture["sessionId"]["preimageXdrHex"],
                hex_bytes(&session_id_preimage(&env, &session_input))
            );
            assert_eq!(
                fixture["sessionId"]["sha256"],
                hex_array(session_id.to_array())
            );
            assert_eq!(
                fixture["usageCommitment"]["preimageXdrHex"],
                hex_bytes(&usage_commitment_preimage(&env, &usage_input))
            );
            assert_eq!(
                fixture["usageCommitment"]["sha256"],
                hex_array(derive_usage_commitment(&env, &usage_input).to_array())
            );
        });
    }

    #[test]
    fn domain_compatibility_all_vectors_match_artifact() {
        let env = Env::default();
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../artifacts/backend-handoff/domain-separation-v3.json"
        ))
        .expect("domain fixture must decode");

        let Some(_vectors) = fixture.get("vectors").and_then(|value| value.as_array()) else {
            return;
        };
        let single_vector;
        let vectors: &[serde_json::Value] =
            if let Some(arr) = fixture.get("vectors").and_then(|v| v.as_array()) {
                arr.as_slice()
            } else {
                let mut single = fixture["sessionId"].clone();
                single["name"] = serde_json::json!("sessionId");
                single["networkIdHex"] = fixture["networkIdHex"].clone();
                single["contractId"] = fixture["contractId"].clone();
                single_vector = std::vec![single];
                single_vector.as_slice()
            };

        for vec in vectors {
            let network_id_hex = vec["networkIdHex"].as_str().expect("networkIdHex");
            let mut network_id_bytes = [0u8; 32];
            hex::decode_to_slice(network_id_hex, &mut network_id_bytes)
                .expect("valid network ID hex");
            env.ledger().set_network_id(network_id_bytes);

            let contract = Address::from_string(&soroban_sdk::String::from_str(
                &env,
                vec["contractId"].as_str().expect("contractId"),
            ));
            let buyer = Address::from_string(&soroban_sdk::String::from_str(
                &env,
                vec["buyer"].as_str().expect("buyer"),
            ));
            let seller = Address::from_string(&soroban_sdk::String::from_str(
                &env,
                vec["seller"].as_str().expect("seller"),
            ));
            let asset = Address::from_string(&soroban_sdk::String::from_str(
                &env,
                vec["asset"].as_str().expect("asset"),
            ));

            let mut resource_bytes = [0u8; 32];
            hex::decode_to_slice(
                vec["resourceHashHex"].as_str().expect("resourceHashHex"),
                &mut resource_bytes,
            )
            .expect("valid resource hash hex");
            let resource_hash = BytesN::from_array(&env, &resource_bytes);

            let mut idempotency_bytes = [0x08u8; 32];
            if let Some(idempotency_hex) = vec.get("idempotencyKeyHex").and_then(|v| v.as_str()) {
                hex::decode_to_slice(idempotency_hex, &mut idempotency_bytes)
                    .expect("valid idempotency key hex");
            }
            let _idempotency_key = BytesN::from_array(&env, &idempotency_bytes);

            let max_amount: i128 = vec["maxAmount"]
                .as_str()
                .expect("maxAmount")
                .parse()
                .expect("valid i128");
            let expires_at_ledger: u32 =
                vec["expiresAtLedger"].as_u64().expect("expiresAtLedger") as u32;
            let sequence: u64 = vec["sequence"]
                .as_str()
                .expect("sequence")
                .parse()
                .expect("valid u64");
            let mut idempotency_bytes = [0u8; 32];
            hex::decode_to_slice(
                vec["idempotencyKeyHex"]
                    .as_str()
                    .expect("idempotencyKeyHex"),
                &mut idempotency_bytes,
            )
            .expect("valid idempotency key hex");
            let _idempotency_key = BytesN::from_array(&env, &idempotency_bytes);

            let mut idempotency_bytes = [0u8; 32];
            if let Some(idempotency_hex) = vec.get("idempotencyKeyHex").and_then(|v| v.as_str()) {
                hex::decode_to_slice(idempotency_hex, &mut idempotency_bytes)
                    .expect("valid idempotency key hex");
            }
            let idempotency_key = BytesN::from_array(&env, &idempotency_bytes);

            let input = SessionIdInput {
                buyer: &buyer,
                seller: &seller,
                asset: &asset,
                max_amount,
                expires_at_ledger,
                resource_hash: &resource_hash,
                sequence,
            };

            env.register_at(&contract, crate::UptoSessionContract, ());

            let (preimage, session_id) = env.as_contract(&contract, || {
                (
                    session_id_preimage(&env, &input),
                    derive_session_id(&env, &input),
                )
            });

            assert_eq!(
                hex_bytes(&preimage),
                vec["preimageXdrHex"].as_str().expect("preimageXdrHex"),
                "Preimage mismatch for vector {}",
                vec["name"]
            );
            assert_eq!(
                hex_array(session_id.to_array()),
                vec["sha256"].as_str().expect("sha256"),
                "SHA256 mismatch for vector {}",
                vec["name"]
            );
        }
    }

    fn hex_bytes(value: &Bytes) -> std::string::String {
        value
            .iter()
            .map(|byte| std::format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn immutable_terms_digest_ignores_mutable_lifecycle_fields() {
        let env = Env::default();
        let contract = Address::generate(&env);
        env.register_at(&contract, crate::UptoSessionContract, ());
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let asset = Address::generate(&env);
        let session_id = BytesN::from_array(&env, &[11; 32]);
        let resource_hash = BytesN::from_array(&env, &[22; 32]);

        let digest1 = env.as_contract(&contract, || {
            immutable_session_terms_digest(
                &env,
                &session_id,
                &buyer,
                &seller,
                &asset,
                500,
                100,
                &resource_hash,
                1,
            )
        });

        // Mutable fields like escrowed_amount, settled_amount, status, usage_hash, finalized_ledger
        // do not appear in the digest input. Ensure digest is strictly deterministic.
        let digest2 = env.as_contract(&contract, || {
            immutable_session_terms_digest(
                &env,
                &session_id,
                &buyer,
                &seller,
                &asset,
                500,
                100,
                &resource_hash,
                1,
            )
        });

        assert_eq!(digest1, digest2);

        // Network separation test: changing network changes domain and digest
        env.ledger().set_network_id([99; 32]);
        let digest_other_network = env.as_contract(&contract, || {
            immutable_session_terms_digest(
                &env,
                &session_id,
                &buyer,
                &seller,
                &asset,
                500,
                100,
                &resource_hash,
                1,
            )
        });
        assert_ne!(digest1, digest_other_network);
    }

    #[test]
    fn commitment_index_keys_isolate_resource_usage_contract_and_network() {
        let env = Env::default();
        env.ledger().set_network_id([7; 32]);
        let first_contract = Address::generate(&env);
        let second_contract = Address::generate(&env);
        env.register_at(&first_contract, crate::UptoSessionContract, ());
        env.register_at(&second_contract, crate::UptoSessionContract, ());
        let commitment = BytesN::from_array(&env, &[0xAB; 32]);

        let (resource_key, usage_key) = env.as_contract(&first_contract, || {
            (
                commitment_index_key(&env, &CommitmentKind::Resource, &commitment),
                commitment_index_key(&env, &CommitmentKind::Usage, &commitment),
            )
        });
        assert_ne!(resource_key, usage_key);

        let same_resource_key = env.as_contract(&first_contract, || {
            commitment_index_key(&env, &CommitmentKind::Resource, &commitment)
        });
        assert_eq!(resource_key, same_resource_key);

        let other_contract_key = env.as_contract(&second_contract, || {
            commitment_index_key(&env, &CommitmentKind::Resource, &commitment)
        });
        assert_ne!(resource_key, other_contract_key);

        env.ledger().set_network_id([8; 32]);
        let other_network_key = env.as_contract(&first_contract, || {
            commitment_index_key(&env, &CommitmentKind::Resource, &commitment)
        });
        assert_ne!(resource_key, other_network_key);
    }

    fn hex_array(value: impl AsRef<[u8]>) -> std::string::String {
        value
            .as_ref()
            .iter()
            .map(|byte| std::format!("{byte:02x}"))
            .collect()
    }
}
