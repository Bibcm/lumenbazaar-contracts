import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
  DEFAULT_RPC_RETRY_POLICY,
  DEFAULT_SEQUENCE_RECOVERY_POLICY,
  KNOWN_NETWORK_PASSPHRASES,
  SAFE_SEQUENCE_RETRY_OPERATIONS,
  SUPPORTED_NETWORKS,
  SequenceRecoveryError,
  classifyRpcError,
  classifySequenceConflict,
  computeNetworkId,
  deployContract,
  executeWithSequenceRecovery,
  findContractId,
  formatCommand,
  getContractEntry,
  invokeContract,
  isOperationSafeForSequenceRetry,
  loadAccountSequenceState,
  mergeContracts,
  networkArgs,
  parseNetworkPassphraseFromCli,
  quoteArg,
  readManifest,
  resolveExpectedNetworkIdentity,
  resolveRpcRetryPolicy,
  resolveSequenceRecoveryPolicy,
  runStellar,
  runStellarTransaction,
  submitTransactionWithRetry,
  validateNetwork,
  verifyNetworkPassphrase,
  verifyNetworkPassphraseSync,
  withBoundedRetry,
  writeManifest,
} from "./stellar-cli.mjs";
import { runResumableDeployment } from "./deploy-journal.mjs";
import { initializeContractStep } from "../testnet/initialize-testnet.mjs";

test("command arguments are asserted as distinct arrays without shell interpolation", () => {
  const recorded = [];
  const mockExec = (cmd, args, opts) => {
    recorded.push({ cmd, args, opts });
    return "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM";
  };

  const wasmPath = "path with spaces/target/release/contract.wasm";
  const source = "GCYEX7MPJL64ZJ7ABZSPRC7YEBSI7OMC62FFEVFHCZFREBOYJPQDUCYJ";

  deployContract({
    name: "upto-session",
    wasm: wasmPath,
    alias: "alias-with-spaces and special chars",
    source,
    network: "testnet",
    exec: mockExec,
  });

  assert.equal(recorded.length, 1);
  assert.equal(recorded[0].cmd, "stellar");
  assert.deepEqual(recorded[0].args, [
    "contract",
    "deploy",
    "--wasm",
    wasmPath,
    "--source-account",
    source,
    "--network",
    "testnet",
    "--alias",
    "alias-with-spaces and special chars",
  ]);

  // Argument containing space must be intact as single array element
  assert.equal(recorded[0].args[3], wasmPath);
});

test("invokeContract constructs exact arguments array with parameters", () => {
  const recorded = [];
  const mockExec = (cmd, args) => {
    recorded.push({ cmd, args });
    return "success";
  };

  invokeContract({
    contractId: "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
    source: "local-deployer",
    network: "local",
    args: ["initialize", "--admin", "local-deployer", "--cap", "100"],
    exec: mockExec,
  });

  assert.equal(recorded.length, 1);
  assert.deepEqual(recorded[0].args, [
    "contract",
    "invoke",
    "--id",
    "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
    "--source-account",
    "local-deployer",
    "--network",
    "local",
    "--",
    "initialize",
    "--admin",
    "local-deployer",
    "--cap",
    "100",
  ]);
});

test("nonzero exits produce actionable distinct failures preserving stderr", () => {
  const mockFailExec = () => {
    const error = new Error("Command failed: stellar contract deploy");
    error.status = 127;
    error.stderr = "error: transaction submission failed: host error";
    error.stdout = "tx_id: 123";
    throw error;
  };

  assert.throws(
    () => runStellar(["contract", "deploy"], { exec: mockFailExec }),
    (err) => {
      assert.equal(err.status, 127);
      assert.equal(err.stderr, "error: transaction submission failed: host error");
      assert.match(err.message, /exit code 127/);
      assert.match(err.message, /transaction submission failed: host error/);
      return true;
    },
  );
});

test("malformed deployment output without contract ID fails distinctly", () => {
  const mockExec = () => "Transaction processed successfully but no ID printed\nRandom info";

  assert.throws(
    () =>
      deployContract({
        name: "test-token",
        wasm: "token.wasm",
        alias: "token-alias",
        source: "deployer",
        network: "local",
        exec: mockExec,
      }),
    /Failed to extract valid contract ID from deployment output for test-token/,
  );
});

test("findContractId correctly parses last valid C-address from multi-line output", () => {
  const output = `
    Simulating transaction...
    Result: Ok
    CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM
    Done!
  `;
  assert.equal(
    findContractId(output),
    "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
  );
  assert.equal(findContractId(""), undefined);
  assert.equal(findContractId("No contract here"), undefined);
});

test("unsupported networks fail closed with actionable error", () => {
  assert.throws(
    () => validateNetwork("unknown-net"),
    /Unsupported network "unknown-net"/,
  );
  assert.throws(() => validateNetwork(""), /Network must be a non-empty string/);

  for (const net of SUPPORTED_NETWORKS) {
    assert.equal(validateNetwork(net), net);
  }

  // NetworkArgs validation
  const originalEnv = process.env.STELLAR_NETWORK;
  try {
    delete process.env.STELLAR_NETWORK;
    assert.throws(() => networkArgs("invalid_network"), /Unsupported network/);
    assert.deepEqual(networkArgs("testnet"), ["--network", "testnet"]);

    process.env.STELLAR_NETWORK = "bad-env-network";
    assert.throws(() => networkArgs("testnet"), /Unsupported network "bad-env-network"/);
  } finally {
    if (originalEnv !== undefined) {
      process.env.STELLAR_NETWORK = originalEnv;
    } else {
      delete process.env.STELLAR_NETWORK;
    }
  }
});

