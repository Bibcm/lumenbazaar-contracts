# Encoding Vector Compatibility Log

Every published `encoding-vectors.v<N>.json` has one entry here. Entries are
append-only. A new version must state what changed, why, the backend migration
needed, and the status of the previous version (`retained` or `retired`). See
`README.md` in this directory for the full process.

## v1

- Initial version, generated from `contracts/upto-session/src/encoding_vectors_test.rs`
  against interface version 3.
- Covers session IDs (including the `idempotency_key` payload field), usage
  commitments, usage receipt v1 measurement hashes, addresses, amounts,
  resource hashes, create-session expiry boundaries, and the
  `session_created`, `session_settled`, `session_cancelled` and
  `session_expiry_extended` events.
- Unicode coverage: precomposed (NFC) and decomposed (NFD) Latin text, CJK
  multibyte text, astral emoji with a variation selector, and combining marks in
  canonical and non-canonical order. NFD and non-canonical input is rejected by
  the backend policy, never normalized.
- Backend migration: the TypeScript `deriveSessionId` helper now requires
  `idempotencyKey`, matching the contract's session ID preimage.

## v2

- Added monotonic per-session `event_sequence: u64` (1-based) to all session
  lifecycle events (`SessionCreated`, `SessionSettled`, `SessionCancelled`,
  `SessionRejected`, `SessionCapReduced`, `SessionRecovered`,
  `SessionExpiryExtended`) and advanced their `event_version` to `3`.
- Updated the `session_created`, `session_settled`, `session_cancelled`, and
  `session_expiry_extended` event vectors to carry `event_version: 3` and
  `event_sequence: u64` (encoded as canonical base-10 strings in JSON).
- Previous version status: `v1` is `retired` (kept immutable for audit).
- Backend migration: indexers and consumers should branch on `event_version`:
  `event_version == 2` events come from v2 deployments without `event_sequence`,
  while `event_version == 3` events provide a strictly monotonic 1-based
  per-session `event_sequence: u64` for deterministic ordering.
