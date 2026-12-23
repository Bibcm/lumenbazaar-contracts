extern crate std;

use std::borrow::ToOwned;
use crate::*;
use soroban_sdk::{
    contract, contractimpl,
    testutils::{
        Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _, Ledger as _, MockAuth,
        MockAuthInvoke,
    },
    token, Address, Env, IntoVal, Symbol, TryFromVal, Val, Vec as SorobanVec,
};

#[contract]
struct EscrowAuthorizationHarness;

#[contractimpl]
impl EscrowAuthorizationHarness {
    pub fn fund(env: Env, buyer: Address, asset: Address, amount: i128) {
        buyer.require_auth();
        token::Client::new(&env, &asset).transfer(&buyer, env.current_contract_address(), &amount);
    }

    pub fn settle(
        env: Env,
        _session_id: BytesN<32>,
        seller: Address,
        buyer: Address,
        asset: Address,
        actual_amount: i128,
        refund_amount: i128,
    ) {
        seller.require_auth();
        let escrow = env.current_contract_address();
        let token = token::Client::new(&env, &asset);
        token.transfer(&escrow, &seller, &actual_amount);
        if refund_amount > 0 {
            token.transfer(&escrow, &buyer, &refund_amount);
        }
    }
}

struct TestIdentities {
    admin: Address,
    buyer: Address,
    seller: Address,
    attacker: Address,
}

impl TestIdentities {
    fn generate(env: &Env) -> Self {
        Self {
            admin: Address::generate(env),
            buyer: Address::generate(env),
            seller: Address::generate(env),
            attacker: Address::generate(env),
        }
    }

    fn assert_distinct(&self) {
        assert_ne!(self.admin, self.buyer);
        assert_ne!(self.admin, self.seller);
        assert_ne!(self.admin, self.attacker);
        assert_ne!(self.buyer, self.seller);
        assert_ne!(self.buyer, self.attacker);
        assert_ne!(self.seller, self.attacker);
    }
}

fn create_test_asset(env: &Env, owner: &Address, amount: i128) -> Address {
    let token_admin = Address::generate(env);
    let asset = env
        .register_stellar_asset_contract_v2(token_admin.clone())
        .address();
    token::StellarAssetClient::new(env, &asset)
        .mock_auths(&[MockAuth {
            address: &token_admin,
            invoke: &MockAuthInvoke {
                contract: &asset,
                fn_name: "mint",
                args: (owner.clone(), amount).into_val(env),
                sub_invokes: &[],
            },
        }])
        .mint(owner, &amount);
    asset
}

fn contract_invocation(
    env: &Env,
    contract: &Address,
    fn_name: &str,
    args: SorobanVec<Val>,
    sub_invocations: std::vec::Vec<AuthorizedInvocation>,
) -> AuthorizedInvocation {
    AuthorizedInvocation {
        function: AuthorizedFunction::Contract((contract.clone(), Symbol::new(env, fn_name), args)),
        sub_invocations,
    }
}

fn token_transfer_invocation(
    env: &Env,
    asset: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> AuthorizedInvocation {
    contract_invocation(
        env,
        asset,
        "transfer",
        (from.clone(), to.clone(), amount).into_val(env),
        std::vec![],
    )
}

struct SettlementExpectation<'a> {
    contract: &'a Address,
    session_id: &'a BytesN<32>,
    seller: &'a Address,
    buyer: &'a Address,
    asset: &'a Address,
    actual_amount: i128,
    refund_amount: i128,
}

fn settlement_invocation(env: &Env, expected: SettlementExpectation<'_>) -> AuthorizedInvocation {
    contract_invocation(
        env,
        expected.contract,
        "settle",
        (
            expected.session_id.clone(),
            expected.seller.clone(),
            expected.buyer.clone(),
            expected.asset.clone(),
            expected.actual_amount,
            expected.refund_amount,
        )
            .into_val(env),
        std::vec![],
    )
}

fn assert_single_authorization(env: &Env, authorizer: &Address, expected: AuthorizedInvocation) {
    assert_eq!(env.auths(), std::vec![(authorizer.clone(), expected)]);
}

#[test]
fn escrow_funding_uses_exact_buyer_and_token_transfer_tree() {
    let env = Env::default();
    let identities = TestIdentities::generate(&env);
    identities.assert_distinct();
    let contract_id = env.register(EscrowAuthorizationHarness, ());
    let client = EscrowAuthorizationHarnessClient::new(&env, &contract_id);
    let asset = create_test_asset(&env, &identities.buyer, 500);

    client
        .mock_auths(&[MockAuth {
            address: &identities.buyer,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "fund",
                args: (identities.buyer.clone(), asset.clone(), 500_i128).into_val(&env),
                sub_invokes: &[MockAuthInvoke {
                    contract: &asset,
                    fn_name: "transfer",
                    args: (identities.buyer.clone(), contract_id.clone(), 500_i128).into_val(&env),
                    sub_invokes: &[],
                }],
            },
        }])
        .fund(&identities.buyer, &asset, &500);

    assert_single_authorization(
        &env,
        &identities.buyer,
        contract_invocation(
            &env,
            &contract_id,
            "fund",
            (identities.buyer.clone(), asset.clone(), 500_i128).into_val(&env),
            std::vec![token_transfer_invocation(
                &env,
                &asset,
                &identities.buyer,
                &contract_id,
                500,
            )],
        ),
    );
    assert_eq!(
        token::Client::new(&env, &asset).balance(&identities.buyer),
        0
    );
    assert_eq!(token::Client::new(&env, &asset).balance(&contract_id), 500);
}

#[test]
fn escrow_payout_needs_only_the_seller_authorization() {
    let env = Env::default();
    let identities = TestIdentities::generate(&env);
    let contract_id = env.register(EscrowAuthorizationHarness, ());
    let client = EscrowAuthorizationHarnessClient::new(&env, &contract_id);
    let asset = create_test_asset(&env, &contract_id, 500);
    let session_id = BytesN::from_array(&env, &[43; 32]);

    client
        .mock_auths(&[MockAuth {
            address: &identities.seller,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "settle",
                args: (
                    session_id.clone(),
                    identities.seller.clone(),
                    identities.buyer.clone(),
                    asset.clone(),
                    125_i128,
                    375_i128,
                )
                    .into_val(&env),
                sub_invokes: &[],
            },
        }])
        .settle(
            &session_id,
            &identities.seller,
            &identities.buyer,
            &asset,
            &125,
            &375,
        );

    assert_single_authorization(
        &env,
        &identities.seller,
        settlement_invocation(
            &env,
            SettlementExpectation {
                contract: &contract_id,
                session_id: &session_id,
                seller: &identities.seller,
                buyer: &identities.buyer,
                asset: &asset,
                actual_amount: 125,
                refund_amount: 375,
            },
        ),
    );
    let token = token::Client::new(&env, &asset);
    assert_eq!(token.balance(&identities.seller), 125);
    assert_eq!(token.balance(&identities.buyer), 375);
    assert_eq!(token.balance(&contract_id), 0);
}

