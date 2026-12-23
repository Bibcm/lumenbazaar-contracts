# Threat Model

This document covers the `upto-session` contract and the example-only policy wallet. The custom
`test-token` exists only for local and testnet validation and is not a production asset.

The accepted funding design is
[ADR 0001: Escrow-Funded Upto Sessions](adr/0001-escrow-funded-upto-sessions.md).
The current source implements the selected escrow model. The corrected v2
testnet deployment and lifecycle evidence are published in
`deployments/testnet-2026-10-07.json` and
`artifacts/testnet/lifecycle-2026-10-07.json`. Live on-ledger rejection evidence for the current
interface v3 source is published in `deployments/testnet-2026-10-20.json` and
`artifacts/testnet/live-evidence-2026-10-20.json`.

## Assets and trust boundaries

- Buyers authorize full-cap escrow at session creation and cancellation for
  their own funds.
- Sellers authorize settlement and cannot settle more than the buyer's cap.
- Asset activation performs a bounded read-only probe of SEP-41 balance and
  metadata methods without moving funds, then emits an activation event. This
  rejects missing, reverting, and observably malformed contracts at that time.
- The configured token contract is trusted to implement SEP-41 transfer and
  balance semantics correctly. Escrow checks exact before/after balance deltas
  and rolls back on failed, under-reporting, or partial behavior, but a token
  that consistently fabricates every observed balance can defeat local
  reconciliation. Asset review and allowlisting remain mandatory.
- The example `policy-wallet-example` contract does not treat the native asset specially:
  a native-asset payment is denied with `AssetNotAllowed` unless the owner explicitly
  allowlists the native asset contract in the agent policy. The denial consumes no
  counters or nonces. This example is not part of the production session path.
- The `resource_hash` and `usage_hash` values are commitments only. The contract does not validate
  off-chain resource contents or metering calculations.
- RPC nodes, Horizon, indexers, backend services, and user interfaces are outside the on-chain trust
  boundary. Clients must verify finalized transaction results before presenting settlement as final.

## Authorization and replay

- `create_session` requires buyer authorization and binds buyer, seller, asset, cap, expiry, resource
  hash, and an incrementing sequence into the session ID. Its nested token call
  transfers the cap into contract custody.
- `settle` requires the stored seller's authorization and finalizes a session once.
- Before expiry, `cancel` requires the stored buyer's authorization, refunds the escrow, and prevents later settlement.
- At or after expiry, `recover_expired` requires no caller authorization and can refund only the stored buyer.
- Repeated settlement and cancellation attempts fail against finalized state.
- Soroban rejects a callback that tries to invoke the active escrow contract
  again while its token transfer is on the call stack. Test-only callback-token
  fixtures cover create, settle, cancel, and recovery and assert that no second
  success event, authorization, balance movement, or liability transition is
  produced. This regression evidence does not make arbitrary token behavior
  trustworthy.

## Capability queries

- `get_buyer_cancellation_capability(session_id)` is a read-only, authorization-free
  view of whether the stored buyer may cancel `session_id`. It mirrors
  `preview_cancel` validation (missing, already terminal, expired, or
  undercollateralized escrow) but performs no state writes, extends no TTLs,
  and emits no events. It is deterministic, bounded, and safe to repeat or
  replay. Unfavorable results return typed rejection reasons (`NotFound`,
  `AlreadySettled`, `AlreadyCancelled`, `AlreadyExpired`, `Expired`,
  `EscrowUnderfunded`) with zero eligible amount and never mutate contract state.
- `get_seller_settlement_capability(session_id, actual_amount)` is a read-only,
  authorization-free view of whether the stored seller may settle `session_id`
  for `actual_amount`. It mirrors `preview_settle` validation (missing,
  already terminal, unsupported scheme, invalid amount, amount over cap,
  expired, or undercollateralized escrow) without state writes, TTL
  extensions, or events. It returns `eligible`, `seller_payout`, `buyer_refund`,
  and a rejection reason; all failure cases report zero payout/refund and leave
  state untouched.
- Capability queries never require authorization, so they cannot be used to
  bypass the buyer/seller authorization boundary enforced by `cancel` and
  `settle`.

## Amount, expiry, and storage risks

