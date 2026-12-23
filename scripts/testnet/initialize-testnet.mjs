import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { assertManifestNotExpired } from "../lib/manifest-expiry.mjs";
import { recordReceipt, requireTestnet, verifyTestnetNetwork } from "../lib/network-receipts.mjs";
import {
  fetchReceipt,
  receiptsDirectory,
  recordReceipt,
  requireTestnet,
  rpcCall,
  verifyTestnetNetwork,
  writeReceipt,
} from "../lib/network-receipts.mjs";
import {
  executeWithSequenceRecovery,
  hasFlag,
  invokeContractTransaction,
  loadAccountSequenceState,
  mergeContracts,
  publicKey,
  readManifest,
  repoRoot,
  sourceAccount,
} from "../lib/stellar-cli.mjs";

const HASH_PATTERN = /^[a-f0-9]{64}$/;

if (!dryRun) {
  assertManifestNotExpired(manifest);
  requireTestnet();
  await verifyTestnetNetwork();
} else {
  requireTestnet();
}

const admin = process.env.LUMENBAZAAR_ADMIN || source;
const tokenAdmin = process.env.LUMENBAZAAR_TEST_TOKEN_ADMIN || admin;
const policyOwner = process.env.LUMENBAZAAR_POLICY_OWNER || admin;
const maxSessionAmount = process.env.LUMENBAZAAR_MAX_SESSION_AMOUNT || "1000000000";
if (!/^[1-9][0-9]*$/.test(maxSessionAmount)) {
  throw new Error("LUMENBAZAAR_MAX_SESSION_AMOUNT must be a positive integer");
}
const maxAssetExposure =
  process.env.LUMENBAZAAR_MAX_ASSET_EXPOSURE || "100000000000";
if (!/^[1-9][0-9]*$/.test(maxAssetExposure)) {
  throw new Error("LUMENBAZAAR_MAX_ASSET_EXPOSURE must be a positive integer");
}
const maxBuyerExposure =
  process.env.LUMENBAZAAR_MAX_BUYER_EXPOSURE || "10000000000";
if (!/^[1-9][0-9]*$/.test(maxBuyerExposure)) {
  throw new Error("LUMENBAZAAR_MAX_BUYER_EXPOSURE must be a positive integer");
}
const uptoSessionContract = contractId("upto-session", "LUMENBAZAAR_UPTO_SESSION_CONTRACT_ID");
const testTokenContract = contractId("test-token", "LUMENBAZAAR_TEST_TOKEN_CONTRACT_ID");
const policyWalletContract = contractId("policy-wallet-example", "LUMENBAZAAR_POLICY_WALLET_CONTRACT_ID");

const initialized = [];

await initialize("test-token", testTokenContract, tokenAdmin, [
  "initialize",
  "--admin",
  dryRun ? tokenAdmin : publicKey(tokenAdmin),
]);

await initialize("upto-session", uptoSessionContract, admin, [
  "initialize",
  "--admin",
  dryRun ? admin : publicKey(admin),
  "--asset_policies",
  JSON.stringify([
    {
      asset: testTokenContract,
      max_session_amount: maxSessionAmount,
      max_asset_exposure: maxAssetExposure,
      max_buyer_exposure: maxBuyerExposure,
    },
  ]),
]);

await initialize("policy-wallet-example", policyWalletContract, policyOwner, [
  "initialize",
  "--owner",
  dryRun ? policyOwner : publicKey(policyOwner),
  "--upto_session_contract",
  uptoSessionContract,
]);

if (!dryRun && contracts["upto-session"]) {
  const version = invokeContractTransaction({
    contractId: uptoSessionContract,
    source: admin,
    args: ["interface_version"],
    send: "no",
  }).stdout;
  initialized.push({ name: "upto-session", interfaceVersion: Number(version) });
}

mergeContracts(manifestPath, initialized, {
  dryRun,
  mergeEntries: true,
  fields: { admin: dryRun ? admin : publicKey(admin) },
});