test("readManifest produces distinct errors on malformed JSON and structure", () => {
  const dir = mkdtempSync(join(tmpdir(), "stellar-cli-test-"));
  try {
    const missingPath = join(dir, "missing.json");
    assert.deepEqual(readManifest(missingPath), { contracts: {} });

    const malformedPath = join(dir, "malformed.json");
    writeFileSync(malformedPath, "{ invalid json", "utf8");
    assert.throws(
      () => readManifest(malformedPath),
      /Malformed JSON in deployment manifest at/,
    );

    const arrayPath = join(dir, "array.json");
    writeFileSync(arrayPath, "[]", "utf8");
    assert.throws(
      () => readManifest(arrayPath),
      /expected a JSON object/,
    );

    const badContractsPath = join(dir, "bad-contracts.json");
    writeFileSync(badContractsPath, JSON.stringify({ contracts: "not-an-object" }), "utf8");
    assert.throws(
      () => readManifest(badContractsPath),
      /"contracts" field must be an object/,
    );

    const validPath = join(dir, "valid.json");
    const manifest = {
      contracts: {
        "upto-session": {
          contractId: "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
        },
      },
    };
    writeFileSync(validPath, JSON.stringify(manifest), "utf8");
    const read = readManifest(validPath);
    assert.deepEqual(read, manifest);

    // Test getContractEntry
    const entry = getContractEntry(read, "upto-session");
    assert.equal(entry.contractId, "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM");

    assert.throws(
      () => getContractEntry(read, "missing-contract"),
      /Contract "missing-contract" not found in manifest/,
    );

    assert.throws(
      () =>
        getContractEntry(
          { contracts: { invalid: { contractId: "not-a-valid-id" } } },
          "invalid",
        ),
      /missing a valid contractId/,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("dry-run mode performs no process execution or filesystem mutation", () => {
  let executed = false;
  const mockExec = () => {
    executed = true;
    return "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM";
  };

  const output = runStellar(["contract", "build"], { dryRun: true, exec: mockExec });
  assert.equal(output, "");
  assert.equal(executed, false);

  const deployment = deployContract({
    name: "upto-session",
    wasm: "target/wasm.wasm",
    alias: "alias",
    source: "deployer",
    network: "local",
    dryRun: true,
    exec: mockExec,
  });
  assert.equal(deployment.contractId, "dry-run");
  assert.equal(executed, false);

  // Filesystem mutation check during dry run
  const dir = mkdtempSync(join(tmpdir(), "dryrun-test-"));
  try {
    const targetPath = join(dir, "manifest.json");
    writeManifest(targetPath, { contracts: {} }, { dryRun: true });
    assert.equal(existsSync(targetPath), false);

    mergeContracts(targetPath, [deployment], { dryRun: true });
    assert.equal(existsSync(targetPath), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("formatCommand correctly quotes paths containing spaces for dry-run inspection", () => {
  const formatted = formatCommand("stellar", [
    "contract",
    "deploy",
    "--wasm",
    "C:/Path With Spaces/my contract.wasm",
    "--network",
    "testnet",
  ]);
  assert.equal(
    formatted,
    'stellar contract deploy --wasm "C:/Path With Spaces/my contract.wasm" --network testnet',
  );

  assert.equal(quoteArg("normal_arg-123.wasm"), "normal_arg-123.wasm");
  assert.equal(quoteArg("spaced arg"), '"spaced arg"');
});

// ── Issue #143: Network passphrase verification before transaction signing ──

test("known testnet and local identities pass pre-signing network passphrase verification", async () => {
  const testnetIdentity = verifyNetworkPassphraseSync({
    network: "testnet",
    actualPassphrase: KNOWN_NETWORK_PASSPHRASES.testnet,
  });
  assert.equal(testnetIdentity.network, "testnet");
  assert.equal(testnetIdentity.passphrase, "Test SDF Network ; September 2015");
  assert.equal(
    testnetIdentity.networkId,
    computeNetworkId("Test SDF Network ; September 2015"),
  );
  assert.equal(testnetIdentity.isCustom, false);

  const localIdentity = verifyNetworkPassphraseSync({
    network: "local",
    resolveNetwork: () => KNOWN_NETWORK_PASSPHRASES.local,
  });
  assert.equal(localIdentity.network, "local");
  assert.equal(localIdentity.passphrase, "Standalone Network ; February 2017");
  assert.equal(
    localIdentity.networkId,
    computeNetworkId("Standalone Network ; February 2017"),
  );
  assert.equal(localIdentity.isCustom, false);

  // Async verification via RPC getNetwork returns matching identity
  const rpcIdentity = await verifyNetworkPassphrase({
    network: "testnet",
    rpcUrl: "https://rpc.example.invalid",
    fetchImpl: async () => ({
      ok: true,
      json: async () => ({
        jsonrpc: "2.0",
        id: 1,
        result: { passphrase: KNOWN_NETWORK_PASSPHRASES.testnet, protocolVersion: 22 },
      }),
    }),
  });
  assert.equal(rpcIdentity.passphrase, KNOWN_NETWORK_PASSPHRASES.testnet);
  assert.equal(rpcIdentity.networkId, testnetIdentity.networkId);

  // CLI output parser supports both JSON and key-value formats
  assert.equal(
    parseNetworkPassphraseFromCli(
      JSON.stringify({ passphrase: KNOWN_NETWORK_PASSPHRASES.local }),
      "local",
    ),
    KNOWN_NETWORK_PASSPHRASES.local,
  );
  assert.equal(
    parseNetworkPassphraseFromCli("Passphrase: Test SDF Network ; September 2015\n", "testnet"),
    KNOWN_NETWORK_PASSPHRASES.testnet,
  );
});

test("custom networks require an explicit expected passphrase", async () => {
  assert.throws(
    () => resolveExpectedNetworkIdentity("private-devnet", { env: {} }),
    (err) => {
      assert.equal(err.code, "MISSING_EXPECTED_NETWORK_PASSPHRASE");
      assert.match(err.message, /requires an explicit expected passphrase/);
      return true;
    },
  );

  const customPassphrase = "Synthetic Custom Network ; 2026";
  const resolved = await verifyNetworkPassphrase({
    network: "private-devnet",
    expectedPassphrase: customPassphrase,
    actualPassphrase: customPassphrase,
    env: {},
  });
  assert.equal(resolved.isCustom, true);
  assert.equal(resolved.passphrase, customPassphrase);
  assert.equal(resolved.networkId, computeNetworkId(customPassphrase));

  await assert.rejects(
    () =>
      verifyNetworkPassphrase({
        network: "private-devnet",
        expectedPassphrase: customPassphrase,
        actualPassphrase: KNOWN_NETWORK_PASSPHRASES.testnet,
        env: {},
      }),
    (err) => err.code === "NETWORK_PASSPHRASE_MISMATCH",
  );
});

test("network passphrase mismatch fails before account authorization, signing, or submission", async () => {
  // Even when the RPC hostname looks like testnet, a mismatched passphrase from getNetwork fails closed.
  await assert.rejects(
    () =>
      verifyNetworkPassphrase({
        network: "testnet",
        rpcUrl: "https://soroban-testnet.stellar.org",
        fetchImpl: async () => ({
          ok: true,
          json: async () => ({
            jsonrpc: "2.0",
            id: 1,
            result: { passphrase: KNOWN_NETWORK_PASSPHRASES.mainnet },
          }),
        }),
      }),
    (err) => {
      assert.equal(err.code, "NETWORK_PASSPHRASE_MISMATCH");
      assert.match(err.message, /Aborting before transaction signing/);
      return true;
    },
  );

  // deployContract, invokeContract, and runStellarTransaction must NOT invoke CLI on mismatch.
  let cliInvoked = false;
  const forbiddenExec = () => {
    cliInvoked = true;
    return "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM";
  };
  const forbiddenSpawn = () => {
    cliInvoked = true;
    return { status: 0, stdout: "", stderr: "" };
  };

  assert.throws(
    () =>
      deployContract({
        name: "upto-session",
        wasm: "target/upto.wasm",
        alias: "upto-testnet",
        source: "testnet-deployer",
        network: "testnet",
        actualPassphrase: KNOWN_NETWORK_PASSPHRASES.local,
        exec: forbiddenExec,
      }),
    (err) => err.code === "NETWORK_PASSPHRASE_MISMATCH",
  );
  assert.equal(cliInvoked, false);

  assert.throws(
    () =>
      invokeContract({
        contractId: "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM",
        source: "testnet-deployer",
        network: "testnet",
        args: ["initialize"],
        actualPassphrase: KNOWN_NETWORK_PASSPHRASES.mainnet,
        exec: forbiddenExec,
      }),
    (err) => err.code === "NETWORK_PASSPHRASE_MISMATCH",
  );
  assert.equal(cliInvoked, false);

  assert.throws(
    () =>
      runStellarTransaction(["contract", "upload", "--network", "testnet", "--source-account", "S-SYNTHETIC-SECRET"], {
        actualPassphrase: KNOWN_NETWORK_PASSPHRASES.mainnet,
        execute: forbiddenSpawn,
      }),
    (err) => {
      assert.equal(err.code, "NETWORK_PASSPHRASE_MISMATCH");
      assert.ok(!err.message.includes("S-SYNTHETIC-SECRET"));
      return true;
    },
  );
  assert.equal(cliInvoked, false);
});

// ── Issue #142: Bounded RPC retries, timeouts, and submission identity verification ──

test("retryable and terminal RPC errors are classified separately", () => {
  const retryableCases = [
    Object.assign(new Error("connect ETIMEDOUT"), { code: "ETIMEDOUT" }),
    Object.assign(new Error("read ECONNRESET"), { code: "ECONNRESET" }),
    Object.assign(new Error("request aborted"), { name: "AbortError" }),
    Object.assign(new Error("getNetwork returned HTTP 429."), { httpStatus: 429 }),
    Object.assign(new Error("simulateTransaction returned HTTP 503."), { httpStatus: 503 }),
    new Error("RPC returned TRY_AGAIN_LATER"),
  ];
  for (const err of retryableCases) {
    const classified = classifyRpcError(err);
    assert.equal(classified.retryable, true, `expected retryable for: ${err.message}`);
  }

  const terminalCases = [
    new Error("HostError: Error(Contract, #8)"),
    new Error("HostError: Error(Auth, InvalidAction)"),
    new Error("transaction failed with tx_bad_seq"),
    new Error("Cannot assemble a transaction from a failed simulation: InvalidAction"),
    Object.assign(new Error("simulateTransaction returned HTTP 400."), { httpStatus: 400 }),
    Object.assign(new Error("passphrase mismatch"), { code: "NETWORK_PASSPHRASE_MISMATCH" }),
    Object.assign(new Error("tx identity mismatch"), { code: "TRANSACTION_IDENTITY_MISMATCH" }),
    new Error("unrecognized local error"),
  ];
  for (const err of terminalCases) {
    const classified = classifyRpcError(err);
    assert.equal(classified.retryable, false, `expected terminal for: ${err.message}`);
  }
});

test("withBoundedRetry retries transient errors with bounded backoff and stops immediately on deterministic errors", async () => {
  let nowMs = 1_000;
  const delays = [];
  let attempts = 0;

  const value = await withBoundedRetry(
    async ({ attempt }) => {
      attempts = attempt;
      if (attempt < 3) {
        const err = new Error("getLatestLedger returned HTTP 503.");
        err.httpStatus = 503;
        throw err;
      }
      return "ok";
    },
    {
      maxAttempts: 4,
      attemptTimeoutMs: 5_000,
      totalTimeoutMs: 30_000,
      initialDelayMs: 100,
      maxDelayMs: 500,
      backoffFactor: 2,
      now: () => nowMs,
      sleep: async (ms) => {
        delays.push(ms);
        nowMs += ms;
      },
    },
  );
  assert.equal(value, "ok");
  assert.equal(attempts, 3);
  assert.deepEqual(delays, [100, 200]);

  // Deterministic contract error must fail after 1 attempt with zero sleeps.
  let contractAttempts = 0;
  const contractDelays = [];
  await assert.rejects(
    () =>
      withBoundedRetry(
        async () => {
          contractAttempts += 1;
          throw new Error("HostError: Error(Contract, #6)");
        },
        {
          maxAttempts: 4,
          initialDelayMs: 100,
          sleep: async (ms) => {
            contractDelays.push(ms);
          },
        },
      ),
    /Error\(Contract, #6\)/,
  );
  assert.equal(contractAttempts, 1);
  assert.deepEqual(contractDelays, []);
});

test("withBoundedRetry enforces maximum attempts and total duration bounds", async () => {
  let nowMs = 0;
  const delays = [];
  let attempts = 0;

  await assert.rejects(
    () =>
      withBoundedRetry(
        async () => {
          attempts += 1;
          nowMs += 100;
          const err = new Error("socket hang up");
          err.code = "ECONNRESET";
          throw err;
        },
        {
          maxAttempts: 3,
          attemptTimeoutMs: 1_000,
          totalTimeoutMs: 10_000,
          initialDelayMs: 200,
          maxDelayMs: 1_000,
          backoffFactor: 2,
          now: () => nowMs,
          sleep: async (ms) => {
            delays.push(ms);
            nowMs += ms;
          },
        },
      ),
    (err) => {
      assert.equal(err.code, "RPC_RETRY_EXHAUSTED");
      assert.equal(err.attempts, 3);
      return true;
    },
  );
  assert.equal(attempts, 3);
  assert.deepEqual(delays, [200, 400]);

  // Total deadline stops retries even when maxAttempts is higher.
  let clock = 0;
  let deadlineAttempts = 0;
  await assert.rejects(
    () =>
      withBoundedRetry(
        async () => {
          deadlineAttempts += 1;
          clock += 400;
          const err = new Error("connect ETIMEDOUT");
          err.code = "ETIMEDOUT";
          throw err;
        },
        {
          maxAttempts: 10,
          attemptTimeoutMs: 500,
          totalTimeoutMs: 600,
          initialDelayMs: 300,
          maxDelayMs: 1_000,
          now: () => clock,
          sleep: async (ms) => {
            clock += ms;
          },
        },
      ),
    (err) => {
      assert.equal(err.code, "RPC_TOTAL_TIMEOUT_EXCEEDED");
      assert.equal(err.attempts, 1);
      return true;
    },
  );
  assert.equal(deadlineAttempts, 1);

  // Policy resolver enforces positive bounds
  assert.equal(resolveRpcRetryPolicy({}).maxAttempts, DEFAULT_RPC_RETRY_POLICY.maxAttempts);
  assert.throws(() => resolveRpcRetryPolicy({ maxAttempts: 0 }), /maxAttempts must be an integer >= 1/);
});

test("submitTransactionWithRetry verifies transaction identity before sending and resending", async () => {
  const txHash = "a".repeat(64);
  const otherHash = "b".repeat(64);
  const signedXdr = "AAAAAgAAAABsyntheticSignedEnvelopeBase64==";

  // Hash mismatch before first attempt must fail without calling sendTransaction.
  let sentCount = 0;
  await assert.rejects(
    () =>
      submitTransactionWithRetry({
        signedXdr,
        expectedTransactionHash: txHash,
        computeTransactionHash: () => otherHash,
        sendTransaction: async () => {
          sentCount += 1;
          return { transactionHash: otherHash };
        },
      }),
    (err) => err.code === "TRANSACTION_IDENTITY_MISMATCH",
  );
  assert.equal(sentCount, 0);

  // Transient failure on attempt 1 checks transaction status on attempt 2; if already landed, does not resend.
  let sends = 0;
  let statusChecks = 0;
  const landed = await submitTransactionWithRetry({
    signedXdr,
    expectedTransactionHash: txHash,
    computeTransactionHash: () => txHash,
    checkTransactionStatus: async (hash) => {
      statusChecks += 1;
      assert.equal(hash, txHash);
      return { status: "SUCCESS", ledger: 12345 };
    },
    sendTransaction: async ({ transactionHash }) => {
      sends += 1;
      assert.equal(transactionHash, txHash);
      const err = new Error("sendTransaction returned HTTP 504.");
      err.httpStatus = 504;
      throw err;
    },
    retryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
  });
  assert.equal(sends, 1);
  assert.equal(statusChecks, 1);
  assert.equal(landed.alreadySubmitted, true);
  assert.equal(landed.status, "SUCCESS");
  assert.equal(landed.transactionHash, txHash);

  // Transient failure when status is NOT_FOUND retries the exact same transaction identity and succeeds.
  let retrySends = 0;
  const resent = await submitTransactionWithRetry({
    signedXdr,
    expectedTransactionHash: txHash,
    computeTransactionHash: () => txHash,
    checkTransactionStatus: async () => ({ status: "NOT_FOUND" }),
    sendTransaction: async ({ transactionHash }) => {
      retrySends += 1;
      if (retrySends === 1) {
        const err = new Error("read ECONNRESET");
        err.code = "ECONNRESET";
        throw err;
      }
      return { transactionHash, status: 0 };
    },
    retryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
  });
  assert.equal(retrySends, 2);
  assert.equal(resent.alreadySubmitted, false);
  assert.equal(resent.transactionHash, txHash);
});

// ── Issue #326: Safe recovery from deployment sequence-number conflicts ──

const SYNTHETIC_DEPLOYER = "GCYEX7MPJL64ZJ7ABZSPRC7YEBSI7OMC62FFEVFHCZFREBOYJPQDUCYJ";
const SYNTHETIC_CONTRACT_1 = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM";
const SYNTHETIC_CONTRACT_2 = "CBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB2L6A";

function syntheticReceipt(transactionHash, sourceAccount = SYNTHETIC_DEPLOYER, status = "SUCCESS") {
  return {
    schemaVersion: 1,
    network: "testnet",
    networkPassphrase: KNOWN_NETWORK_PASSPHRASES.testnet,
    transactionHash,
    status,
    ledger: 5000100,
    createdAt: "2026-12-20T00:00:00Z",
    sourceAccount,
  };
}

test("bad-sequence, stale-account, and ambiguous submission failures are classified explicitly", () => {
  const badSeqErrors = [
    new Error("transaction submission failed: tx_bad_seq"),
    Object.assign(new Error("RPC error"), { stderr: "TransactionResultCode::TxBadSeq" }),
    Object.assign(new Error("sequence number does not match source account"), { code: "TX_BAD_SEQ" }),
    Object.assign(new Error("failed"), { resultCode: "tx_bad_seq" }),
  ];
  for (const err of badSeqErrors) {
    const seq = classifySequenceConflict(err);
    assert.equal(seq.isSequenceConflict, true, `expected sequence conflict for ${err.message}`);
    assert.equal(seq.kind, "bad_sequence");
    const rpc = classifyRpcError(err);
    assert.equal(rpc.retryable, false, "tx_bad_seq must never be blindly retried by transport retry");
    assert.equal(rpc.category, "sequence_conflict");
  }

  const staleAccountErrors = [
    Object.assign(new Error("account state is stale"), { code: "STALE_ACCOUNT_STATE" }),
    new Error("source account is stale before submission"),
  ];
  for (const err of staleAccountErrors) {
    const seq = classifySequenceConflict(err);
    assert.equal(seq.isSequenceConflict, true);
    assert.equal(seq.kind, "stale_account");
    assert.equal(classifyRpcError(err).retryable, false);
  }

  const ambiguousErrors = [
    Object.assign(new Error("timeout"), { code: "RPC_RETRY_EXHAUSTED" }),
    Object.assign(new Error("timed out"), { outcome: { status: "TIMED_OUT" } }),
    Object.assign(new Error("pending"), { code: "AMBIGUOUS_SUBMISSION" }),
  ];
  for (const err of ambiguousErrors) {
    const seq = classifySequenceConflict(err);
    assert.equal(seq.isSequenceConflict, false);
    assert.equal(seq.isAmbiguous, true);
    assert.equal(seq.kind, "ambiguous_submission");
  }

  const nonSequenceErrors = [
    new Error("HostError: Error(Contract, #8)"),
    new Error("transaction failed: tx_bad_auth"),
    Object.assign(new Error("passphrase mismatch"), { code: "NETWORK_PASSPHRASE_MISMATCH" }),
  ];
  for (const err of nonSequenceErrors) {
    const seq = classifySequenceConflict(err);
    assert.equal(seq.isSequenceConflict, false);
    assert.equal(seq.isAmbiguous, false);
    assert.equal(seq.kind, "none");
  }

  assert.deepEqual(SAFE_SEQUENCE_RETRY_OPERATIONS, [
    "upload-wasm",
    "deploy-contract",
    "initialize-contract",
  ]);
  assert.equal(isOperationSafeForSequenceRetry("upload-wasm"), true);
  assert.equal(isOperationSafeForSequenceRetry("deploy-contract"), true);
  assert.equal(isOperationSafeForSequenceRetry("initialize-contract"), true);
  assert.equal(isOperationSafeForSequenceRetry("transfer"), false);
  assert.equal(isOperationSafeForSequenceRetry(undefined), false);
});

test("stale sequence never causes blind resubmission of the same signed envelope", async () => {
  const txHash = "1".repeat(64);
  const signedXdr = "AAAAAgAAAABstaleSequenceEnvelopeBase64==";

  // 1. submitTransactionWithRetry must stop after 1 attempt on tx_bad_seq with zero resends.
  let transportSends = 0;
  await assert.rejects(
    () =>
      submitTransactionWithRetry({
        signedXdr,
        expectedTransactionHash: txHash,
        computeTransactionHash: () => txHash,
        sendTransaction: async () => {
          transportSends += 1;
          throw new Error("tx send failed: tx_bad_seq");
        },
        retryPolicy: { maxAttempts: 4, initialDelayMs: 0, maxDelayMs: 0 },
      }),
    /tx_bad_seq/,
  );
  assert.equal(transportSends, 1);

  // 2. executeWithSequenceRecovery blocks any callback that attempts to reuse a stale signed envelope.
  let reloaded = 0;
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "upload:upto-session",
        operationType: "upload-wasm",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => {
          reloaded += 1;
          return { accountId: SYNTHETIC_DEPLOYER, sequence: String(100 + reloaded) };
        },
        buildAndSubmit: async ({ attempt, registerEnvelope }) => {
          registerEnvelope({ signedXdr, transactionHash: txHash });
          if (attempt === 1) {
            const err = new Error("tx_bad_seq");
            err.transactionHash = txHash;
            throw err;
          }
          return { transactionHash: txHash };
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => {
      assert.ok(err instanceof SequenceRecoveryError);
      assert.equal(err.code, "STALE_ENVELOPE_RESUBMISSION_BLOCKED");
      return true;
    },
  );
});

test("concurrent transaction fixture reloads account state and rebuilds safe operation within retry bound", async () => {
  // Fixture: another transaction consumes sequence 100 -> 101 between simulation and submission,
  // and a second concurrent transaction consumes 101 -> 102 before attempt 2. Attempt 3 succeeds.
  let chainSequence = 100n;
  const submittedEnvelopes = [];
  const events = [];
  const delays = [];

  const outcome = await executeWithSequenceRecovery({
    operationName: "deploy:upto-session",
    operationType: "deploy-contract",
    sourceAccount: SYNTHETIC_DEPLOYER,
    loadAccountState: async () => ({
      accountId: SYNTHETIC_DEPLOYER,
      sequence: chainSequence.toString(),
      lastModifiedLedger: 5000100,
    }),
    buildAndSubmit: async ({ attempt, accountState, registerEnvelope }) => {
      const targetSeq = accountState.sequenceBigInt + 1n;
      const signedXdr = `AAAAAgAAAABsyntheticEnvelopeSeq${targetSeq}Attempt${attempt}==`;
      const txHash = String(attempt).repeat(64);
      registerEnvelope({ signedXdr, transactionHash: txHash });
      submittedEnvelopes.push({ attempt, targetSeq: targetSeq.toString(), signedXdr, txHash });

      if (attempt < 3) {
        // Concurrent transaction consumes targetSeq before our submission reaches the network.
        chainSequence += 1n;
        const err = new Error(`stellar contract deploy failed: tx_bad_seq (expected ${chainSequence + 1n})`);
        err.transactionHash = txHash;
        throw err;
      }

      chainSequence = targetSeq;
      return {
        contractId: SYNTHETIC_CONTRACT_1,
        transactionHash: txHash,
        signedXdr,
      };
    },
    recoveryPolicy: { maxAttempts: 3, initialDelayMs: 50, maxDelayMs: 500, backoffFactor: 2 },
    sleep: async (ms) => {
      delays.push(ms);
    },
    log: (entry) => events.push(entry),
  });

  assert.equal(outcome.recovered, true);
  assert.equal(outcome.alreadyCompleted, false);
  assert.equal(outcome.attempts, 3);
  assert.equal(outcome.result.contractId, SYNTHETIC_CONTRACT_1);
  assert.deepEqual(delays, [50, 100]);

  // Every attempt built a distinct envelope with an updated sequence number.
  assert.deepEqual(
    submittedEnvelopes.map((e) => e.targetSeq),
    ["101", "102", "103"],
  );
  assert.equal(new Set(submittedEnvelopes.map((e) => e.signedXdr)).size, 3);

  // Clear operator events recorded for detection, account reload, rebuild, and recovery.
  const eventNames = events.map((e) => e.event);
  assert.ok(eventNames.includes("deployment.sequence-conflict.detected"));
  assert.ok(eventNames.includes("deployment.sequence-conflict.account-reloaded"));
  assert.ok(eventNames.includes("deployment.sequence-conflict.rebuilding"));
  assert.ok(eventNames.includes("deployment.sequence-conflict.recovered"));
});

test("sequence recovery enforces bounded retry count and rejects unsafe operation types", async () => {
  // 1. Bounded retry exhaustion
  let seq = 500n;
  let attempts = 0;
  const events = [];
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "upload:test-token",
        operationType: "upload-wasm",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: seq.toString() }),
        buildAndSubmit: async ({ attempt, registerEnvelope }) => {
          attempts += 1;
          seq += 1n;
          const txHash = String(attempt).repeat(64);
          registerEnvelope({ signedXdr: `envelope-${attempt}`, transactionHash: txHash });
          const err = new Error("tx_bad_seq");
          err.transactionHash = txHash;
          throw err;
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: (entry) => events.push(entry),
      }),
    (err) => {
      assert.ok(err instanceof SequenceRecoveryError);
      assert.equal(err.code, "SEQUENCE_CONFLICT_EXHAUSTED");
      assert.equal(err.attempts, 3);
      assert.match(err.message, /exhausted after 3 attempt\(s\)/);
      assert.match(err.message, /--resume/);
      return true;
    },
  );
  assert.equal(attempts, 3);
  assert.ok(events.some((e) => e.event === "deployment.sequence-conflict.exhausted"));

  // 2. Unsafe operation type fails closed immediately without retry
  let unsafeAttempts = 0;
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "transfer:lbt",
        operationType: "transfer",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "500" }),
        buildAndSubmit: async () => {
          unsafeAttempts += 1;
          throw new Error("tx_bad_seq");
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => {
      assert.ok(err instanceof SequenceRecoveryError);
      assert.equal(err.code, "UNSAFE_SEQUENCE_RETRY");
      return true;
    },
  );
  assert.equal(unsafeAttempts, 1);

  // 3. Policy resolver validates bounds
  assert.equal(
    resolveSequenceRecoveryPolicy({}, {}).maxAttempts,
    DEFAULT_SEQUENCE_RECOVERY_POLICY.maxAttempts,
  );
  assert.throws(
    () => resolveSequenceRecoveryPolicy({ maxAttempts: 0 }),
    /maxAttempts must be an integer >= 1/,
  );
});

test("ambiguous submission outcome fixtures handle SUCCESS, PENDING, FAILED, unchanged-seq, and concurrent-displaced", async () => {
  const txHash1 = "a".repeat(64);
  const txHash2 = "b".repeat(64);

  // Case 1: Timeout after submission, but transaction actually landed (SUCCESS) -> preserve evidence, no rebuild.
  let buildsCase1 = 0;
  const landed = await executeWithSequenceRecovery({
    operationName: "initialize:test-token",
    operationType: "initialize-contract",
    sourceAccount: SYNTHETIC_DEPLOYER,
    loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "200" }),
    checkTransactionStatus: async (hash) => {
      assert.equal(hash, txHash1);
      return { status: "SUCCESS", result: { transactionHash: txHash1, ledger: 5000200 } };
    },
    buildAndSubmit: async ({ registerEnvelope }) => {
      buildsCase1 += 1;
      registerEnvelope({ signedXdr: "ambiguous-envelope-1", transactionHash: txHash1 });
      const err = new Error("submit timed out");
      err.code = "RPC_RETRY_EXHAUSTED";
      err.transactionHash = txHash1;
      throw err;
    },
    recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
    log: () => {},
  });
  assert.equal(buildsCase1, 1);
  assert.equal(landed.alreadyCompleted, true);
  assert.equal(landed.recovered, true);
  assert.equal(landed.result.transactionHash, txHash1);

  // Case 2: Timeout after submission, transaction is still PENDING -> fail closed, no rebuild.
  let buildsCase2 = 0;
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "deploy:test-token",
        operationType: "deploy-contract",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "200" }),
        checkTransactionStatus: async () => ({ status: "PENDING" }),
        buildAndSubmit: async ({ registerEnvelope }) => {
          buildsCase2 += 1;
          registerEnvelope({ signedXdr: "ambiguous-envelope-2", transactionHash: txHash1 });
          const err = new Error("timed out waiting for receipt");
          err.outcome = { status: "TIMED_OUT" };
          err.transactionHash = txHash1;
          throw err;
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => err instanceof SequenceRecoveryError && err.code === "AMBIGUOUS_SUBMISSION_OUTCOME",
  );
  assert.equal(buildsCase2, 1);

  // Case 3: Timeout after submission, transaction FAILED on ledger -> fail closed preserving evidence.
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "initialize:upto-session",
        operationType: "initialize-contract",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "200" }),
        checkTransactionStatus: async () => ({ status: "FAILED", resultCode: "tx_failed" }),
        buildAndSubmit: async ({ registerEnvelope }) => {
          registerEnvelope({ signedXdr: "ambiguous-envelope-3", transactionHash: txHash1 });
          const err = new Error("timed out");
          err.code = "AMBIGUOUS_SUBMISSION";
          err.transactionHash = txHash1;
          throw err;
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => err instanceof SequenceRecoveryError && err.code === "TRANSACTION_FAILED_ON_LEDGER",
  );

  // Case 4: Timeout after submission, tx NOT_FOUND, sequence did NOT advance -> still ambiguous, fail closed.
  let buildsCase4 = 0;
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "deploy:policy-wallet",
        operationType: "deploy-contract",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "200" }),
        checkTransactionStatus: async () => ({ status: "NOT_FOUND" }),
        buildAndSubmit: async ({ registerEnvelope }) => {
          buildsCase4 += 1;
          registerEnvelope({ signedXdr: "ambiguous-envelope-4", transactionHash: txHash1 });
          const err = new Error("RPC timeout");
          err.code = "RPC_TOTAL_TIMEOUT_EXCEEDED";
          err.transactionHash = txHash1;
          throw err;
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => err instanceof SequenceRecoveryError && err.code === "AMBIGUOUS_SUBMISSION_OUTCOME",
  );
  assert.equal(buildsCase4, 1);

  // Case 5: Timeout after submission, tx NOT_FOUND, AND sequence strictly advanced (concurrent tx displaced it) -> rebuild & succeed.
  let chainSeq = 200n;
  let buildsCase5 = 0;
  const displacedRecovered = await executeWithSequenceRecovery({
    operationName: "deploy:policy-wallet",
    operationType: "deploy-contract",
    sourceAccount: SYNTHETIC_DEPLOYER,
    loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: chainSeq.toString() }),
    checkTransactionStatus: async (hash) => {
      assert.equal(hash, txHash1);
      return { status: "NOT_FOUND" };
    },
    buildAndSubmit: async ({ attempt, accountState, registerEnvelope }) => {
      buildsCase5 += 1;
      if (attempt === 1) {
        registerEnvelope({ signedXdr: "ambiguous-envelope-5a", transactionHash: txHash1 });
        chainSeq = 201n; // Concurrent tx consumed sequence 201.
        const err = new Error("RPC timeout during send");
        err.code = "RPC_RETRY_EXHAUSTED";
        err.transactionHash = txHash1;
        throw err;
      }
      assert.equal(accountState.sequence, "201");
      registerEnvelope({ signedXdr: "fresh-envelope-5b", transactionHash: txHash2 });
      return { contractId: SYNTHETIC_CONTRACT_2, transactionHash: txHash2 };
    },
    recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
    log: () => {},
  });
  assert.equal(buildsCase5, 2);
  assert.equal(displacedRecovered.recovered, true);
  assert.equal(displacedRecovered.result.transactionHash, txHash2);

  // Case 6: Ambiguous timeout with NO transaction hash cannot prove non-inclusion even if sequence advanced -> fail closed.
  let noHashSeq = 200n;
  await assert.rejects(
    () =>
      executeWithSequenceRecovery({
        operationName: "deploy:policy-wallet",
        operationType: "deploy-contract",
        sourceAccount: SYNTHETIC_DEPLOYER,
        loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: noHashSeq.toString() }),
        checkTransactionStatus: async () => ({ status: "NOT_FOUND" }),
        buildAndSubmit: async () => {
          noHashSeq = 201n;
          const err = new Error("RPC timeout before hash logged");
          err.code = "RPC_RETRY_EXHAUSTED";
          throw err;
        },
        recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
        log: () => {},
      }),
    (err) => err instanceof SequenceRecoveryError && err.code === "AMBIGUOUS_SUBMISSION_OUTCOME",
  );
});

