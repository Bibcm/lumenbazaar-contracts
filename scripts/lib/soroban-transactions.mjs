// Submits Soroban transactions without letting `stellar contract invoke` decide whether to send.
// A transaction is built unsimulated (`--build-only`), given the resource footprint of a simulation,
// signed with a local identity, and sent. Used where the CLI would otherwise refuse to submit:
// rejected calls that must be recorded on ledger, and WASM uploads the CLI skips as already installed.
import { execFileSync, spawnSync } from "node:child_process";

import { fetchReceipt, rpcCall, verifyTestnetNetwork, writeReceipt } from "./network-receipts.mjs";
import { sanitizeSimulationEvidence, writeSimulationEvidence } from "./simulation-evidence.mjs";
import {
  DEFAULT_RPC_RETRY_POLICY,
  SequenceRecoveryError,
  classifyRpcError,
  classifySequenceConflict,
  executeWithSequenceRecovery,
  loadAccountSequenceState,
  publicKey,
  repoRoot,
  sanitizeCliOutput,
  submitTransactionWithRetry,
  verifyNetworkPassphraseSync,
} from "./stellar-cli.mjs";

export async function simulate(xdr) {
  return rpcCall("simulateTransaction", { transaction: xdr });
}

// Authorization entries are attached only when the caller is expected to authorize.
export function assembleTransaction(xdr, simulation, { includeAuth = false, redact = [] } = {}) {
  if (simulation.error || !simulation.transactionData) {
    throw new Error(`Cannot assemble a transaction from a failed simulation: ${sanitizeCliOutput(simulation.error, redact)}`);
  }
  // Envelopes are passed on stdin: a WASM upload exceeds the Windows command-line length limit.
  const transaction = JSON.parse(stellar(["tx", "decode", "--output", "json"], xdr, redact));
  transaction.tx.tx.ext = { v1: decodeXdr("SorobanTransactionData", simulation.transactionData, redact) };
  transaction.tx.tx.fee = 100 + Math.ceil(Number(simulation.minResourceFee) * 1.5);
  const operation = transaction.tx.tx.operations[0].body.invoke_host_function;
  operation.auth = includeAuth
    ? (simulation.results?.[0]?.auth ?? []).map((entry) => decodeXdr("SorobanAuthorizationEntry", entry, redact))
    : [];
  return stellar(["tx", "encode", "--input", "json"], JSON.stringify(transaction), redact);
}

export function signTransaction(
  xdr,
  identity,
  { network = "testnet", expectedPassphrase, actualPassphrase, resolveNetwork } = {},
) {
  if (
    expectedPassphrase !== undefined ||
    actualPassphrase !== undefined ||
    typeof resolveNetwork === "function"
  ) {
    verifyNetworkPassphraseSync({
      network,
      expectedPassphrase,
      actualPassphrase,
      resolveNetwork,
    });
  }
  return stellar(["tx", "sign", "--sign-with-key", identity, "--network", network], xdr, [identity]);
}

// Sends a signed envelope and returns its network receipt. The signed envelope is never written to
// disk or logs; only the receipt's public fields are kept.
export async function submitSigned(
  signed,
  { redact = [], network = "testnet", retryPolicy, registerEnvelope } = {},
) {
  const computeHash = (envelope) => stellar(["tx", "hash", "--network", network], envelope, redact);
  const transactionHash = computeHash(signed);
  if (typeof registerEnvelope === "function") {
    registerEnvelope({ signedXdr: signed, transactionHash });
  }
  let lastStderr = "";
  let sentStatus = 0;

  await submitTransactionWithRetry({
    signedXdr: signed,
    expectedTransactionHash: transactionHash,
    computeTransactionHash: computeHash,
    retryPolicy,
    checkTransactionStatus: async (hash, { timeoutMs }) => {
      try {
        return await rpcCall("getTransaction", { hash }, { timeoutMs });
      } catch {
        return { status: "NOT_FOUND" };
      }
    },
    sendTransaction: async ({ signedXdr, timeoutMs }) => {
      const sent = spawnSync("stellar", ["tx", "send", "--network", network], {
        cwd: repoRoot,
        encoding: "utf8",
        input: signedXdr,
        timeout: timeoutMs ?? DEFAULT_RPC_RETRY_POLICY.attemptTimeoutMs,
      });
      sentStatus = sent.status ?? 1;
      lastStderr = sent.stderr ?? sent.error?.message ?? "";
      if (sent.error || sentStatus !== 0) {
        const sanitized = sanitizeCliOutput(lastStderr, redact);
        const err = new Error(sanitized);
        err.stderr = sanitized;
        err.code = sent.error?.code;
        err.transactionHash = transactionHash;
        const seqConflict = classifySequenceConflict(err);
        if (seqConflict.isSequenceConflict) {
          throw new SequenceRecoveryError(
            seqConflict.kind === "stale_account" ? "STALE_ACCOUNT_STATE" : "TX_BAD_SEQ",
            `Transaction ${transactionHash} rejected due to ${seqConflict.reason}: ${sanitized}`,
            {
              transactionHash,
              stderr: sanitized,
              conflictKind: seqConflict.kind,
              cause: err,
            },
          );
        }
        // Only retry if the send failure is explicitly classified as transient RPC/transport.
        // On-ledger or contract failures are terminal and proceed to receipt fetching.
        if (classifyRpcError(err).retryable) {
          throw err;
        }
      }
      return { transactionHash, status: sentStatus };
    },
  });

  // A transaction that fails on ledger can make `tx send` exit non-zero; the receipt is authoritative.
  let receipt;
  try {
    receipt = await fetchReceipt(transactionHash, { timeoutMs: sentStatus === 0 ? 120_000 : 30_000 });
  } catch (error) {
    // Preserve timeout/expiry evidence. A CLI exit code cannot establish finality.
    error.transactionHash = error.transactionHash ?? transactionHash;
    error.message = `${sanitizeCliOutput(error.message, redact)}; CLI context: ${sanitizeCliOutput(lastStderr, redact)}`;
    throw error;
  }
  writeReceipt(receipt);
  return receipt;
}

export async function buildSimulateAndSubmit(
  buildArgs,
  identity,
  { includeAuth = true, contract, operation, evidenceDir } = {},
) {
  await verifyTestnetNetwork();
  const xdr = stellar(buildArgs, undefined, [identity]);
  const simulation = await simulate(xdr);
  const signed = signTransaction(assembleTransaction(xdr, simulation, { includeAuth, redact: [identity] }), identity);
  const receipt = await submitSigned(signed, { redact: [identity] });
  if (contract && operation && evidenceDir) {
    const sanitized = sanitizeSimulationEvidence({
      contract,
      operation,
      network: "testnet",
      requestXdr: xdr,
      simulation,
      transactionHash: receipt?.transactionHash ?? null,
      extraSecrets: [identity],
    });
    const written = writeSimulationEvidence(evidenceDir, sanitized);
    return { ...receipt, simulationEvidence: written };
  }
  return receipt;
}

export function decodeXdr(type, value, redact = []) {
  return JSON.parse(
    stellar(["xdr", "decode", "--type", type, "--input", "single-base64", "--output", "json", value], undefined, redact),
  );
}

export function stellar(args, input, redact = []) {
  try {
    return execFileSync("stellar", args, {
      cwd: repoRoot,
      encoding: "utf8",
      input,
      stdio: [input === undefined ? "ignore" : "pipe", "pipe", "pipe"],
    }).trim();
  } catch (error) {
    throw new Error(`stellar ${args[0]} ${args[1]} failed: ${sanitizeCliOutput(String(error.stderr ?? ""), redact)}`);
  }
}