async function initialize(name, id, signer, args) {
  if (!dryRun && !contracts[name] && !process.env[envName(name)]) {
    console.log(`skipped ${name}: not deployed in deployments/testnet.json`);
    return;
  }
  if (typeof existingHash !== "string" || !HASH_PATTERN.test(existingHash)) {
    throw new Error(
      `Existing initialize.transactionHash for ${name} in manifest is invalid: ${JSON.stringify(existingHash)}.`,
    );
  }
  const receipt = await verifyReceipt(existingHash);
  if (
    !receipt ||
    receipt.network !== "testnet" ||
    receipt.transactionHash !== existingHash ||
    receipt.status !== "SUCCESS"
  ) {
    throw new Error(
      `Recorded initialize transaction ${existingHash} for ${name} could not be verified as a successful testnet receipt.`,
    );
  }
  if (expectedSigner && receipt.sourceAccount !== expectedSigner) {
    throw new Error(
      `Recorded initialize transaction ${existingHash} for ${name} was signed by ${receipt.sourceAccount}, expected ${expectedSigner}.`,
    );
  }
  return {
    completed: true,
    transactionHash: existingHash,
    result: { transactionHash: existingHash, receipt },
  };
}

export async function initializeContractStep({
  name,
  contractId,
  signer,
  signerPublicKey,
  args,
  contractEntry,
  dryRun = false,
  hasEnvOverride = false,
  invoke = invokeContractTransaction,
  loadAccountState = () => loadAccountSequenceState({ accountId: signerPublicKey }),
  checkTransactionStatus = async (hash) => {
    try {
      return await rpcCall("getTransaction", { hash });
    } catch {
      return { status: "NOT_FOUND" };
    }
  },
  verifyReceipt = async (transactionHash) => {
    const localPath = join(receiptsDirectory, `${transactionHash}.json`);
    if (existsSync(localPath)) {
      return JSON.parse(readFileSync(localPath, "utf8"));
    }
    const receipt = await fetchReceipt(transactionHash);
    writeReceipt(receipt);
    return receipt;
  },
  recordStepReceipt = recordReceipt,
  recoveryPolicy,
  log = console.log,
}) {
  if (!dryRun && !contractEntry && !hasEnvOverride) {
    log(`skipped ${name}: not deployed in deployments/testnet.json`);
    return { skipped: true, reason: "not-deployed" };
  }

  if (dryRun) {
    invoke({ contractId, source: signer, args, dryRun: true });
    return { skipped: false, dryRun: true };
  }

  const recovery = await executeWithSequenceRecovery({
    operationName: `initialize:${name}`,
    operationType: "initialize-contract",
    sourceAccount: signer,
    network: "testnet",
    redact: [signer],
    recoveryPolicy,
    loadAccountState,
    checkTransactionStatus,
    verifyStepCompleted: () =>
      verifyExistingInitialization({
        name,
        contractEntry,
        expectedSigner: signerPublicKey,
        verifyReceipt,
      }),
    buildAndSubmit: async () => invoke({ contractId, source: signer, args, dryRun: false }),
  });

  if (recovery.alreadyCompleted) {
    const existingHash =
      recovery.result?.transactionHash ?? contractEntry?.initialize?.transactionHash;
    if (existingHash && recovery.attempts > 0) {
      await recordStepReceipt(existingHash);
      log(
        `initialized ${name}: verified previously submitted transaction (${existingHash}) without repeating`,
      );
      return {
        skipped: false,
        alreadyCompleted: true,
        recovered: true,
        entry: { name, initialize: { transactionHash: existingHash } },
      };
    }
    log(`skipped ${name}: already initialized (${existingHash}); preserving existing evidence`);
    return {
      skipped: true,
      alreadyCompleted: true,
      recovered: false,
      entry: { name, initialize: { transactionHash: existingHash } },
    };
  }

  const transactionHash = recovery.result?.transactionHash;
  if (!transactionHash) {
    throw new Error(`Initializing ${name} returned no transaction hash.`);
  }
  await recordStepReceipt(transactionHash);
  if (recovery.recovered) {
    log(
      `initialized ${name}: recovered after sequence conflict in ${recovery.attempts} attempt(s)`,
    );
  } else {
    log(`initialized ${name}`);
  }
  return {
    skipped: false,
    alreadyCompleted: false,
    recovered: recovery.recovered,
    attempts: recovery.attempts,
    entry: { name, initialize: { transactionHash } },
  };
}