test("loadAccountSequenceState loads and validates Horizon account sequence", async () => {
  const loaded = await loadAccountSequenceState({
    accountId: SYNTHETIC_DEPLOYER,
    horizonUrl: "https://horizon-testnet.example.invalid",
    fetchImpl: async (url) => {
      assert.equal(url, `https://horizon-testnet.example.invalid/accounts/${SYNTHETIC_DEPLOYER}`);
      return {
        ok: true,
        status: 200,
        json: async () => ({
          id: SYNTHETIC_DEPLOYER,
          sequence: "9876543210",
          last_modified_ledger: 5000123,
        }),
      };
    },
  });
  assert.equal(loaded.sequence, "9876543210");
  assert.equal(loaded.sequenceBigInt, 9876543210n);
  assert.equal(loaded.lastModifiedLedger, 5000123);

  await assert.rejects(
    () => loadAccountSequenceState({ accountId: "not-a-g-address" }),
    (err) => err instanceof SequenceRecoveryError && err.code === "INVALID_ACCOUNT_ID",
  );

  await assert.rejects(
    () =>
      loadAccountSequenceState({
        accountId: SYNTHETIC_DEPLOYER,
        horizonUrl: "https://horizon-testnet.example.invalid",
        fetchImpl: async () => ({
          ok: true,
          status: 200,
          json: async () => ({ id: SYNTHETIC_DEPLOYER, sequence: "not-a-number" }),
        }),
      }),
    (err) => err instanceof SequenceRecoveryError && err.code === "INVALID_ACCOUNT_STATE",
  );
});

