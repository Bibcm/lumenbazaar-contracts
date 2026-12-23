# Audit Readiness

This package describes the current review boundary for LumenBazaar contracts.

## Public Interface Freeze

The review target is the `upto-session` contract public interface:

- `interface_version()` -> `3`
- `initialize(admin, asset_policies)`
- `get_asset_max_session_amount(asset)`
- `set_asset_max_session_amount(asset, max_session_amount)`
- `activate_asset(policy)`
- `get_asset_policy(asset)`
- `get_admin()`
- `get_admin_rotation()`
- `propose_admin(pending_admin, expires_at_ledger)`
- `accept_admin()`
- `cancel_admin_rotation()`
- `get_configuration()`
- `create_session(buyer, seller, asset, max_amount, expires_at_ledger, resource_hash)`
- `deprecate_asset(asset)`
- `remove_asset(asset)`
- `get_session(session_id)`
- `get_session_batch(session_ids)`
- `get_escrow_liability(asset)`
- `get_active_session_liability(asset, cursor, limit)`
- `settle(session_id, actual_amount, usage_hash)`
- `cancel(session_id)`
- `recover_expired(session_id)`
- `recover_expired_batch(session_ids)`
- `extend_ttl(session_id)`

The frozen interface evidence is stored in `artifacts/audit-readiness/interface-freeze.json`. It hashes the public contract files, generated XDR spec, versioned TypeScript binding, and the complete public event/error fixture at `artifacts/interface/upto-session-v3.json`.

Cross-release review uses `artifacts/interface/upto-session-release-baseline.json`,
which records the released tag, normalized spec checksum, methods, argument and
return types, errors, events, user-defined types, storage layout version, and
interface version. Run these checks for every interface change:

```bash
node scripts/test-abi-compatibility.mjs
node scripts/check-abi-compatibility.mjs
```

The checker reports compatible, additive, and breaking changes separately. A
breaking change is accepted only when `INTERFACE_VERSION` increases and a
matching `artifacts/interface/migrations/v<old>-to-v<new>.json` file identifies
the pinned baseline checksum and provides migration compatibility notes. This
allows reviewed replacement releases without silently weakening ABI review.

Regenerate only after an intentional interface change:

```bash
node scripts/generate-audit-freeze.mjs
node scripts/generate-interface-fixtures.mjs --check
node scripts/check-audit-readiness.mjs
```

## Known Limitations

- No mainnet deployment is approved by this repository.
- Corrected v2 testnet IDs and lifecycle evidence are published, but testnet evidence is not a
  production or mainnet approval.
- Interface v3 is not represented as deployed until a separate public deployment manifest is published.
- Local SDK resource usage is a regression signal, not a replacement for target-network RPC simulation.
- `policy-wallet-example` is example-only smart account policy code and is not production wallet infrastructure.
- `test-token` is utility code for local and testnet testing and is not a production asset.
- Canonical receipt payload storage remains a backend responsibility; only domain-separated hashes belong on-chain.
- V2 identifiers are not reinterpreted by v3; clients must route them to their original deployment.

## Threat Model

Protected assets:

- Buyer token balances covered by capped sessions.
- Seller settlement rights for actual usage.
- Session state, expiry, and finalization status.
- Backend hash records used to prove resource and usage details.

Trusted actors:

- Buyer signs session creation and cancellation.
- Seller signs settlement.
- Deployment admin initializes contracts.
- Backend records canonical resource and usage payloads.

Threats covered by current tests:

- Unauthorized creation, settlement, cancellation, or initialization.
- Settlement above cap.
- Double settlement or settlement after cancellation.
- Settlement after expiry.
- Invalid seller or asset binding.
- Event topic or payload drift.

Out of scope until later review:

- Production smart wallet custody.
- Mainnet operational signing.
- Backend replay protection outside contract state.
- Marketplace policy enforcement outside the `upto-session` contract.

## Test Coverage

The current workspace test suite covers:

- `upto-session`: the complete contract suite, including a 128-case deterministic property campaign.
- `policy-wallet-example`: 16 tests.
- `test-token`: 5 tests.

Primary evidence:

- `docs/security-checklist.md`
- `artifacts/resource-usage/upto-session.md`
- `artifacts/resource-usage/auth-footprint.md`
- `artifacts/resource-usage/auth-footprint-thresholds.json`
- `bindings/upto-session/test-vectors/signed-envelopes.v1.json`
- `docs/backend-integration-handoff.md`
- `docs/release-toolchain.md`
- `audits/dependency-feature-allowlist.json`
- `artifacts/audit-readiness/wasm-allowlist-upto-session.json`
- `artifacts/audit-readiness/wasm-allowlist-policy-wallet-example.json`
- `artifacts/audit-readiness/wasm-allowlist-test-token.json`
- `artifacts/coverage/thresholds.json`
- `deployments/testnet-2026-10-07.json`
- `artifacts/testnet/lifecycle-2026-10-07.json`

## Authorization Footprint Resource Budget

Authorization trees (`SorobanAuthorizationEntry` entry count, invocation count, tree depth, and canonical XDR byte size) can grow independently of contract CPU and storage costs. All 28 public mutations of `upto-session` (covering `create`, `settle`, `cancel`, `recover`, `administration`, and remaining lifecycle paths) are measured separately for account-based (`SourceAccount` / account co-signer) and contract-based (`SorobanCredentials::Address`) authorization paths.

- Report artifacts: `artifacts/resource-usage/auth-footprint.json` and `artifacts/resource-usage/auth-footprint.md`
- Reviewed release budget ceilings and exact authorization shapes: `artifacts/resource-usage/auth-footprint-thresholds.json`
- Verification commands:

```bash
node --test scripts/lib/auth-footprint-budgets.test.mjs
node scripts/check-resource-budgets.mjs
```

Any unexplained increase in entry count, invocation count, tree depth, encoded byte size, or change in canonical authorization shape fails CI and identifies both the entrypoint and the changed authorization shape.

## Deployment Procedure

Before deployment:

1. Confirm every version in `docs/release-toolchain.md`.
2. Run `node scripts/check-dependency-exceptions.mjs`.
3. Run `cargo audit --deny warnings --ignore RUSTSEC-2024-0436`.
4. Run `cargo fmt --all -- --check`.
5. Run `cargo clippy --workspace --all-targets --all-features -- -D warnings`.
6. Run `cargo test --workspace --all-features`.
7. Run `stellar contract build --locked`.
8. Run `node scripts/generate-specs.mjs --skip-build` and check no spec drift.
9. Run `node scripts/generate-bindings.mjs --skip-build` and check no binding drift.
10. Run `node scripts/test-abi-compatibility.mjs` and `node scripts/check-abi-compatibility.mjs`.
11. Run `npm --prefix bindings/upto-session audit --omit=dev`.
12. Run `node scripts/check-backend-handoff.mjs`.
13. Run `node scripts/check-security-checklist.mjs`.
14. Run `node scripts/check-audit-readiness.mjs`.

Local deployment:

```bash
node scripts/local/deploy-local.mjs
node scripts/local/initialize-local.mjs
```

Testnet deployment:

```bash
node scripts/testnet/deploy-testnet.mjs
node scripts/testnet/initialize-testnet.mjs
node scripts/testnet/verify-testnet.mjs
```

Mainnet deployment is intentionally not scripted as an automatic path in this review package.


## Simulation-to-Submission Resource Variance Policy (#340)

`artifacts/resource-usage/variance-thresholds.v1.json` and `scripts/lib/resource-variance.mjs` enforce integer basis-point variance budgets across `cpu`, `memory`, `reads`, `writes`, and `fee` for `create_session`, `settle`, `cancel`, and `recover_expired`. Missing observed metrics fail closed (`MissingObservedEvidenceError`) rather than passing as zero variance.

## Replacement Rehearsal Gate (#348)

Before cutting over to a new `upto-session` deployment, run the replacement rehearsal checks (`node --test scripts/local/replacement-routing.test.mjs`, `node scripts/local/rehearse-replacement.mjs --dry-run`) to confirm old deployments drain open and expired sessions to zero liability without orphaning active escrow.