async function main() {
  const dryRun = hasFlag("--dry-run");
  const source = sourceAccount("testnet-deployer");
  const manifestPath = join(repoRoot, "deployments", "testnet.json");
  const manifest = readManifest(manifestPath);
  const contracts = manifest.contracts || {};

  if (!dryRun) {
    requireTestnet();
    await verifyTestnetNetwork();
  } else {
    requireTestnet();
  }

  const admin = process.env.LUMENBAZAAR_ADMIN || source;
  const tokenAdmin = process.env.LUMENBAZAAR_TEST_TOKEN_ADMIN || admin;
  const policyOwner = process.env.LUMENBAZAAR_POLICY_OWNER || admin;
  const maxSessionAmount = process.env.LUMENBAZAAR_MAX_SESSION_AMOUNT || "1000000000";
  if (!/^[1-9][0-9]*$/.test(maxSessionAmount)) {
    throw new Error("LUMENBAZAAR_MAX_SESSION_AMOUNT must be a positive integer");
  }
  const maxAssetExposure = process.env.LUMENBAZAAR_MAX_ASSET_EXPOSURE || "100000000000";
  if (!/^[1-9][0-9]*$/.test(maxAssetExposure)) {
    throw new Error("LUMENBAZAAR_MAX_ASSET_EXPOSURE must be a positive integer");
  }
  const maxBuyerExposure = process.env.LUMENBAZAAR_MAX_BUYER_EXPOSURE || "10000000000";
  if (!/^[1-9][0-9]*$/.test(maxBuyerExposure)) {
    throw new Error("LUMENBAZAAR_MAX_BUYER_EXPOSURE must be a positive integer");
  }

  const contractId = (name, variable) =>
    process.env[variable] || contracts[name]?.contractId || `dry-run-${name}`;

  const envName = (name) =>
    ({
      "upto-session": "LUMENBAZAAR_UPTO_SESSION_CONTRACT_ID",
      "test-token": "LUMENBAZAAR_TEST_TOKEN_CONTRACT_ID",
      "policy-wallet-example": "LUMENBAZAAR_POLICY_WALLET_CONTRACT_ID",
    })[name];

  const uptoSessionContract = contractId("upto-session", "LUMENBAZAAR_UPTO_SESSION_CONTRACT_ID");
  const testTokenContract = contractId("test-token", "LUMENBAZAAR_TEST_TOKEN_CONTRACT_ID");
  const policyWalletContract = contractId(
    "policy-wallet-example",
    "LUMENBAZAAR_POLICY_WALLET_CONTRACT_ID",
  );

  const adminPublicKey = dryRun ? admin : publicKey(admin);
  const tokenAdminPublicKey = dryRun ? tokenAdmin : publicKey(tokenAdmin);
  const policyOwnerPublicKey = dryRun ? policyOwner : publicKey(policyOwner);

  const steps = [
    {
      name: "test-token",
      contractId: testTokenContract,
      signer: tokenAdmin,
      signerPublicKey: tokenAdminPublicKey,
      args: ["initialize", "--admin", tokenAdminPublicKey],
    },
    {
      name: "upto-session",
      contractId: uptoSessionContract,
      signer: admin,
      signerPublicKey: adminPublicKey,
      args: [
        "initialize",
        "--admin",
        adminPublicKey,
        "--asset_policies",
        JSON.stringify([
          {
            asset: testTokenContract,
            max_session_amount: maxSessionAmount,
            max_asset_exposure: maxAssetExposure,
            max_buyer_exposure: maxBuyerExposure,
          },
        ]),
      ],
    },
    {
      name: "policy-wallet-example",
      contractId: policyWalletContract,
      signer: policyOwner,
      signerPublicKey: policyOwnerPublicKey,
      args: [
        "initialize",
        "--owner",
        policyOwnerPublicKey,
        "--upto_session_contract",
        uptoSessionContract,
      ],
    },
  ];

  const initialized = [];
  for (const step of steps) {
    const outcome = await initializeContractStep({
      ...step,
      contractEntry: contracts[step.name],
      hasEnvOverride: Boolean(process.env[envName(step.name)]),
      dryRun,
    });
    if (!dryRun && outcome.entry && !outcome.skipped) {
      initialized.push(outcome.entry);
      // Persist each completed initialization immediately so later sequence failures never repeat earlier steps.
      mergeContracts(manifestPath, [outcome.entry], {
        dryRun: false,
        mergeEntries: true,
        fields: { admin: adminPublicKey },
      });
    }
  }

  if (!dryRun && contracts["upto-session"]) {
    const version = invokeContractTransaction({
      contractId: uptoSessionContract,
      source: admin,
      args: ["interface_version"],
      send: "no",
    }).stdout;
    initialized.push({ name: "upto-session", interfaceVersion: Number(version) });
  }

  mergeContracts(manifestPath, initialized, {
    dryRun,
    mergeEntries: true,
    fields: { admin: adminPublicKey },
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main();
}