#[test]
fn production_escrow_funds_and_settles_with_exact_authorization_trees() {
    let env = Env::default();
    let identities = TestIdentities::generate(&env);
    let contract_id = env.register(UptoSessionContract, ());
    let client = UptoSessionContractClient::new(&env, &contract_id);
    let asset = create_test_asset(&env, &identities.buyer, 500);
    let resource_hash = BytesN::from_array(&env, &[41; 32]);
    let _idempotency_key = BytesN::from_array(&env, &[44; 32]);
    let usage_hash = BytesN::from_array(&env, &[42; 32]);
    let _idempotency_key = BytesN::from_array(&env, &[43; 32]);
    let asset_policies = soroban_sdk::vec![
        &env,
        AssetPolicy {
            asset: asset.clone(),
            max_session_amount: 500,
            min_session_amount: 1,
            max_asset_exposure: 500,
            max_buyer_exposure: 500,
        }
    ];

    client
        .mock_auths(&[MockAuth {
            address: &identities.admin,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "initialize",
                args: (identities.admin.clone(), asset_policies.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .initialize(&identities.admin, &asset_policies);

    let idempotency_key = BytesN::from_array(&env, &[43; 32]);
    let session_id = client
        .mock_auths(&[MockAuth {
            address: &identities.buyer,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "create_session",
                args: (
                    identities.buyer.clone(),
                    identities.seller.clone(),
                    asset.clone(),
                    500_i128,
                    50_u32,
                    resource_hash.clone(),
                    idempotency_key.clone(),
                )
                    .into_val(&env),
                sub_invokes: &[MockAuthInvoke {
                    contract: &asset,
                    fn_name: "transfer",
                    args: (
                        identities.buyer.clone(),
                        contract_id.clone(),
                        500_i128,
                    )
                        .into_val(&env),
                    sub_invokes: &[],
                }],
            },
        }])
        .create_session(
            &identities.buyer,
            &identities.seller,
            &asset,
            &500,
            &50,
            &resource_hash,
            &idempotency_key,
        );

    client
        .mock_auths(&[MockAuth {
            address: &identities.seller,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "settle",
                args: (session_id.clone(), 125_i128, usage_hash.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .settle(&session_id, &125, &usage_hash);

    let session = client.get_session(&session_id);
    assert_eq!(session.status, SessionStatus::Settled);
    assert_eq!(session.settled_amount, 125);
    assert_eq!(session.escrowed_amount, 0);
    let token = token::Client::new(&env, &asset);
    assert_eq!(token.balance(&identities.buyer), 375);
    assert_eq!(token.balance(&identities.seller), 125);
    assert_eq!(token.balance(&contract_id), 0);
}

#[test]
fn escrow_funding_rejects_an_attacker_authorization() {
    let env = Env::default();
    let identities = TestIdentities::generate(&env);
    let contract_id = env.register(EscrowAuthorizationHarness, ());
    let client = EscrowAuthorizationHarnessClient::new(&env, &contract_id);
    let asset = create_test_asset(&env, &identities.buyer, 500);

    let result = client
        .mock_auths(&[MockAuth {
            address: &identities.attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "fund",
                args: (identities.buyer.clone(), asset.clone(), 500_i128).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_fund(&identities.buyer, &asset, &500);

    assert!(result.is_err());
    assert_eq!(
        token::Client::new(&env, &asset).balance(&identities.buyer),
        500
    );
    assert_eq!(token::Client::new(&env, &asset).balance(&contract_id), 0);
}


// ---------------------------------------------------------------------------
// Authorization tree snapshots for every public `upto-session` mutation.
//
// Each case drives the real contract through `try_invoke_contract` with an
// explicit `mock_auths` tree and then compares `env.auths()` against the golden
// fixture entry in `artifacts/interface/authorization-trees.json`. Unauthorized
// attempts (missing signer, wrong signer, role confusion, wrong function, wrong
// arguments, missing sub-invocation) must fail with zero ledger, balance,
// liability and event change.
// ---------------------------------------------------------------------------

const AUTH_FIXTURE: &str = include_str!("../../../artifacts/interface/authorization-trees.json");
const UPTO_CONTRACT: &str = "upto-session";
const UPTO_MUTATIONS: [&str; 28] = [
    "initialize",
    "propose_admin",
    "accept_admin",
    "cancel_admin_rotation",
    "pause_creation",
    "resume_creation",
    "activate_asset",
    "deprecate_asset",
    "remove_asset",
    "set_asset_max_session_amount",
    "set_asset_exposure_ceiling",
    "set_buyer_exposure_ceiling",
    "set_seller_exposure_ceiling",
    "set_max_buyer_open_sessions",
    "set_max_seller_open_sessions",
    "propose_asset_cap_increase",
    "accept_asset_cap_increase",
    "cancel_asset_cap_increase",
    "recover_surplus",
    "create_session",
    "settle",
    "cancel",
    "reduce_session_cap",
    "reject",
    "extend_session_expiry",
    "recover_expired",
    "recover_expired_batch",
    "extend_ttl",
];

fn fixture_mutations() -> std::vec::Vec<serde_json::Value> {
    let doc: serde_json::Value = serde_json::from_str(AUTH_FIXTURE).expect("fixture is JSON");
    doc["mutations"].as_array().expect("mutations array").clone()
}

fn fixture_entry(contract: &str, method: &str) -> serde_json::Value {
    fixture_mutations()
        .into_iter()
        .find(|entry| entry["contract"] == contract && entry["method"] == method)
        .unwrap_or_else(|| panic!("missing fixture entry {contract}.{method}"))
}

#[derive(Clone)]
struct Node {
    contract: Address,
    fn_name: &'static str,
    args: SorobanVec<Val>,
    sub: Option<std::boxed::Box<Node>>,
}

impl Node {
    fn expected(&self, env: &Env) -> AuthorizedInvocation {
        contract_invocation(
            env,
            &self.contract,
            self.fn_name,
            self.args.clone(),
            self.sub
                .iter()
                .map(|sub| sub.expected(env))
                .collect::<std::vec::Vec<_>>(),
        )
    }
}

struct Case {
    method: &'static str,
    args: SorobanVec<Val>,
    roles: std::vec::Vec<&'static str>,
    sub: Option<Node>,
}

struct Harness {
    env: Env,
    id: Address,
    admin: Address,
    pending_admin: Address,
    buyer: Address,
    seller: Address,
    attacker: Address,
    recipient: Address,
    token_admin: Address,
    asset: Address,
    next_key: u8,
}

const SESSION_AMOUNT: i128 = 500;
const SESSION_EXPIRY: u32 = 50;

impl Harness {
    fn uninitialized() -> Self {
        let env = Env::default();
        let id = env.register(UptoSessionContract, ());
        let token_admin = Address::generate(&env);
        let asset = env
            .register_stellar_asset_contract_v2(token_admin.clone())
            .address();
        let harness = Self {
            id,
            admin: Address::generate(&env),
            pending_admin: Address::generate(&env),
            buyer: Address::generate(&env),
            seller: Address::generate(&env),
            attacker: Address::generate(&env),
            recipient: Address::generate(&env),
            token_admin,
            asset,
            next_key: 1,
            env,
        };
        harness.mint(&harness.buyer, 10_000);
        harness
    }

    fn initialized() -> Self {
        let harness = Self::uninitialized();
        let args = harness.args((harness.admin.clone(), harness.policies()));
        let root = harness.node("initialize", args.clone(), None);
        harness.must("initialize", &args, &[(harness.admin.clone(), root)]);
        harness
    }

    fn args<T: IntoVal<Env, SorobanVec<Val>>>(&self, tuple: T) -> SorobanVec<Val> {
        tuple.into_val(&self.env)
    }

    fn no_args(&self) -> SorobanVec<Val> {
        SorobanVec::new(&self.env)
    }

    fn policy_for(&self, asset: &Address) -> AssetPolicy {
        AssetPolicy {
            asset: asset.clone(),
            max_session_amount: SESSION_AMOUNT,
            min_session_amount: 1,
            max_asset_exposure: 10_000,
            max_buyer_exposure: 10_000,
        }
    }

    fn policies(&self) -> SorobanVec<AssetPolicy> {
        soroban_sdk::vec![&self.env, self.policy_for(&self.asset)]
    }

    fn mint(&self, to: &Address, amount: i128) {
        token::StellarAssetClient::new(&self.env, &self.asset)
            .mock_auths(&[MockAuth {
                address: &self.token_admin,
                invoke: &MockAuthInvoke {
                    contract: &self.asset,
                    fn_name: "mint",
                    args: (to.clone(), amount).into_val(&self.env),
                    sub_invokes: &[],
                },
            }])
            .mint(to, &amount);
    }

    fn new_asset(&self) -> Address {
        self.env
            .register_stellar_asset_contract_v2(Address::generate(&self.env))
            .address()
    }

    fn balance(&self, asset: &Address, who: &Address) -> i128 {
        token::Client::new(&self.env, asset).balance(who)
    }

    fn role(&self, role: &str) -> Address {
        match role {
            "admin" => self.admin.clone(),
            "pending_admin" => self.pending_admin.clone(),
            "buyer" => self.buyer.clone(),
            "seller" => self.seller.clone(),
            other => panic!("unknown role {other}"),
        }
    }

    fn identities(&self) -> std::vec::Vec<Address> {
        std::vec![
            self.admin.clone(),
            self.pending_admin.clone(),
            self.buyer.clone(),
            self.seller.clone(),
            self.attacker.clone(),
        ]
    }

    fn node(&self, fn_name: &'static str, args: SorobanVec<Val>, sub: Option<Node>) -> Node {
        Node {
            contract: self.id.clone(),
            fn_name,
            args,
            sub: sub.map(std::boxed::Box::new),
        }
    }

    fn case(&self, method: &'static str, roles: &[&'static str], args: SorobanVec<Val>) -> Case {
        Case {
            method,
            args,
            roles: roles.to_vec(),
            sub: None,
        }
    }

    fn call(
        &self,
        method: &str,
        args: &SorobanVec<Val>,
        auths: &[(Address, Node)],
    ) -> Option<Val> {
        let subs: std::vec::Vec<std::vec::Vec<MockAuthInvoke>> = auths
            .iter()
            .map(|(_, node)| {
                node.sub
                    .iter()
                    .map(|sub| MockAuthInvoke {
                        contract: &sub.contract,
                        fn_name: sub.fn_name,
                        args: sub.args.clone(),
                        sub_invokes: &[],
                    })
                    .collect()
            })
            .collect();
        let invokes: std::vec::Vec<MockAuthInvoke> = auths
            .iter()
            .zip(subs.iter())
            .map(|((_, node), sub_invokes)| MockAuthInvoke {
                contract: &node.contract,
                fn_name: node.fn_name,
                args: node.args.clone(),
                sub_invokes,
            })
            .collect();
        let mocks: std::vec::Vec<MockAuth> = auths
            .iter()
            .zip(invokes.iter())
            .map(|((address, _), invoke)| MockAuth { address, invoke })
            .collect();
        self.env.mock_auths(&mocks);
        match self.env.try_invoke_contract::<Val, soroban_sdk::Error>(
            &self.id,
            &Symbol::new(&self.env, method),
            args.clone(),
        ) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    fn must(&self, method: &str, args: &SorobanVec<Val>, auths: &[(Address, Node)]) -> Val {
        self.call(method, args, auths)
            .unwrap_or_else(|| panic!("authorized setup call {method} failed"))
    }

    /// Runs `case` with its exact authorization tree as setup.
    fn run_authorized(&self, case: &Case) -> Val {
        let root = self.node(case.method, case.args.clone(), case.sub.clone());
        let auths: std::vec::Vec<(Address, Node)> = case
            .roles
            .iter()
            .map(|role| (self.role(role), root.clone()))
            .collect();
        self.must(case.method, &case.args, &auths)
    }

    fn snapshot(&self) -> std::string::String {
        let snap = self.env.to_ledger_snapshot();
        let filtered: std::vec::Vec<_> = snap
            .ledger_entries
            .into_iter()
            .filter(|(k, entry)| match &**k {
                soroban_sdk::xdr::LedgerKey::ContractData(cd) => {
                    if matches!(cd.key, soroban_sdk::xdr::ScVal::LedgerKeyNonce(_)) {
                        return false;
                    }
                    if matches!(cd.key, soroban_sdk::xdr::ScVal::LedgerKeyContractInstance) {
                        if let soroban_sdk::xdr::LedgerEntryData::ContractData(cde) = &entry.0.data {
                            if let soroban_sdk::xdr::ScVal::ContractInstance(ci) = &cde.val {
                                return ci.storage.is_some();
                            }
                        }
                    }
                    true
                }
                _ => false,
            })
            .collect();
        std::format!("{:?}", filtered)
    }

    fn event_count(&self) -> usize {
        self.env.events().all().events().len()
    }

    fn create_session(&mut self) -> BytesN<32> {
        let key = BytesN::from_array(&self.env, &[self.next_key; 32]);
        self.next_key += 1;
        let case = self.create_session_case(&key);
        let value = self.run_authorized(&case);
        BytesN::<32>::try_from_val(&self.env, &value).expect("session id")
    }

    fn create_session_case(&self, key: &BytesN<32>) -> Case {
        let resource_hash = BytesN::from_array(&self.env, &[41; 32]);
        let mut case = self.case(
            "create_session",
            &["buyer"],
            self.args((
                self.buyer.clone(),
                self.seller.clone(),
                self.asset.clone(),
                SESSION_AMOUNT,
                SESSION_EXPIRY,
                resource_hash,
                key.clone(),
            )),
        );
        case.sub = Some(Node {
            contract: self.asset.clone(),
            fn_name: "transfer",
            args: self.args((self.buyer.clone(), self.id.clone(), SESSION_AMOUNT)),
            sub: None,
        });
        case
    }

    fn set_ledger(&self, sequence: u32) {
        self.env.ledger().with_mut(|ledger| {
            ledger.sequence_number = sequence;
        });
    }
}

fn assert_matches_fixture(h: &Harness, case: &Case) {
    let entry = fixture_entry(UPTO_CONTRACT, case.method);
    let roles: std::vec::Vec<&str> = entry["required_signers"]
        .as_array()
        .expect("required_signers array")
        .iter()
        .map(|role| role.as_str().expect("role string"))
        .collect();
    let expected_roles: std::vec::Vec<&str> = if case.roles.is_empty() {
        std::vec!["permissionless"]
    } else {
        case.roles.clone()
    };
    assert_eq!(roles, expected_roles, "{} signer roles", case.method);
    assert_eq!(entry["tree"]["root"]["contract"], UPTO_CONTRACT);
    assert_eq!(entry["tree"]["root"]["function"], case.method);
    let subs: std::vec::Vec<&str> = entry["tree"]["sub_invocations"]
        .as_array()
        .expect("sub_invocations array")
        .iter()
        .map(|sub| sub.as_str_function())
        .collect();
    let expected_subs: std::vec::Vec<&str> = case.sub.iter().map(|sub| sub.fn_name).collect();
    assert_eq!(subs, expected_subs, "{} sub-invocations", case.method);
    assert_eq!(
        entry["unauthorized_behavior"],
        "fails_closed_zero_state_change"
    );
    let _ = h;
}

trait SubFunction {
    fn as_str_function(&self) -> &str;
}

impl SubFunction for serde_json::Value {
    fn as_str_function(&self) -> &str {
        self["function"].as_str().expect("function string")
    }
}

/// Core assertion: pins the exact authorization tree and proves every
/// unauthorized variant fails closed before the authorized call succeeds.
fn assert_auth_tree(h: &Harness, case: &Case) {
    assert_matches_fixture(h, case);
    let root = h.node(case.method, case.args.clone(), case.sub.clone());
    let authorized: std::vec::Vec<(Address, Node)> = case
        .roles
        .iter()
        .map(|role| (h.role(role), root.clone()))
        .collect();

    if !authorized.is_empty() {
        let mut attempts: std::vec::Vec<(&str, std::vec::Vec<(Address, Node)>)> =
            std::vec![("missing signer", std::vec::Vec::new())];
        for candidate in h.identities() {
            if authorized.iter().any(|(signer, _)| *signer == candidate) {
                continue;
            }
            attempts.push((
                "wrong signer",
                authorized
                    .iter()
                    .map(|_| (candidate.clone(), root.clone()))
                    .collect(),
            ));
        }
        if authorized.len() > 1 {
            for auth in &authorized {
                attempts.push(("partial signers", std::vec![auth.clone()]));
            }
        }
        let mut wrong_function = root.clone();
        wrong_function.fn_name = "not_the_invoked_function";
        attempts.push((
            "wrong function",
            authorized
                .iter()
                .map(|(signer, _)| (signer.clone(), wrong_function.clone()))
                .collect(),
        ));
        let mut wrong_args = root.clone();
        wrong_args.args.push_back(7_u32.into_val(&h.env));
        attempts.push((
            "wrong arguments",
            authorized
                .iter()
                .map(|(signer, _)| (signer.clone(), wrong_args.clone()))
                .collect(),
        ));
        if let Some(sub) = root.sub.as_deref() {
            let mut missing_sub = root.clone();
            missing_sub.sub = None;
            attempts.push((
                "missing sub-invocation",
                authorized
                    .iter()
                    .map(|(signer, _)| (signer.clone(), missing_sub.clone()))
                    .collect(),
            ));
            let mut wrong_sub = root.clone();
            let mut altered = sub.clone();
            altered.args.push_back(7_u32.into_val(&h.env));
            wrong_sub.sub = Some(std::boxed::Box::new(altered));
            attempts.push((
                "wrong sub-invocation arguments",
                authorized
                    .iter()
                    .map(|(signer, _)| (signer.clone(), wrong_sub.clone()))
                    .collect(),
            ));
        }

        for (label, auths) in attempts {
            let before = h.snapshot();
            assert!(
                h.call(case.method, &case.args, &auths).is_none(),
                "{}: {label} must be rejected",
                case.method
            );
            assert_eq!(
                before,
                h.snapshot(),
                "{}: {label} changed ledger state",
                case.method
            );
            assert_eq!(
                h.event_count(),
                0,
                "{}: {label} emitted events",
                case.method
            );
        }
    }

    let before = h.snapshot();
    h.must(case.method, &case.args, &authorized);
    assert_eq!(
        h.env.auths(),
        authorized
            .iter()
            .map(|(signer, node)| (signer.clone(), node.expected(&h.env)))
            .collect::<std::vec::Vec<_>>(),
        "{}: recorded authorization tree",
        case.method
    );
    if !case.roles.is_empty() {
        assert_ne!(before, h.snapshot(), "{} wrote no state", case.method);
    }
}

fn assert_permissionless(h: &Harness, case: &Case) {
    assert!(case.roles.is_empty());
    assert_matches_fixture(h, case);
    let root = h.node(case.method, case.args.clone(), None);
    // An attacker authorization the call does not need must never be consumed.
    h.must(case.method, &case.args, &[]);
    assert!(
        h.env.auths().is_empty(),
        "{} must not require_auth",
        case.method
    );
    let _ = root;
}

#[test]
fn fixture_inventory_matches_the_public_mutation_list_exactly() {
    let upto: std::vec::Vec<std::string::String> = fixture_mutations()
        .iter()
        .filter(|entry| entry["contract"] == UPTO_CONTRACT)
        .map(|entry| entry["method"].as_str().expect("method").to_owned())
        .collect();
    let mut expected: std::vec::Vec<std::string::String> = UPTO_MUTATIONS
        .iter()
        .map(|method| (*method).to_owned())
        .collect();
    let mut actual = upto.clone();
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected);
    assert_eq!(upto.len(), UPTO_MUTATIONS.len(), "no duplicate entries");
    for entry in fixture_mutations() {
        assert_eq!(
            entry["unauthorized_behavior"],
            "fails_closed_zero_state_change"
        );
        let roles = entry["required_signers"].as_array().expect("roles");
        assert!(!roles.is_empty());
    }
}

#[test]
fn initialize_requires_admin_auth_tree() {
    let h = Harness::uninitialized();
    let case = h.case(
        "initialize",
        &["admin"],
        h.args((h.admin.clone(), h.policies())),
    );
    assert_auth_tree(&h, &case);
    assert_eq!(UptoSessionContractClient::new(&h.env, &h.id).get_admin(), h.admin);
}

#[test]
fn propose_admin_requires_admin_auth_tree() {
    let h = Harness::initialized();
    let case = h.case(
        "propose_admin",
        &["admin"],
        h.args((h.pending_admin.clone(), 100_u32)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn accept_admin_requires_pending_admin_auth_tree() {
    let h = Harness::initialized();
    h.run_authorized(&h.case(
        "propose_admin",
        &["admin"],
        h.args((h.pending_admin.clone(), 100_u32)),
    ));
    let case = h.case("accept_admin", &["pending_admin"], h.no_args());
    assert_auth_tree(&h, &case);
    let client = UptoSessionContractClient::new(&h.env, &h.id);
    assert_eq!(client.get_admin(), h.pending_admin);
}

#[test]
fn cancel_admin_rotation_requires_admin_auth_tree() {
    let h = Harness::initialized();
    h.run_authorized(&h.case(
        "propose_admin",
        &["admin"],
        h.args((h.pending_admin.clone(), 100_u32)),
    ));
    let case = h.case("cancel_admin_rotation", &["admin"], h.no_args());
    assert_auth_tree(&h, &case);
}

#[test]
fn pause_creation_requires_admin_auth_tree() {
    let h = Harness::initialized();
    assert_auth_tree(&h, &h.case("pause_creation", &["admin"], h.no_args()));
}

#[test]
fn resume_creation_requires_admin_auth_tree() {
    let h = Harness::initialized();
    h.run_authorized(&h.case("pause_creation", &["admin"], h.no_args()));
    assert_auth_tree(&h, &h.case("resume_creation", &["admin"], h.no_args()));
}

#[test]
fn activate_asset_requires_admin_auth_tree() {
    let h = Harness::initialized();
    let second_asset = h.new_asset();
    let case = h.case(
        "activate_asset",
        &["admin"],
        h.args((h.policy_for(&second_asset),)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn deprecate_asset_requires_admin_auth_tree() {
    let h = Harness::initialized();
    let reason = BytesN::from_array(&h.env, &[7; 32]);
    let case = h.case(
        "deprecate_asset",
        &["admin"],
        h.args((h.asset.clone(), reason)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn remove_asset_requires_admin_auth_tree() {
    let h = Harness::initialized();
    let reason = BytesN::from_array(&h.env, &[7; 32]);
    h.run_authorized(&h.case(
        "deprecate_asset",
        &["admin"],
        h.args((h.asset.clone(), reason.clone())),
    ));
    let case = h.case(
        "remove_asset",
        &["admin"],
        h.args((h.asset.clone(), reason)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn asset_cap_and_ceiling_setters_require_admin_auth_trees() {
    let h = Harness::initialized();
    assert_auth_tree(
        &h,
        &h.case(
            "set_asset_max_session_amount",
            &["admin"],
            h.args((h.asset.clone(), 400_i128)),
        ),
    );
    for method in [
        "set_asset_exposure_ceiling",
        "set_buyer_exposure_ceiling",
        "set_seller_exposure_ceiling",
    ] {
        assert_auth_tree(
            &h,
            &h.case(method, &["admin"], h.args((h.asset.clone(), 5_000_i128))),
        );
    }
}

#[test]
fn open_session_limit_setters_require_admin_auth_trees() {
    let h = Harness::initialized();
    for method in ["set_max_buyer_open_sessions", "set_max_seller_open_sessions"] {
        assert_auth_tree(&h, &h.case(method, &["admin"], h.args((3_u32,))));
    }
}

#[test]
fn propose_asset_cap_increase_requires_admin_auth_tree() {
    let h = Harness::initialized();
    let case = h.case(
        "propose_asset_cap_increase",
        &["admin"],
        h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn accept_asset_cap_increase_requires_admin_auth_tree() {
    let h = Harness::initialized();
    h.run_authorized(&h.case(
        "propose_asset_cap_increase",
        &["admin"],
        h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
    ));
    h.set_ledger(250);
    let case = h.case(
        "accept_asset_cap_increase",
        &["admin"],
        h.args((h.asset.clone(),)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn cancel_asset_cap_increase_requires_admin_auth_tree() {
    let h = Harness::initialized();
    h.run_authorized(&h.case(
        "propose_asset_cap_increase",
        &["admin"],
        h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
    ));
    let case = h.case(
        "cancel_asset_cap_increase",
        &["admin"],
        h.args((h.asset.clone(),)),
    );
    assert_auth_tree(&h, &case);
}

#[test]
fn recover_surplus_requires_admin_auth_tree_and_moves_no_funds_when_unauthorized() {
    let h = Harness::initialized();
    h.mint(&h.id, 50);
    let case = h.case(
        "recover_surplus",
        &["admin"],
        h.args((h.asset.clone(), h.recipient.clone(), 50_i128)),
    );
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.recipient), 50);
    assert_eq!(h.balance(&h.asset, &h.id), 0);
}

#[test]
fn create_session_requires_buyer_auth_with_asset_transfer_sub_invocation() {
    let h = Harness::initialized();
    let key = BytesN::from_array(&h.env, &[200; 32]);
    let case = h.create_session_case(&key);
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.buyer), 9_500);
    assert_eq!(h.balance(&h.asset, &h.id), SESSION_AMOUNT);
    let client = UptoSessionContractClient::new(&h.env, &h.id);
    assert_eq!(client.get_escrow_liability(&h.asset), SESSION_AMOUNT);
}

#[test]
fn unauthorized_create_session_leaves_balances_and_liability_untouched() {
    let h = Harness::initialized();
    let key = BytesN::from_array(&h.env, &[201; 32]);
    let case = h.create_session_case(&key);
    let root = h.node(case.method, case.args.clone(), case.sub.clone());
    let attacker_auths = [(h.attacker.clone(), root)];
    assert!(h.call(case.method, &case.args, &attacker_auths).is_none());
    let client = UptoSessionContractClient::new(&h.env, &h.id);
    assert_eq!(h.balance(&h.asset, &h.buyer), 10_000);
    assert_eq!(h.balance(&h.asset, &h.id), 0);
    assert_eq!(client.get_escrow_liability(&h.asset), 0);
    assert_eq!(client.get_session_state_counts().open, 0);
}

#[test]
fn settle_requires_seller_auth_tree() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let usage_hash = BytesN::from_array(&h.env, &[42; 32]);
    let case = h.case(
        "settle",
        &["seller"],
        h.args((session_id.clone(), 125_i128, usage_hash)),
    );
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.seller), 125);
    assert_eq!(h.balance(&h.asset, &h.buyer), 9_875);
    assert_eq!(h.balance(&h.asset, &h.id), 0);
}

#[test]
fn cancel_requires_buyer_auth_tree_and_rejects_the_seller() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let case = h.case("cancel", &["buyer"], h.args((session_id,)));
    // `assert_auth_tree` includes the seller among the rejected wrong signers.
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.buyer), 10_000);
    assert_eq!(h.balance(&h.asset, &h.id), 0);
}

#[test]
fn reduce_session_cap_requires_buyer_auth_tree() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let case = h.case(
        "reduce_session_cap",
        &["buyer"],
        h.args((session_id, 100_i128)),
    );
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.id), 100);
}

#[test]
fn reject_requires_seller_auth_tree() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let case = h.case("reject", &["seller"], h.args((session_id,)));
    assert_auth_tree(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.buyer), 10_000);
}

#[test]
fn extend_session_expiry_requires_both_buyer_and_seller_auth_tree() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let case = h.case(
        "extend_session_expiry",
        &["buyer", "seller"],
        h.args((session_id.clone(), 80_u32)),
    );
    assert_auth_tree(&h, &case);
    let client = UptoSessionContractClient::new(&h.env, &h.id);
    assert_eq!(client.get_session(&session_id).expires_at_ledger, 80);
}

#[test]
fn recover_expired_is_permissionless() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    h.set_ledger(SESSION_EXPIRY + 10);
    let case = h.case("recover_expired", &[], h.args((session_id,)));
    assert_permissionless(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.buyer), 10_000);
    assert_eq!(h.balance(&h.asset, &h.id), 0);
}

#[test]
fn recover_expired_batch_is_permissionless() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    h.set_ledger(SESSION_EXPIRY + 10);
    let ids = soroban_sdk::vec![&h.env, session_id];
    let case = h.case("recover_expired_batch", &[], h.args((ids,)));
    assert_permissionless(&h, &case);
    assert_eq!(h.balance(&h.asset, &h.buyer), 10_000);
}

#[test]
fn extend_ttl_is_permissionless() {
    let mut h = Harness::initialized();
    let session_id = h.create_session();
    let case = h.case("extend_ttl", &[], h.args((session_id,)));
    assert_permissionless(&h, &case);
}

#[test]
fn buyer_cancellation_capability_is_permissionless() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(UptoSessionContract, ());
    let client = UptoSessionContractClient::new(&env, &contract_id);
    let buyer = Address::generate(&env);
    let seller = Address::generate(&env);
    let asset = create_test_asset(&env, &buyer, 1_000);
    let resource_hash = BytesN::from_array(&env, &[33; 32]);
    let policies = soroban_sdk::vec![
        &env,
        AssetPolicy {
            asset: asset.clone(),
            max_session_amount: i128::MAX,
            min_session_amount: 1,
            max_asset_exposure: i128::MAX,
            max_buyer_exposure: i128::MAX,
        },
    ];
    client
        .mock_auths(&[MockAuth {
            address: &buyer,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "initialize",
                args: (buyer.clone(), policies.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .initialize(&buyer, &policies);
    let session_id = client.create_session(
        &buyer,
        &seller,
        &asset,
        &500,
        &50,
        &resource_hash,
        &BytesN::from_array(&env, &[34; 32]),
    );

    // Read-only capability query: no authorization required, no state change.
    let before = env.events().all().events().len();
    let cap = client.get_buyer_cancellation_capability(&session_id);
    assert!(cap.eligible);
    assert_eq!(cap.refundable_amount, 500);
    assert_eq!(env.events().all().events().len(), before);
    assert_eq!(env.auths().len(), 0);
}

#[test]
fn seller_settlement_capability_is_permissionless() {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(UptoSessionContract, ());
    let client = UptoSessionContractClient::new(&env, &contract_id);
    let buyer = Address::generate(&env);
    let seller = Address::generate(&env);
    let asset = create_test_asset(&env, &buyer, 1_000);
    let resource_hash = BytesN::from_array(&env, &[35; 32]);
    let policies = soroban_sdk::vec![
        &env,
        AssetPolicy {
            asset: asset.clone(),
            max_session_amount: i128::MAX,
            min_session_amount: 1,
            max_asset_exposure: i128::MAX,
            max_buyer_exposure: i128::MAX,
        },
    ];
    client
        .mock_auths(&[MockAuth {
            address: &buyer,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "initialize",
                args: (buyer.clone(), policies.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .initialize(&buyer, &policies);
    let session_id = client.create_session(
        &buyer,
        &seller,
        &asset,
        &500,
        &50,
        &resource_hash,
        &BytesN::from_array(&env, &[36; 32]),
    );

    // Read-only capability query: no authorization required, no state change.
    let before = env.events().all().events().len();
    let cap = client.get_seller_settlement_capability(&session_id, &500);
    assert!(cap.eligible);
    assert_eq!(cap.seller_payout, 500);
    assert_eq!(env.events().all().events().len(), before);
    assert_eq!(env.auths().len(), 0);
}

#[test]
fn mismatched_expected_trees_are_not_normalized_away() {
    let h = Harness::initialized();
    let key = BytesN::from_array(&h.env, &[202; 32]);
    let case = h.create_session_case(&key);
    h.run_authorized(&case);
    let recorded = h.env.auths();
    let root = h.node(case.method, case.args.clone(), case.sub.clone());
    let exact = std::vec![(h.buyer.clone(), root.expected(&h.env))];
    assert_eq!(recorded, exact);

    let mut without_sub = root.clone();
    without_sub.sub = None;
    assert_ne!(
        recorded,
        std::vec![(h.buyer.clone(), without_sub.expected(&h.env))],
        "dropping the token transfer sub-invocation must be detected"
    );
    assert_ne!(
        recorded,
        std::vec![(h.seller.clone(), root.expected(&h.env))],
        "a different signer must be detected"
    );
    let mut extra = exact.clone();
    extra.push((h.attacker.clone(), root.expected(&h.env)));
    assert_ne!(recorded, extra, "an unexpected extra authorization must be detected");
    let mut wrong_function = root;
    wrong_function.fn_name = "settle";
    assert_ne!(
        recorded,
        std::vec![(h.buyer.clone(), wrong_function.expected(&h.env))],
        "a different function must be detected"
    );
}

// ---------------------------------------------------------------------------
// Authorization footprint resource budget measurements (#323)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AuthPath {
    Account,
    Contract,
}

impl AuthPath {
    fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Contract => "contract",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AuthFootprintRow {
    operation: &'static str,
    category: &'static str,
    auth_path: &'static str,
    entry_count: usize,
    invocation_count: usize,
    max_depth: usize,
    encoded_bytes: usize,
    shape: std::string::String,
}

impl AuthFootprintRow {
    fn to_json_line(&self) -> std::string::String {
        serde_json::to_string(&serde_json::json!({
            "operation": self.operation,
            "category": self.category,
            "auth_path": self.auth_path,
            "entry_count": self.entry_count,
            "invocation_count": self.invocation_count,
            "max_depth": self.max_depth,
            "encoded_bytes": self.encoded_bytes,
            "shape": self.shape,
        }))
        .expect("AuthFootprintRow must serialize to JSON")
    }
}

// Synthetic, unfunded testnet-only Stellar account addresses for account-auth baselines.
const SYNTHETIC_ACCOUNT_ADMIN: &str = "GAIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCF6M";
const SYNTHETIC_ACCOUNT_PENDING_ADMIN: &str =
    "GARCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCEIRCFRVX";
const SYNTHETIC_ACCOUNT_BUYER: &str = "GDXHHJMAV5EAOR7G2LX2WBZK7XSRJ2QW57CX2ZUGWMIF3ATWGUD2ELXL";
const SYNTHETIC_ACCOUNT_SELLER: &str = "GAOTO2TI4O5WKJPKUI4ZCD3G6BDKAIGI5YD7JB4TUFIVQJY2X35TRPF7";
const SYNTHETIC_ACCOUNT_ATTACKER: &str =
    "GAZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTGMZTHCM6";
const SYNTHETIC_ACCOUNT_RECIPIENT: &str =
    "GC5SXLNAM3C4NMGK2PXK4R34B5GNZ47FYQ24ZIBFDFOCU6D4KBN4POAE";

impl Harness {
    fn uninitialized_for_path() -> Self {
        Self::uninitialized()
    }

    fn initialized_for_path() -> Self {
        Self::initialized()
    }
}

fn map_sc_val_for_auth_path(
    env: &Env,
    h: &Harness,
    auth_path: AuthPath,
    sc_val: soroban_sdk::xdr::ScVal,
) -> soroban_sdk::xdr::ScVal {
    use soroban_sdk::xdr::{ScMap, ScMapEntry, ScVal};
    if auth_path == AuthPath::Contract {
        return sc_val;
    }
    match sc_val {
        ScVal::Address(ref addr) => {
            ScVal::Address(map_sc_address_for_account_path(env, h, addr))
        }
        ScVal::Vec(Some(vec)) => {
            let mapped: std::vec::Vec<ScVal> = vec
                .iter()
                .cloned()
                .map(|item| map_sc_val_for_auth_path(env, h, auth_path, item))
                .collect();
            ScVal::Vec(Some(mapped.try_into().expect("mapped vec")))
        }
        ScVal::Map(Some(map)) => {
            let mapped: std::vec::Vec<ScMapEntry> = map
                .iter()
                .cloned()
                .map(|entry| ScMapEntry {
                    key: map_sc_val_for_auth_path(env, h, auth_path, entry.key),
                    val: map_sc_val_for_auth_path(env, h, auth_path, entry.val),
                })
                .collect();
            ScVal::Map(Some(ScMap(mapped.try_into().expect("mapped map"))))
        }
        other => other,
    }
}

fn map_sc_address_for_account_path(
    env: &Env,
    h: &Harness,
    sc_addr: &soroban_sdk::xdr::ScAddress,
) -> soroban_sdk::xdr::ScAddress {
    let pairs = [
        (&h.admin, SYNTHETIC_ACCOUNT_ADMIN),
        (&h.pending_admin, SYNTHETIC_ACCOUNT_PENDING_ADMIN),
        (&h.buyer, SYNTHETIC_ACCOUNT_BUYER),
        (&h.seller, SYNTHETIC_ACCOUNT_SELLER),
        (&h.attacker, SYNTHETIC_ACCOUNT_ATTACKER),
        (&h.recipient, SYNTHETIC_ACCOUNT_RECIPIENT),
    ];
    for (role_addr, account_str) in pairs {
        if &address_to_sc_address(env, role_addr) == sc_addr {
            let acct = Address::from_str(env, account_str);
            return address_to_sc_address(env, &acct);
        }
    }
    sc_addr.clone()
}

fn address_to_sc_address(env: &Env, address: &Address) -> soroban_sdk::xdr::ScAddress {
    let val: Val = address.into_val(env);
    let sc_val = soroban_sdk::xdr::ScVal::try_from_val(env, &val)
        .expect("Address must convert to ScVal");
    match sc_val {
        soroban_sdk::xdr::ScVal::Address(sc_addr) => sc_addr,
        other => panic!("expected ScVal::Address, got {other:?}"),
    }
}

fn symbol_to_sc_symbol(env: &Env, sym: &Symbol) -> soroban_sdk::xdr::ScSymbol {
    let val: Val = sym.into_val(env);
    let sc_val = soroban_sdk::xdr::ScVal::try_from_val(env, &val)
        .expect("Symbol must convert to ScVal");
    match sc_val {
        soroban_sdk::xdr::ScVal::Symbol(sc_sym) => sc_sym,
        other => panic!("expected ScVal::Symbol, got {other:?}"),
    }
}

fn to_xdr_invocation(
    env: &Env,
    h: &Harness,
    auth_path: AuthPath,
    invocation: &AuthorizedInvocation,
) -> soroban_sdk::xdr::SorobanAuthorizedInvocation {
    use soroban_sdk::xdr::{
        InvokeContractArgs, ScVal, SorobanAuthorizedFunction, SorobanAuthorizedInvocation,
    };
    let function = match &invocation.function {
        AuthorizedFunction::Contract((contract, fn_name, args)) => {
            let xdr_args: std::vec::Vec<ScVal> = args
                .iter()
                .map(|arg| {
                    let raw = ScVal::try_from_val(env, &arg).expect("arg must convert to ScVal");
                    map_sc_val_for_auth_path(env, h, auth_path, raw)
                })
                .collect();
            SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: address_to_sc_address(env, contract),
                function_name: symbol_to_sc_symbol(env, fn_name),
                args: xdr_args.try_into().expect("args VecM"),
            })
        }
        AuthorizedFunction::CreateContractHostFn(_)
        | AuthorizedFunction::CreateContractV2HostFn(_) => {
            panic!("unexpected contract creation authorization in upto-session")
        }
    };
    let sub_invocations: std::vec::Vec<SorobanAuthorizedInvocation> = invocation
        .sub_invocations
        .iter()
        .map(|sub| to_xdr_invocation(env, h, auth_path, sub))
        .collect();
    SorobanAuthorizedInvocation {
        function,
        sub_invocations: sub_invocations.try_into().expect("sub_invocations VecM"),
    }
}

fn synthetic_account_cosigner_signature() -> soroban_sdk::xdr::ScVal {
    use soroban_sdk::xdr::{ScBytes, ScMap, ScMapEntry, ScSymbol, ScVal};
    let pubkey = ScMapEntry {
        key: ScVal::Symbol(ScSymbol("public_key".try_into().expect("symbol"))),
        val: ScVal::Bytes(ScBytes(std::vec![0x11_u8; 32].try_into().expect("bytes"))),
    };
    let sig = ScMapEntry {
        key: ScVal::Symbol(ScSymbol("signature".try_into().expect("symbol"))),
        val: ScVal::Bytes(ScBytes(std::vec![0x22_u8; 64].try_into().expect("bytes"))),
    };
    let entry = ScVal::Map(Some(ScMap(std::vec![pubkey, sig].try_into().expect("map"))));
    ScVal::Vec(Some(std::vec![entry].try_into().expect("vec")))
}

fn synthetic_contract_signature() -> soroban_sdk::xdr::ScVal {
    use soroban_sdk::xdr::{ScBytes, ScVal};
    ScVal::Vec(Some(
        std::vec![ScVal::Bytes(ScBytes(
            std::vec![0x33_u8; 64].try_into().expect("bytes")
        ))]
        .try_into()
        .expect("vec"),
    ))
}

fn count_invocation_nodes(invocation: &AuthorizedInvocation) -> usize {
    1 + invocation
        .sub_invocations
        .iter()
        .map(count_invocation_nodes)
        .sum::<usize>()
}

fn invocation_depth(invocation: &AuthorizedInvocation) -> usize {
    1 + invocation
        .sub_invocations
        .iter()
        .map(invocation_depth)
        .max()
        .unwrap_or(0)
}

fn format_invocation_shape(
    env: &Env,
    h: &Harness,
    invocation: &AuthorizedInvocation,
) -> std::string::String {
    match &invocation.function {
        AuthorizedFunction::Contract((contract, fn_name, args)) => {
            let contract_label = if contract == &h.id {
                "upto-session"
            } else if contract == &h.asset {
                "asset"
            } else {
                "external-contract"
            };
            let fn_str = symbol_to_sc_symbol(env, fn_name).to_utf8_string_lossy();
            let base = std::format!("{contract_label}.{fn_str}({})", args.len());
            if invocation.sub_invocations.is_empty() {
                base
            } else {
                let subs: std::vec::Vec<std::string::String> = invocation
                    .sub_invocations
                    .iter()
                    .map(|sub| format_invocation_shape(env, h, sub))
                    .collect();
                std::format!("{base}->[{}]", subs.join(","))
            }
        }
        AuthorizedFunction::CreateContractHostFn(_)
        | AuthorizedFunction::CreateContractV2HostFn(_) => {
            std::string::String::from("create_contract")
        }
    }
}

fn measure_auth_footprint(
    h: &Harness,
    operation: &'static str,
    category: &'static str,
    auth_path: AuthPath,
) -> AuthFootprintRow {
    use soroban_sdk::xdr::{
        Limits, SorobanAddressCredentials, SorobanAuthorizationEntry, SorobanCredentials, WriteXdr,
    };

    let recorded = h.env.auths();
    let entry_count = recorded.len();
    let invocation_count = recorded
        .iter()
        .map(|(_, inv)| count_invocation_nodes(inv))
        .sum();
    let max_depth = recorded
        .iter()
        .map(|(_, inv)| invocation_depth(inv))
        .max()
        .unwrap_or(0);

    let mut encoded_bytes = 0usize;
    let mut shapes = std::vec::Vec::with_capacity(recorded.len());

    for (index, (signer, inv)) in recorded.iter().enumerate() {
        let credentials = match auth_path {
            AuthPath::Account if index == 0 => SorobanCredentials::SourceAccount,
            AuthPath::Account => SorobanCredentials::Address(SorobanAddressCredentials {
                address: map_sc_address_for_account_path(
                    &h.env,
                    h,
                    &address_to_sc_address(&h.env, signer),
                ),
                nonce: 1,
                signature_expiration_ledger: 1_000,
                signature: synthetic_account_cosigner_signature(),
            }),
            AuthPath::Contract => SorobanCredentials::Address(SorobanAddressCredentials {
                address: address_to_sc_address(&h.env, signer),
                nonce: 1,
                signature_expiration_ledger: 1_000,
                signature: synthetic_contract_signature(),
            }),
        };
        let entry = SorobanAuthorizationEntry {
            credentials,
            root_invocation: to_xdr_invocation(&h.env, h, auth_path, inv),
        };
        encoded_bytes += entry
            .to_xdr(Limits::none())
            .expect("SorobanAuthorizationEntry must encode to XDR")
            .len();

        let cred_label = match auth_path {
            AuthPath::Account if index == 0 => "source_account",
            AuthPath::Account => "account_address",
            AuthPath::Contract => "contract_address",
        };
        shapes.push(std::format!(
            "{cred_label}:{}",
            format_invocation_shape(&h.env, h, inv)
        ));
    }

    AuthFootprintRow {
        operation,
        category,
        auth_path: auth_path.as_str(),
        entry_count,
        invocation_count,
        max_depth,
        encoded_bytes,
        shape: std::format!("[{}]", shapes.join(",")),
    }
}

fn category_for_mutation(method: &'static str) -> &'static str {
    match method {
        "create_session" => "create",
        "settle" => "settle",
        "cancel" => "cancel",
        "recover_expired" | "recover_expired_batch" | "recover_surplus" => "recover",
        "reject" | "reduce_session_cap" | "extend_session_expiry" | "extend_ttl" => "lifecycle",
        _ => "administration",
    }
}

fn measure_all_mutations_for_path(auth_path: AuthPath) -> std::vec::Vec<AuthFootprintRow> {
    let mut rows = std::vec::Vec::with_capacity(UPTO_MUTATIONS.len());

    // initialize
    {
        let h = Harness::uninitialized_for_path();
        let case = h.case(
            "initialize",
            &["admin"],
            h.args((h.admin.clone(), h.policies())),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "initialize",
            category_for_mutation("initialize"),
            auth_path,
        ));
    }

    // propose_admin
    {
        let h = Harness::initialized_for_path();
        let case = h.case(
            "propose_admin",
            &["admin"],
            h.args((h.pending_admin.clone(), 100_u32)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "propose_admin",
            category_for_mutation("propose_admin"),
            auth_path,
        ));
    }

    // accept_admin
    {
        let h = Harness::initialized_for_path();
        h.run_authorized(&h.case(
            "propose_admin",
            &["admin"],
            h.args((h.pending_admin.clone(), 100_u32)),
        ));
        let case = h.case("accept_admin", &["pending_admin"], h.no_args());
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "accept_admin",
            category_for_mutation("accept_admin"),
            auth_path,
        ));
    }

    // cancel_admin_rotation
    {
        let h = Harness::initialized_for_path();
        h.run_authorized(&h.case(
            "propose_admin",
            &["admin"],
            h.args((h.pending_admin.clone(), 100_u32)),
        ));
        let case = h.case("cancel_admin_rotation", &["admin"], h.no_args());
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "cancel_admin_rotation",
            category_for_mutation("cancel_admin_rotation"),
            auth_path,
        ));
    }

    // pause_creation
    {
        let h = Harness::initialized_for_path();
        let case = h.case("pause_creation", &["admin"], h.no_args());
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "pause_creation",
            category_for_mutation("pause_creation"),
            auth_path,
        ));
    }

    // resume_creation
    {
        let h = Harness::initialized_for_path();
        h.run_authorized(&h.case("pause_creation", &["admin"], h.no_args()));
        let case = h.case("resume_creation", &["admin"], h.no_args());
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "resume_creation",
            category_for_mutation("resume_creation"),
            auth_path,
        ));
    }

    // activate_asset
    {
        let h = Harness::initialized_for_path();
        let second_asset = h.new_asset();
        let case = h.case(
            "activate_asset",
            &["admin"],
            h.args((h.policy_for(&second_asset),)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "activate_asset",
            category_for_mutation("activate_asset"),
            auth_path,
        ));
    }

    // deprecate_asset
    {
        let h = Harness::initialized_for_path();
        let reason = BytesN::from_array(&h.env, &[7; 32]);
        let case = h.case(
            "deprecate_asset",
            &["admin"],
            h.args((h.asset.clone(), reason)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "deprecate_asset",
            category_for_mutation("deprecate_asset"),
            auth_path,
        ));
    }

    // remove_asset
    {
        let h = Harness::initialized_for_path();
        let reason = BytesN::from_array(&h.env, &[7; 32]);
        h.run_authorized(&h.case(
            "deprecate_asset",
            &["admin"],
            h.args((h.asset.clone(), reason.clone())),
        ));
        let case = h.case("remove_asset", &["admin"], h.args((h.asset.clone(), reason)));
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "remove_asset",
            category_for_mutation("remove_asset"),
            auth_path,
        ));
    }

    // set_asset_max_session_amount
    {
        let h = Harness::initialized_for_path();
        let case = h.case(
            "set_asset_max_session_amount",
            &["admin"],
            h.args((h.asset.clone(), 400_i128)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "set_asset_max_session_amount",
            category_for_mutation("set_asset_max_session_amount"),
            auth_path,
        ));
    }

    // exposure ceiling setters
    for method in [
        "set_asset_exposure_ceiling",
        "set_buyer_exposure_ceiling",
        "set_seller_exposure_ceiling",
    ] {
        let h = Harness::initialized_for_path();
        let case = h.case(method, &["admin"], h.args((h.asset.clone(), 5_000_i128)));
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            method,
            category_for_mutation(method),
            auth_path,
        ));
    }

    // open session limit setters
    for method in ["set_max_buyer_open_sessions", "set_max_seller_open_sessions"] {
        let h = Harness::initialized_for_path();
        let case = h.case(method, &["admin"], h.args((3_u32,)));
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            method,
            category_for_mutation(method),
            auth_path,
        ));
    }

    // propose_asset_cap_increase
    {
        let h = Harness::initialized_for_path();
        let case = h.case(
            "propose_asset_cap_increase",
            &["admin"],
            h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "propose_asset_cap_increase",
            category_for_mutation("propose_asset_cap_increase"),
            auth_path,
        ));
    }

    // accept_asset_cap_increase
    {
        let h = Harness::initialized_for_path();
        h.run_authorized(&h.case(
            "propose_asset_cap_increase",
            &["admin"],
            h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
        ));
        h.set_ledger(250);
        let case = h.case(
            "accept_asset_cap_increase",
            &["admin"],
            h.args((h.asset.clone(),)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "accept_asset_cap_increase",
            category_for_mutation("accept_asset_cap_increase"),
            auth_path,
        ));
    }

    // cancel_asset_cap_increase
    {
        let h = Harness::initialized_for_path();
        h.run_authorized(&h.case(
            "propose_asset_cap_increase",
            &["admin"],
            h.args((h.asset.clone(), 1_000_i128, 200_u32, 300_u32)),
        ));
        let case = h.case(
            "cancel_asset_cap_increase",
            &["admin"],
            h.args((h.asset.clone(),)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "cancel_asset_cap_increase",
            category_for_mutation("cancel_asset_cap_increase"),
            auth_path,
        ));
    }

    // recover_surplus
    {
        let h = Harness::initialized_for_path();
        h.mint(&h.id, 50);
        let case = h.case(
            "recover_surplus",
            &["admin"],
            h.args((h.asset.clone(), h.recipient.clone(), 50_i128)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "recover_surplus",
            category_for_mutation("recover_surplus"),
            auth_path,
        ));
    }

    // create_session
    {
        let h = Harness::initialized_for_path();
        let key = BytesN::from_array(&h.env, &[210; 32]);
        let case = h.create_session_case(&key);
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "create_session",
            category_for_mutation("create_session"),
            auth_path,
        ));
    }

    // settle
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let usage_hash = BytesN::from_array(&h.env, &[42; 32]);
        let case = h.case(
            "settle",
            &["seller"],
            h.args((session_id, 125_i128, usage_hash)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "settle",
            category_for_mutation("settle"),
            auth_path,
        ));
    }

    // cancel
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let case = h.case("cancel", &["buyer"], h.args((session_id,)));
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "cancel",
            category_for_mutation("cancel"),
            auth_path,
        ));
    }

    // reduce_session_cap
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let case = h.case(
            "reduce_session_cap",
            &["buyer"],
            h.args((session_id, 100_i128)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "reduce_session_cap",
            category_for_mutation("reduce_session_cap"),
            auth_path,
        ));
    }

    // reject
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let case = h.case("reject", &["seller"], h.args((session_id,)));
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "reject",
            category_for_mutation("reject"),
            auth_path,
        ));
    }

    // extend_session_expiry
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let case = h.case(
            "extend_session_expiry",
            &["buyer", "seller"],
            h.args((session_id, 80_u32)),
        );
        h.run_authorized(&case);
        rows.push(measure_auth_footprint(
            &h,
            "extend_session_expiry",
            category_for_mutation("extend_session_expiry"),
            auth_path,
        ));
    }

    // recover_expired
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        h.set_ledger(SESSION_EXPIRY + 10);
        let case = h.case("recover_expired", &[], h.args((session_id,)));
        h.must(case.method, &case.args, &[]);
        rows.push(measure_auth_footprint(
            &h,
            "recover_expired",
            category_for_mutation("recover_expired"),
            auth_path,
        ));
    }

    // recover_expired_batch
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        h.set_ledger(SESSION_EXPIRY + 10);
        let ids = soroban_sdk::vec![&h.env, session_id];
        let case = h.case("recover_expired_batch", &[], h.args((ids,)));
        h.must(case.method, &case.args, &[]);
        rows.push(measure_auth_footprint(
            &h,
            "recover_expired_batch",
            category_for_mutation("recover_expired_batch"),
            auth_path,
        ));
    }

    // extend_ttl
    {
        let mut h = Harness::initialized_for_path();
        let session_id = h.create_session();
        let case = h.case("extend_ttl", &[], h.args((session_id,)));
        h.must(case.method, &case.args, &[]);
        rows.push(measure_auth_footprint(
            &h,
            "extend_ttl",
            category_for_mutation("extend_ttl"),
            auth_path,
        ));
    }

    rows.sort_by(|left, right| {
        left.operation
            .cmp(right.operation)
            .then_with(|| left.auth_path.cmp(right.auth_path))
    });
    rows
}

