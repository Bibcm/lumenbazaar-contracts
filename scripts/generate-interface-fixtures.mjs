import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  assertNoSecretMaterial,
  assertSupportedTestnetPassphrase,
  verifySignedEnvelopeVectors,
} from "./lib/signed-envelope-vectors.mjs";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const specPath = join(repoRoot, "artifacts", "spec", "upto-session.json");
const outputPath = join(
  repoRoot,
  "artifacts",
  "interface",
  "upto-session-v3.json",
);
const envelopeVectorsPath = join(
  repoRoot,
  "bindings",
  "upto-session",
  "test-vectors",
  "signed-envelopes.v1.json",
);
const bindingsDistPath = join(
  repoRoot,
  "bindings",
  "upto-session",
  "dist",
  "index.js",
);
const check = process.argv.includes("--check");
const specText = readFileSync(specPath, "utf8").replace(/\r\n/g, "\n");
const spec = JSON.parse(specText);

const events = spec
  .filter((entry) => entry.event_v0 !== undefined)
  .map(({ event_v0: event }) => ({
    name: event.name,
    prefixTopics: event.prefix_topics,
    fields: event.params.map((field) => ({
      name: field.name,
      location: field.location,
      type: field.type,
    })),
  }));
const errorEntry = spec.find(
  (entry) => entry.udt_error_enum_v0?.name === "ContractError",
);
const methods = spec
  .filter((entry) => entry.function_v0 !== undefined)
  .map((entry) => entry.function_v0.name)
  .sort(compareAscii);

if (events.length !== 24 || errorEntry === undefined) {
  throw new Error("Expected twenty-four public events and ContractError in the canonical spec.");
}
const expectedEventNames = [
  "AdminRotationAccepted",
  "AdminRotationCancelled",
  "AdminRotationProposed",
  "AssetActivated",
  "AssetDeprecated",
  "AssetExposureCeilingUpdated",
  "AssetRemoved",
  "AssetSessionCapUpdated",
  "BuyerExposureCeilingUpdated",
  "CapIncreaseCancelled",
  "CapIncreaseProposed",
  "CreationPaused",
  "CreationResumed",
  "MaxBuyerOpenSessionsUpdated",
  "MaxSellerOpenSessionsUpdated",
  "SellerExposureCeilingUpdated",
  "SessionCancelled",
  "SessionCapReduced",
  "SessionCreated",
  "SessionExpiryExtended",
  "SessionRecovered",
  "SessionRejected",
  "SessionSettled",
  "SurplusRecovered",
];
if (events.map((event) => event.name).join(",") !== expectedEventNames.join(",")) {
  throw new Error("Canonical spec public event set changed.");
}
if (
  errorEntry.udt_error_enum_v0.cases.length !== 64 ||
  errorEntry.udt_error_enum_v0.cases
    .map((entry) => entry.value)
    .sort((left, right) => left - right)
    .some((value, index) => value !== index + 1)
) {
  throw new Error("ContractError golden mapping must contain contiguous codes 1 through 64.");
}
for (const event of events) {
  const version = event.fields.find((field) => field.name === "event_version");
  if (version?.type !== "u32") {
    throw new Error(`${event.name} is missing its u32 event_version field.`);
  }
  const hasSessionTopic = event.fields.some(
    (field) => field.location === "topic_list" && field.name === "session_id",
  );
  if (hasSessionTopic) {
    const sequence = event.fields.find((field) => field.name === "event_sequence");
    if (sequence?.type !== "u64") {
      throw new Error(`${event.name} is missing its u64 event_sequence field.`);
    }
  }
}
if (!methods.includes("interface_version")) {
  throw new Error("Canonical spec is missing interface_version.");
}
if (!methods.includes("get_active_session_liability")) {
  throw new Error("Canonical spec is missing the active-session liability cursor query.");
}

const fixture = {
  contractVersion: "0.3.0",
  interfaceVersion: 3,
  sourceSpecSha256: createHash("sha256").update(specText).digest("hex"),
  methods,
  events,
  errors: errorEntry.udt_error_enum_v0.cases.map(({ name, value }) => ({
    name,
    value,
  })),
};
const output = `${JSON.stringify(fixture, null, 2)}\n`;

if (check) {
  const committed = readFileSync(outputPath, "utf8").replace(/\r\n/g, "\n");
  if (committed !== output) {
    throw new Error("Interface fixture drift detected; regenerate the fixture.");
  }
  if (!existsSync(envelopeVectorsPath)) {
    throw new Error(
      "Missing signed transaction envelope vectors at bindings/upto-session/test-vectors/signed-envelopes.v1.json.",
    );
  }
  const envelopeText = readFileSync(envelopeVectorsPath, "utf8").replace(/\r\n/g, "\n");
  assertNoSecretMaterial(envelopeText);
  const envelopeDoc = JSON.parse(envelopeText);
  assertSupportedTestnetPassphrase(envelopeDoc.networkPassphrase);
  if (envelopeDoc.sourceSpecSha256 !== fixture.sourceSpecSha256) {
    throw new Error(
      "Signed transaction envelope vectors sourceSpecSha256 drifted from artifacts/spec/upto-session.json.",
    );
  }
  if (existsSync(bindingsDistPath)) {
    const sdk = await import("../bindings/upto-session/dist/index.js");
    const envelopeErrors = verifySignedEnvelopeVectors(envelopeDoc, {
      sdk,
      specText,
      committedText: envelopeText,
    });
    if (envelopeErrors.length > 0) {
      throw new Error(
        `Signed transaction envelope vector verification failed:\n- ${envelopeErrors.join("\n- ")}`,
      );
    }
  }
  console.log("interface fixtures and signed envelope vectors are current");
} else {
  mkdirSync(dirname(outputPath), { recursive: true });
  writeFileSync(outputPath, output, "ascii");
}

function compareAscii(left, right) {
  return left < right ? -1 : left > right ? 1 : 0;
}