- Caps and settlement amounts must be positive, and settlement cannot exceed the stored cap.
  Settling exactly the cap is allowed; `actual_amount > max_amount` returns `#8 AmountExceedsCap`
  (`validate_settlement_amount` in `contracts/upto-session/src/validation.rs`).
- Expiry is ledger-sequence based, not timestamp based. `settle`, `cancel`, `reject`, and
  `reduce_session_cap` reject when `ledger.sequence >= expires_at_ledger` with `#4 ExpiredSession`
  (`validate_settlement_amount` and session entry points in `contracts/upto-session/src/lib.rs`),
  so the last valid ledger is `expires_at_ledger - 1`. `recover_expired` is allowed from
  `expires_at_ledger` onward.
- Ledger rollover boundary behavior (`u32::MAX` and rollover-adjacent sequences):
  - All expiry, duration, admin rotation, and cap-increase cooldown/timelock comparisons use
    checked `u32` arithmetic (`checked_add` / `checked_sub` in
    `contracts/upto-session/src/validation.rs`) and strict `expires_at_ledger > current_ledger`
    ordering, so wrapped ledger values (`0`, `1`, ...) fail closed with typed errors
    (`ExpiredSession`, `SessionDurationTooLong`, `InvalidAdminRotationExpiry`,
    `InvalidCapIncreaseDelay`) and never trap or accept a wrapped ledger.
  - Because `soroban-env-host` checks `sequence_number.checked_add(extend_to)` in
    `Storage::extend_ttl` (`TTL_EXTENSION_AMOUNT = 1_000_000`), evaluates
    `min_live_until_ledger_checked` as `sequence_number.checked_add(min_persistent_entry_ttl - 1)`,
    and evaluates `max_live_until_ledger_checked` (used during `require_auth()`) as
    `sequence_number.checked_add(max_entry_ttl - 1)`, setting `min_persistent_entry_ttl = 1`,
    `min_temp_entry_ttl = 1`, and `max_entry_ttl = 1` in `ttl_test.rs` and `test.rs` exercises all
    validation-rejected and non-SAC view paths through `u32::MAX` inclusive without host storage
    traps. Succeeding mutating paths that extend TTL remain bounded by
    `sequence_number <= u32::MAX - TTL_EXTENSION_AMOUNT`, and Stellar Asset Contract `balance()`
    internally calls `extend_current_contract_instance_and_code_ttl` when `preview_settle` checks
    funding on a non-expired session.
- `settle` checks status, amount, cap, expiry, and usage hash before seller authorization, and
  `cancel` checks status and expiry before buyer authorization. A rejected call therefore reports the
  first failed rule.
- Live testnet evidence on contract `CDI5ZVB4VUQQJ5DJ25M4QBXYI273LN4PHN7TW6BT6VHERELK26SH7YY3`
  (`artifacts/testnet/live-evidence-2026-10-20.json`), all recorded as on-ledger transactions:
  - control settlement of 6,500,000 under a 10,000,000 cap succeeded at ledger 5290715
    (`ff15324bd866801ecdf1137e478eea7d63758982af4d77cf13a122f393cb49b5`);
  - settlement of 5,000,001 under a 5,000,000 cap failed with `Error(Contract, #8)` at ledger 5290735
    (`07bb7c118510a1fbaae89f504a9b1174c4c8baae78809186d640dfb7b7e28e73`) with identical balances,
    liability, and session state before and after;
  - for a session expiring at ledger 5290770, settlement succeeded in the last valid ledger 5290769
    (`596c4cdf087f7ed06581ee3ae692bd1a4ef499248e715658eaad043f305bf0f1`);
  - for a session expiring at ledger 5290800, settlement landing exactly in ledger 5290800 failed
    with `Error(Contract, #4)` (`bcbaa57fcf8bd6c21a9dfff5cc1680d522345490fd6fc52b85132025047c884e`)
    without mutating state, and the escrow was then recovered permissionlessly.
- Contract storage TTL can outlive or expire independently of off-chain records. Operators must not
  treat a missing off-chain record as proof that an on-chain session is absent.
- TTL extension is limited to open sessions. Tests cover missing, settled, cancelled, and expired
  session rejection. The public lifecycle evidence also covers settlement rejection at the live
  expiry boundary and permissionless recovery seven ledgers after expiry.
