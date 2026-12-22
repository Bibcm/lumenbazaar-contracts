import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const handoff = readFileSync(
  join(repoRoot, "docs", "backend-integration-handoff.md"),
  "utf8",
);
const hashes = JSON.parse(
  readFileSync(
    join(repoRoot, "artifacts", "backend-handoff", "usage-hashes.example.json"),
    "utf8",
  ),
);

if (hashes.contractVersion !== "0.3.0" || hashes.interfaceVersion !== 3) {
  throw new Error("Backend handoff fixture must target contract 0.3.0 interface 3");
}

const requiredFunctions = [
  "interface_version",
  "initialize",
  "get_asset_max_session_amount",
  "set_asset_max_session_amount",
  "get_admin",
  "get_admin_rotation",
  "propose_admin",
  "accept_admin",
  "cancel_admin_rotation",
  "get_configuration",
  "create_session",
  "deprecate_asset",
  "remove_asset",
  "get_session",
  "get_escrow_liability",
  "settle",
  "cancel",
  "recover_expired",
  "recover_expired_batch",
  "extend_ttl",
  "get_active_session_liability",
];
const requiredErrors = [
  "AlreadyInitialized",
  "Unauthorized",
  "InvalidAmount",
  "ExpiredSession",
  "SessionNotFound",
  "SessionAlreadySettled",
  "SessionCancelled",
  "AmountExceedsCap",
  "InvalidAsset",
  "InvalidSeller",
  "TtlExtensionFailed",
  "InvalidResourceHash",
  "InvalidUsageHash",
  "UnsupportedAsset",
  "InvalidSupportedAssets",
  "SessionDurationTooLong",
  "LiabilityOverflow",
  "LiabilityUnderflow",
  "EscrowUnderfunded",
  "NotInitialized",
  "SessionExpired",
  "SessionNotExpired",
  "InvalidAssetCap",
  "AssetCapNotConfigured",
  "InvalidAdmin",
  "InvalidAdminRotationExpiry",
  "AdminRotationPending",
  "AdminRotationNotFound",
  "AdminRotationExpired",
  "TokenInvariantViolation",
  "InvalidBatchSize",
  "InvalidAssetInterface",
  "AssetNotActive",
  "AssetNotDeprecated",
  "AssetLiabilityOutstanding",
  "InvalidCursorPage",
  "StaleSessionCursor",
];

for (const item of [...requiredFunctions, ...requiredErrors]) {
  if (!handoff.includes(item)) {
    throw new Error(`Backend handoff is missing ${item}`);
  }
}

assertHash(
  hashes.resourceDescriptorCanonicalJson,
  hashes.resourceHashHex,
  "resourceHashHex",
);
assertHash(
  hashes.usageReceiptCanonicalJson,
  hashes.measurementHashHex,
  "measurementHashHex",
);
assertHexHash(hashes.usageCommitmentPreimageHex, hashes.usageHashHex, "usageHashHex");

console.log("backend handoff check passed");

function assertHash(input, expected, label) {
  const actual = createHash("sha256").update(input, "utf8").digest("hex");
  if (actual !== expected || !/^[0-9a-f]{64}$/.test(expected)) {
    throw new Error(`Invalid ${label}`);
  }
}

function assertHexHash(input, expected, label) {
  if (!/^(?:[0-9a-f]{2})+$/.test(input)) {
    throw new Error(`Invalid ${label} preimage`);
  }
  assertHash(Buffer.from(input, "hex"), expected, label);
}