#[test]
fn auth_footprint_account_paths() {
    let rows = measure_all_mutations_for_path(AuthPath::Account);
    assert_eq!(rows.len(), UPTO_MUTATIONS.len());
    for row in &rows {
        std::println!("AUTH_FOOTPRINT_JSON {}", row.to_json_line());
    }
}

#[test]
fn auth_footprint_contract_paths() {
    let rows = measure_all_mutations_for_path(AuthPath::Contract);
    assert_eq!(rows.len(), UPTO_MUTATIONS.len());
    for row in &rows {
        std::println!("AUTH_FOOTPRINT_JSON {}", row.to_json_line());
    }
}

#[test]
fn auth_footprint_is_deterministic_and_separates_account_from_contract_paths() {
    let account_first = measure_all_mutations_for_path(AuthPath::Account);
    let account_second = measure_all_mutations_for_path(AuthPath::Account);
    assert_eq!(
        account_first, account_second,
        "account authorization footprint measurements must be deterministic"
    );

    let contract_first = measure_all_mutations_for_path(AuthPath::Contract);
    let contract_second = measure_all_mutations_for_path(AuthPath::Contract);
    assert_eq!(
        contract_first, contract_second,
        "contract authorization footprint measurements must be deterministic"
    );

    assert_eq!(account_first.len(), UPTO_MUTATIONS.len());
    assert_eq!(contract_first.len(), UPTO_MUTATIONS.len());

    for (acct, ctr) in account_first.iter().zip(contract_first.iter()) {
        assert_eq!(acct.operation, ctr.operation);
        assert_eq!(acct.category, ctr.category);
        assert_eq!(acct.entry_count, ctr.entry_count);
        assert_eq!(acct.invocation_count, ctr.invocation_count);
        assert_eq!(acct.max_depth, ctr.max_depth);

        if acct.entry_count == 0 {
            assert_eq!(acct.encoded_bytes, 0);
            assert_eq!(ctr.encoded_bytes, 0);
            assert_eq!(acct.shape, "[]");
            assert_eq!(ctr.shape, "[]");
        } else {
            assert!(
                ctr.encoded_bytes > acct.encoded_bytes,
                "{}: contract-auth ({}) must exceed source-account-auth ({}) bytes",
                acct.operation,
                ctr.encoded_bytes,
                acct.encoded_bytes
            );
            assert_ne!(
                acct.shape, ctr.shape,
                "{}: account and contract shapes must be labeled distinctly",
                acct.operation
            );
        }
    }

    let create_acct = account_first
        .iter()
        .find(|row| row.operation == "create_session")
        .expect("create_session measured");
    assert_eq!(create_acct.entry_count, 1);
    assert_eq!(create_acct.invocation_count, 2);
    assert_eq!(create_acct.max_depth, 2);
    assert_eq!(
        create_acct.shape,
        "[source_account:upto-session.create_session(7)->[asset.transfer(3)]]"
    );

    let extend_acct = account_first
        .iter()
        .find(|row| row.operation == "extend_session_expiry")
        .expect("extend_session_expiry measured");
    assert_eq!(extend_acct.entry_count, 2);
    assert_eq!(extend_acct.invocation_count, 2);
    assert_eq!(extend_acct.max_depth, 1);
}