- Every storage key, its TTL owner, the separate open and finalized session policies, and required
  backend behavior for missing or expired state are specified in
  [storage-lifecycle.md](storage-lifecycle.md). Its rules (`SR-n`) map directly to boundary tests.

### Storage TTL boundary semantics

`contracts/upto-session/src/ttl_test.rs` pins these semantics with deterministic ledger tests.
Constants: threshold `DEFAULT_TTL_THRESHOLD = 100_000`, extension `TTL_EXTENSION_AMOUNT = 1_000_000`.
An entry's remaining TTL is `live_until_ledger - current_ledger`; `extend_ttl` raises it to the full
extension only when the remaining TTL is at or below the threshold.

| Storage | Keys | Extended by | Boundary behavior (entry written at ledger 0) |
| --- | --- | --- | --- |
| Instance (one shared TTL) | `Admin`, `AdminRotation`, `StorageLayoutVersion`, `SupportedAsset`, `AssetMaxSessionAmount`, `SupportedAssets`, `OperationalState`, `NextSessionSequence` | Admin entry points only (`initialize`, cap, rotation, asset lifecycle) | Ledger 899,999 (TTL 100,001): not extended. Ledger 900,000 (TTL 100,000): extended to 1,000,000. |
| Persistent | `Session(id)` | `create_session`, every finalizing write, and `extend_ttl` on open sessions | Same boundary as above. |
| Persistent | `Liability(asset)` | Alongside the session in the same calls | Same boundary as above. |

- `create_session`, `settle`, `cancel`, and `recover_expired` do not extend the instance entry, so
  the config and the session sequence rely on operators calling an admin entry point (for example
  re-setting the existing cap) before the instance TTL runs out.
- A session cannot logically expire later than `MAX_SESSION_DURATION_LEDGERS` (518,400) after
  creation, which is below the 900,000-ledger extension boundary. An open session therefore never
  needs `extend_ttl` before its logical expiry; extension only matters for keeping an expired,
  unrecovered session readable until recovery.
- `extend_ttl` is not gated by logical expiry: an open session at or after its expiry ledger can
  still be extended and then recovered. Settlement and cancellation at or after the expiry ledger
  fail with `ExpiredSession`; recovery before it fails with `SessionNotExpired`.
- Finalized sessions (settled, cancelled, expired) are never revived or reopened: `extend_ttl`
  fails with `TtlExtensionFailed`, leaves the TTL, state, balances, liability, and events unchanged.
  The only extension a finalized session sees happens inside its own finalizing write (for example
  recovery at the boundary ledger), which does not change its terminal status.
- Lapsed state fails closed. The unit-test host does not archive persistent entries, so tests model
  a lapsed entry by removing it. A missing session returns `SessionNotFound` from every entry point
  with no transfer or event. A missing `Liability` entry makes settlement, cancellation, and recovery
  fail with `LiabilityUnderflow` and leaves the escrow in the contract; it never pays out. Missing
  instance config returns `NotInitialized` for admin and new-session paths, while the stored buyer
  can still cancel an existing open session.
- Restoring archived entries is a network-level operation. This contract neither implements nor
  relies on it, and no restoration behavior is promised here.

## Example policy wallet boundary

The `policy-wallet-example` contract is illustrative only and is never a substitute for
production `upto-session` authorization. Its decision surface is explicit and versioned:

- `get_configuration_version()` returns `POLICY_CONFIGURATION_VERSION` (`1`). The same
  constant is bound into every policy configuration digest, decision digest, decision
  receipt, `preview_payment` result, and `PolicyDecisionCommitted` event. A change to the
  decision rules requires a new configuration version; old decisions remain identifiable.
- `PolicyDenialReason` codes are returned read-only by `preview_payment` for allowed,
  missing, revoked, inactive, expired, malformed, cap, allowlist, authorization-count, and
  daily-cap cases. `authorize_payment_with_receipt` returns the same reason code (`None`
  on success) together with the configuration version, policy revision, and post-call
  counters. No caller can turn a denied decision into an allowed receipt: all mutation
  paths call the same `validate_payment` boundary, and `authorize_payment` and
  `authorize_payment_with_receipt` share one internal implementation.
- `MAX_ALLOWED_ASSETS` and `MAX_ALLOWED_RESOURCE_HASHES` (both `16`) are enforced at
  policy installation with dedicated `AllowedAssetCountExceeded` and
  `ResourceHashCountExceeded` errors. `get_policy_limits` exposes both bounds and the
  active counts so operators can verify the configured boundary without mutating state.
  Duplicate entries, empty allowlists, and per-entry limits are still rejected as
  `InvalidPolicy`.