test("completed deployment and initialization steps are never repeated during sequence-conflict recovery", async () => {
  const dir = mkdtempSync(join(tmpdir(), "seq-recovery-deploy-"));
  try {
    const journalPath = join(dir, "testnet.deploy-journal.json");
    const manifestPath = join(dir, "testnet.json");
    const sourceCommit = "1".repeat(40);
    const wasm1 = "a".repeat(64);
    const wasm2 = "b".repeat(64);
    const iface1 = "c".repeat(64);
    const iface2 = "d".repeat(64);

    const uploadCalls = [];
    const deployCalls = [];
    const receipts = new Map();
    let chainSeq = 300n;
    let testTokenDeployAttempts = 0;

    const selected = [
      { name: "upto-session", alias: "upto-testnet", wasm: "target/upto.wasm" },
      { name: "test-token", alias: "token-testnet", wasm: "target/token.wasm" },
    ];

    const deployment = await runResumableDeployment({
      selected,
      resume: false,
      dryRun: false,
      network: "testnet",
      journalPath,
      manifestPath,
      sourceCommit,
      deployer: SYNTHETIC_DEPLOYER,
      readArtifactSha256: (c) => (c.name === "upto-session" ? wasm1 : wasm2),
      readInterfaceSha256: (c) => (c.name === "upto-session" ? iface1 : iface2),
      uploadContract: async (contract, { artifactSha256 }) => {
        uploadCalls.push(contract.name);
        const txHash = (contract.name === "upto-session" ? "2" : "3").repeat(64);
        return { wasmHash: artifactSha256, transactionHash: txHash, skipped: false };
      },
      deployContract: async (contract) => {
        const recovery = await executeWithSequenceRecovery({
          operationName: `deploy:${contract.name}`,
          operationType: "deploy-contract",
          sourceAccount: SYNTHETIC_DEPLOYER,
          loadAccountState: async () => ({
            accountId: SYNTHETIC_DEPLOYER,
            sequence: chainSeq.toString(),
          }),
          buildAndSubmit: async ({ attempt, registerEnvelope }) => {
            deployCalls.push(`${contract.name}#${attempt}`);
            if (contract.name === "test-token") {
              testTokenDeployAttempts += 1;
              if (testTokenDeployAttempts === 1) {
                chainSeq += 1n;
                const staleHash = "4".repeat(64);
                registerEnvelope({ signedXdr: "stale-deploy-token", transactionHash: staleHash });
                const err = new Error("tx_bad_seq");
                err.transactionHash = staleHash;
                throw err;
              }
            }
            const txHash = (contract.name === "upto-session" ? "5" : "6").repeat(64);
            registerEnvelope({ signedXdr: `fresh-deploy-${contract.name}-${attempt}`, transactionHash: txHash });
            return {
              contractId: contract.name === "upto-session" ? SYNTHETIC_CONTRACT_1 : SYNTHETIC_CONTRACT_2,
              transactionHash: txHash,
            };
          },
          recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
          log: () => {},
        });
        return recovery.result;
      },
      recordReceipt: async (hash) => {
        receipts.set(hash, syntheticReceipt(hash));
      },
      verifyReceipt: async (hash) => receipts.get(hash),
      verifyContractWasmHash: async (id) => (id === SYNTHETIC_CONTRACT_1 ? wasm1 : wasm2),
      readAssetMetadata: async () => ({ code: "LBT", decimals: 7, purpose: "Custom test-only token; not USDC" }),
      writeManifest: () => {},
      log: () => {},
    });

    // upto-session upload/deploy and test-token upload were each executed exactly once;
    // ONLY test-token deploy was rebuilt after tx_bad_seq.
    assert.deepEqual(uploadCalls, ["upto-session", "test-token"]);
    assert.deepEqual(deployCalls, ["upto-session#1", "test-token#1", "test-token#2"]);
    assert.equal(deployment.manifest.contracts["test-token"].deploy.transactionHash, "6".repeat(64));

    // Initialization idempotency + sequence conflict recovery:
    // test-token is already initialized in manifest -> must be skipped without invoking CLI.
    const existingInitHash = "7".repeat(64);
    receipts.set(existingInitHash, syntheticReceipt(existingInitHash));
    let tokenInvokeCalls = 0;
    const tokenInit = await initializeContractStep({
      name: "test-token",
      contractId: SYNTHETIC_CONTRACT_2,
      signer: SYNTHETIC_DEPLOYER,
      signerPublicKey: SYNTHETIC_DEPLOYER,
      args: ["initialize", "--admin", SYNTHETIC_DEPLOYER],
      contractEntry: {
        contractId: SYNTHETIC_CONTRACT_2,
        initialize: { transactionHash: existingInitHash },
      },
      invoke: () => {
        tokenInvokeCalls += 1;
        return { transactionHash: "9".repeat(64) };
      },
      loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: "305" }),
      verifyReceipt: async (hash) => receipts.get(hash),
      recordStepReceipt: async (hash) => receipts.set(hash, syntheticReceipt(hash)),
      recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
      log: () => {},
    });
    assert.equal(tokenInvokeCalls, 0);
    assert.equal(tokenInit.skipped, true);
    assert.equal(tokenInit.alreadyCompleted, true);
    assert.equal(tokenInit.entry.initialize.transactionHash, existingInitHash);

    // upto-session hits tx_bad_seq on attempt 1, reloads account state, rebuilds and succeeds on attempt 2.
    let uptoInvokeCalls = 0;
    let initSeq = 305n;
    const recoveredInitHash = "8".repeat(64);
    const uptoInit = await initializeContractStep({
      name: "upto-session",
      contractId: SYNTHETIC_CONTRACT_1,
      signer: SYNTHETIC_DEPLOYER,
      signerPublicKey: SYNTHETIC_DEPLOYER,
      args: ["initialize", "--admin", SYNTHETIC_DEPLOYER],
      contractEntry: { contractId: SYNTHETIC_CONTRACT_1 },
      invoke: () => {
        uptoInvokeCalls += 1;
        if (uptoInvokeCalls === 1) {
          initSeq += 1n;
          throw new Error("stellar contract invoke failed: tx_bad_seq");
        }
        return { transactionHash: recoveredInitHash };
      },
      loadAccountState: async () => ({ accountId: SYNTHETIC_DEPLOYER, sequence: initSeq.toString() }),
      verifyReceipt: async (hash) => receipts.get(hash),
      recordStepReceipt: async (hash) => receipts.set(hash, syntheticReceipt(hash)),
      recoveryPolicy: { maxAttempts: 3, initialDelayMs: 0, maxDelayMs: 0 },
      log: () => {},
    });
    assert.equal(uptoInvokeCalls, 2);
    assert.equal(uptoInit.recovered, true);
    assert.equal(uptoInit.attempts, 2);
    assert.equal(uptoInit.entry.initialize.transactionHash, recoveredInitHash);
    assert.ok(receipts.has(recoveredInitHash));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("runStellarTransaction surfaces redacted sequence-conflict metadata and signed tx hash on failure", () => {
  const signedHash = "f".repeat(64);
  assert.throws(
    () =>
      runStellarTransaction(
        ["contract", "upload", "--network", "testnet", "--source-account", "S-SYNTHETIC-SECRET-ALIAS"],
        {
          execute: () => ({
            status: 1,
            stdout: "",
            stderr: `Signing transaction: ${signedHash}\nerror: tx_bad_seq for S-SYNTHETIC-SECRET-ALIAS`,
          }),
        },
      ),
    (err) => {
      assert.equal(err.transactionHash, signedHash);
      assert.equal(err.sequenceConflict?.isSequenceConflict, true);
      assert.equal(err.sequenceConflict?.kind, "bad_sequence");
      assert.ok(!err.message.includes("S-SYNTHETIC-SECRET-ALIAS"));
      assert.ok(!err.stderr.includes("S-SYNTHETIC-SECRET-ALIAS"));
      return true;
    },
  );
});
