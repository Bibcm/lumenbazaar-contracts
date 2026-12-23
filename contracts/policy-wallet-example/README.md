# Policy Wallet Example

This package is example code only. It is not production wallet infrastructure, is not audited, and should not custody funds without a full wallet security design.

The contract demonstrates the shape of a policy-controlled smart account for LumenBazaar agents:

- Stores an owner address that authorizes wallet administration.
- Stores the target `upto-session` contract address used by the surrounding application.
- Exposes `require_owner` as the minimal owner gate used by later spending-policy examples.
- Keeps all state in this contract instance so it remains isolated from `upto-session`.

Spending policies are keyed by agent address and can restrict:

- Maximum amount per payment.
- Maximum total amount per ledger-day bucket.
- Maximum number of successful authorizations per ledger-day bucket (`max_authorizations_per_day`).
- Allowed sellers (maximum 16 unique entries, with optional per-seller payment and daily ceilings). `max_allowed_sellers_count` caps the configured allowlist size per policy (bounded by `MAX_ALLOWED_SELLERS` = 16).
- Allowed assets (maximum 16 unique entries).
- Allowed resource hashes (maximum 16 unique entries, with optional per-resource payment and daily ceilings).
- Validity window by ledger sequence (`valid_from_ledger` to `valid_until_ledger`, inclusive).

`check_payment` validates a proposed payment without mutating state. `authorize_payment` requires the agent signature and records the amount against the current ledger-day bucket.

## Native Asset Rejection

The example wallet has no special case for the native (XLM) Stellar Asset
Contract. A payment in the native asset is denied exactly like any asset that is
not in the agent policy's `allowed_assets` list: `preview_payment` reports
`AssetNotAllowed`, and `check_payment`, `authorize_payment` and
`authorize_payment_with_nonce` fail with `PolicyWalletError::AssetNotAllowed`.
A denial consumes no daily counters and no nonce, so the same nonce remains
usable for a legitimate request. The native asset is accepted only if the owner
names it explicitly in the policy. `native_asset_test.rs` covers these cases
with the public native asset contract IDs for testnet and pubnet.

## Policy Revisions and Concurrency

Each policy carries a monotonic `revision`. `set_policy(policy, expected_revision)` rejects stale updates with `StaleRevision`; new policies use revision zero as the expectation and are stored at revision one. `create_policy(policy)` is the revision-zero convenience entrypoint, and `get_policy_revision(agent)` returns the current value.

## Policy Configuration Digest and Pagination

`get_policy_configuration_digest(agent)` computes a versioned, domain-separated SHA-256 fingerprint over the wallet owner, agent, limits, ledger validity windows, and allowlists. The digest domain binds domain label `b"lumenbazaar/policy-configuration"`, version `1`, the network ID, and the contract instance address. Any modification to enforced policy fields or the wallet owner deterministically changes the digest.

`get_agent_policies(agent, cursor, limit)` provides deterministic cursor pagination over policy identifiers assigned to an agent. The stored index length is bounded by `MAX_STORED_AGENT_POLICIES` (32) and the page size is bounded by `MAX_POLICY_PAGE_SIZE` (10). Revocation clears the agent's index, and querying policies for one agent cannot expose identifiers for another.

`get_allowed_sellers(agent, cursor, limit)` provides deterministic cursor pagination over configured seller addresses for an agent's policy. Page size is bounded by `MAX_POLICY_PAGE_SIZE` (10), oversized pages and invalid cursors are rejected, and ordering matches the configured duplicate-free allowlist.

## Denial Event Schema

`authorize_payment` publishes `PolicyDenialCommitted` (agent, seller, denial_reason, amount, ledger_day) on every rejected payment. The denial reason is one of `PolicyDenialReason`: `PolicyNotFound`, `PolicyRevoked`, `PolicyNotActive`, `PolicyExpired`, `InvalidAmount`, `AmountExceedsPaymentCap`, `SellerNotAllowed`, `AssetNotAllowed`, `ResourceHashNotAllowed`, `AuthorizationLimitExceeded`, `AmountExceedsDailyCap`, or `AllowedSellerCountExceeded`. `preview_payment` returns the same typed `PolicyDenialReason` without mutating state or emitting events. Successful authorizations publish `PolicyDecisionCommitted`, never `PolicyDenialCommitted`.