- Daily spend, per-seller, per-asset, per-resource, and authorization counters use checked
  arithmetic and are keyed by ledger day. Nonce replay is bounded by
  `DataKey::AuthorizationNonce(agent, nonce)` and an exact request hash; a repeated
  request is reported as replayed without decrementing allowances, while a conflicting
  request fails closed with `ReplayConflict`.
- Wallet owner rotation and policy updates require the stored owner's authorization.
  Authorizing a payment requires the agent's authorization. Neither authority can
  authorize a session, settle on a different seller's behalf, or move escrow in
  `upto-session`.

## Administration and upgrades

- `upto-session` stores an administrator during one-time initialization but currently exposes no
  contract upgrade entry point.
- The administrator can authorize an `Active`/`Paused` operational transition with
  `pause_creation` and `resume_creation`. A pause stops new exposure by rejecting
  `create_session` before buyer authorization or any token transfer, while settlement,
  cancellation, expiry recovery, TTL extension, and read-only queries stay available so
  existing escrow cannot be trapped.
- Deployed instances are therefore operationally immutable through this interface. A code change
  requires a new deployment and explicit migration or reconfiguration by clients. The rollout,
  client reconfiguration, cutover order, open-session drain, rollback, and deprecation windows are
  specified in [deployment-migration.md](deployment-migration.md). No upgrade entry point is added
  or implied by that procedure.
- Replacement deployment risks (mitigations in [deployment-migration.md](deployment-migration.md#7-risks-this-procedure-addresses)):
  - Stale clients may keep targeting the old contract. New session creation there fails closed with
    `CreationPaused` once the old deployment is paused. Reads and exits for existing sessions
    intentionally still reach it.
  - Session ID confusion on rollback. A session's identity is `(network, contract_id, session_id)`.
    Looking an ID up on the wrong contract returns `SessionNotFound`, and backends must not read
    that as "never existed" or "refunded". Interface v2 IDs are not bound to the contract address,
    so two v2 deployments can produce the same ID.
  - Split-brain sessions: an on-chain session with no backend route, or a route pointing at the
    wrong contract. Backends persist the route before returning a session and reconcile both
    contracts during the drain.
- The policy wallet owner can update its own spending policy. That authority does not grant access to
  another buyer's session or permit settlement by a different seller.
- Policy wallet cross-contract call allowlist (example-only). The owner configures, per agent, up to
  16 unique call targets with `set_call_allowlist`. The decision is fail closed:
  - No allowlist, an empty allowlist, and any unlisted target all deny with `CallTargetNotAllowed`.
    The configured `upto_session_contract` is not implicitly allowed.
  - The wallet's own address can neither be configured nor pass a check, so an allowlisted agent
    cannot route a call back into owner-gated wallet methods.
  - Checks also require an existing, non-revoked policy inside its validity window, so expiry and
    revocation deny calls (`PolicyExpired`, `PolicyNotActive`, `PolicyRevoked`). Revocation deletes
    the allowlist, and a later re-grant starts with an empty one.
  - `authorize_call` requires the agent's authorization, consumes no payment limit, counter or
    nonce, and emits `CrossContractCallAuthorized` on every success. Repeating a call is therefore
    deterministic and cannot alter payment state. Only the owner can change the allowlist.
  - The allowlist authorizes a decision; it does not make the wallet perform the call. Backends
    must treat `authorize_call` as one input and still verify the Soroban authorization tree of the
    submitted transaction.
  - This remains example code and is not part of the production `upto-session` assumptions.

- The policy wallet example adds owner recovery, emergency revoke-all and a per-agent daily
  footprint budget. Recovery requires a pre-configured guardian, a delay of at least one day and
  the new owner's authorization, and the current owner can cancel it. Completing it invalidates
  every existing agent policy, so a stolen owner key cannot keep previously granted spend
  authority alive. A compromised guardian can only start a request that the owner can cancel
  before it executes; a compromised owner key is not mitigated before recovery completes. All
  of this is example code and is not production custody.

## Policy wallet boundary behaviors

The example-only policy wallet (`contracts/policy-wallet-example`) is isolated from production session logic. Its spending decisions are explicit, observable, and fail closed:

- **Denial event schema**: `authorize_payment` publishes `PolicyDenialCommitted` (agent, seller, denial_reason, amount, ledger_day) on every rejected payment. `preview_payment` returns the same typed `PolicyDenialReason` without mutating state or emitting events. Reviewers and backend integrators can observe every denial through on-chain events rather than inferring it from return values.
- **Allowed seller count limit**: `SpendingPolicy.max_allowed_sellers_count` caps the number of entries in `allowed_sellers` (bounded by `MAX_ALLOWED_SELLERS` = 16). `set_policy` rejects configurations where `allowed_sellers.len() > max_allowed_sellers_count`, `max_allowed_sellers_count == 0`, or `max_allowed_sellers_count > MAX_ALLOWED_SELLERS`. At authorization time, `preview_payment` reports `AllowedSellerCountExceeded` when the configured count is exceeded. The limit cannot bypass the authorization boundary: a seller outside `allowed_sellers` is always rejected with `SellerNotAllowed`, regardless of count.
- **Daily window rollover**: All daily counters (spend, authorization count, per-seller spend, per-resource spend) are partitioned by ledger day (`sequence / LEDGERS_PER_DAY` = 17,280). Counters reset at the first ledger of a new day. Repeated calls, restarts, and policy replacements do not bypass the daily ceiling; post-reduction spend still counts against the tightened cap.
- **Timezone-free ledger window**: Validity windows and day buckets are computed from `env.ledger().sequence()` only. There is no wall-clock or timezone input. A policy is active for `valid_from_ledger <= sequence <= valid_until_ledger` (inclusive at both ends), and the day boundary is deterministic across restarts and replays.
- **Replay safety**: `authorize_payment_with_nonce` binds a nonce to a request hash. Exact replays return a deterministic outcome without double-counting spend or authorization counts. Conflicting requests (same nonce, different parameters) fail with `ReplayConflict` and consume no quota.
- **Fail closed**: All unsupported network and payment capabilities are rejected with typed errors. No secret, seed phrase, or production data is used in the example.

- `upto` is a LumenBazaar extension and is not presented as an upstream-standard Stellar x402 scheme.
- The live evidence uses LBT, a custom test-only token, not Circle USDC or another production asset.
- The 2026-10-07 lifecycle rejections failed during simulation and therefore have no submitted
  transaction hash; that evidence records the observation ledger, exact command, and deterministic
  rejection instead. The 2026-10-20 live evidence submits rejected operations without simulation
  (using a valid sibling simulation's footprint), so each rejection is a failed transaction on ledger.
  A scheduled workflow re-verifies every published transaction and its expected outcome against
  Horizon.
- Testnet lifecycle evidence does not prove mainnet readiness, production monitoring, or backend
  idempotency.
- Production use requires an independently reviewed token, a live transaction submission client,
  durable backend idempotency, and monitoring for failed or delayed finality.
- The malicious-token suite demonstrates bounded behaviors, not safety against
  arbitrary token bytecode. Exact balance checks are defense in depth and do
  not remove the configured-asset trust boundary.


## Asset Authorization and Clawback Flag Matrix (#352)

`upto-session` relies on standard SEP-41 `transfer` semantics for reviewed allowlisted assets:

| Issuer Flag / State | `create_session` | `settle` | `cancel` / `recover_expired` | Policy |
| --- | --- | --- | --- | --- |
| Buyer deauthorized (`AUTH_REQUIRED` / `authorized = false`) | Fails atomically; sequence and liability unchanged | N/A | Fails without mutating `Open` state; succeeds after re-authorization | Supported (fail-closed) |
| Seller deauthorized (`authorized = false`) | Succeeds (buyer escrows) | Fails without mutating `Open` state; succeeds after re-authorization | Succeeds (refunds buyer) | Supported (fail-closed) |
| Issuer `AUTH_CLAWBACK_ENABLED` / out-of-band clawback | Not blocked on-chain if SEP-41 `transfer` succeeds | May fail if escrowed balance was clawed back | May fail if escrowed balance was clawed back | **Unsupported in production** — allowlist policy forbids clawback-enabled assets |

All adversarial flag fixtures use synthetic test assets only (`env.register_stellar_asset_contract_v2`).