When a cap reduction and a session-creation authorization land in the same ledger sequence, each executes against the policy revision visible in its transaction order; preserved daily-spend counters block any post-reduction spend above the tightened ceiling. See [Same-Ledger Cap-Reduction and Session-Creation Ordering Semantics](docs/policy-examples.md#same-ledger-cap-reduction-and-session-creation-ordering-semantics).

## Revocation

`revoke_policy(agent)` requires the owner's signature. It removes the agent's policy, records the revocation ledger, and publishes `AgentPolicyRevoked`. From then on `get_policy`, `check_payment`, and `authorize_payment` for that agent return `PolicyRevoked` (14). `get_policy_revocation(agent)` returns the revocation ledger, or `None` when the agent is not revoked.

- Revoking an agent that never had a policy returns `PolicyNotFound` and records nothing.
- Revoking an already revoked agent returns `PolicyRevoked`, keeps the original ledger, and emits nothing.
- Other agents' policies and every agent's recorded daily spend are unaffected. A later `set_policy` for the agent is an explicit re-grant that clears the revocation; spend recorded earlier the same ledger-day still counts toward the daily cap.

Revocation in this example is not a production custody control; see the warning above.

## Owner Recovery

For a lost or compromised owner key, the owner pre-configures a recovery guardian. Recovery is time-delayed so the current owner can cancel it, and it fails closed at every step:

- `set_recovery_guardian(guardian, delay_ledgers)` (owner): the guardian must differ from the owner and the delay must be between `MIN_RECOVERY_DELAY_LEDGERS` (one day) and `MAX_RECOVERY_DELAY_LEDGERS` (30 days). It cannot change while a recovery is pending. `clear_recovery_guardian()` removes it.
- `initiate_owner_recovery(new_owner)` (guardian): records a request executable after the delay and for `RECOVERY_EXECUTION_WINDOW_LEDGERS` (seven days). Only one live request exists at a time (`RecoveryPending`); an expired request can be replaced.
- `cancel_owner_recovery()` (owner): discards the request.
- `complete_owner_recovery()` (new owner): succeeds only from `executable_at_ledger` up to, but excluding, `expires_at_ledger` (`RecoveryNotReady` / `RecoveryExpired` otherwise). Ownership moves, any pending owner rotation and the guardian are cleared, and every existing agent policy is invalidated through the emergency epoch below because the previous key is presumed compromised. A second call fails with `RecoveryNotFound`.
- `get_recovery_guardian()` and `get_owner_recovery()` expose the configuration and the live request.

## Emergency Revoke All

`emergency_revoke_all()` (owner) advances an emergency epoch in constant time and publishes `EmergencyRevokeAll`. Every policy granted in an earlier epoch fails closed with `EmergencyRevoked` (33) in `get_policy`, `check_payment`, `authorize_payment` and `authorize_payment_with_nonce` (including replays of a recorded nonce); `preview_payment` reports `PolicyDenialReason::EmergencyRevoked` and `get_policy_status` reports `Revoked`. Daily counters are untouched. A later `set_policy` re-grants a single agent in the new epoch, starting again from revision 0 like a grant after `revoke_policy`. Repeated calls keep advancing the epoch (`get_emergency_epoch()`). `get_agent_policies` still lists historical policy IDs.

## Authorization Footprint Budget

Each agent creates up to four daily counter entries on its first payment of a ledger day (authorization count, total spend, seller spend, resource spend) and one more for every new seller or resource it pays. `set_footprint_budget(max_entries)` (owner, `MIN_FOOTPRINT_BUDGET..=MAX_FOOTPRINT_BUDGET`) caps the distinct entries one agent may create per ledger day. The default equals the maximum a valid policy can reach, so it never denies until the owner lowers it. A payment that would exceed the budget fails with `FootprintBudgetExceeded` (35) before any state changes, `preview_payment` reports `PolicyDenialReason::FootprintBudgetExceeded`, and repeating an already-counted shape or replaying a nonce consumes nothing. `get_footprint_budget()` and `daily_footprint(agent)` expose the limit and current use; the counter resets with the ledger day.

## Owner Rotation

The contract provides an expiring two-step owner rotation modeled independently from `upto-session` administration:

- `propose_owner(pending_owner, expires_at_ledger)`: The current owner proposes a replacement owner before a specified ledger expiry. Self-targeted proposals or proposals overwriting an active proposal fail.
- `accept_owner()`: The pending owner accepts the proposal before `expires_at_ledger`. Expired proposals, missing proposals, and unauthorized calls fail. Upon acceptance, the owner updates atomically, the proposal is cleared, and existing spending policies and daily counters survive intact.
- `cancel_owner_rotation()`: The current owner cancels an active proposal.
- `get_owner_rotation()`: Queries the active proposal, if one exists.
- `get_owner()`: Queries the current owner address.

See [docs/policy-examples.md](docs/policy-examples.md) for the executable examples mirrored by the test suite.
See [docs/invariants.md](docs/invariants.md) for the randomized invariant properties and the residual
example-only risks they do not cover.
