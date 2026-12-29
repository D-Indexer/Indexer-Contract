// Contract error helpers. Self-contained so the frontend and backend can copy
// this file as is: it has no imports and accepts any generated client's
// `AssembledTransaction`, whichever @stellar/stellar-sdk copy built it.
//
// `ERROR_NAMES` is kept in lockstep with the committed `errors.json` (which is
// generated from `src/errors.rs`). `test/errors.test.ts` asserts exact parity,
// and `scripts/errors_json.py --check` fails CI if the numeric map drifts.

/** The part of an `AssembledTransaction` these helpers read. */
export interface SimulatedTx {
  simulation?: object;
}

/** The part of a `simulateTransaction` response these helpers read. */
export interface RestorePreamble {
  /** Base64 XDR of the transaction that restores the archived entries. */
  transactionData: string;
  /** Minimum resource fee (in stroops) required to submit the restore. */
  minResourceFee?: string | number | bigint;
}

/** The part of a `simulateTransaction` response these helpers read. */
export interface SimulationWithRestore {
  restorePreamble?: RestorePreamble | null;
  error?: unknown;
}

/** Details passed to the confirmation callback before a restore is submitted. */
export interface RestoreConfirmation {
  /** Minimum resource fee for the restore transaction, in stroops. */
  minResourceFee: bigint;
  /** Base64 XDR of the restore transaction (for display or inspection). */
  transactionData: string;
}

/**
 * Opt-in restore-and-retry configuration. When `confirm` resolves to `false`
 * (or throws), the restore is aborted and the original error is rethrown.
 */
export interface RestoreOptions {
  /** Ask the user (or UI) to confirm the restore and show the fee. */
  confirm: (details: RestoreConfirmation) => boolean | Promise<boolean>;
  /**
   * Submits the restore transaction built from `transactionData` and returns
   * its hash (or any value). Defaults to `submitRestore` from the caller.
   */
  submit?: (transactionData: string) => Promise<unknown>;
  /** Maximum number of restore-and-retry attempts. Defaults to 1. */
  maxAttempts?: number;
}

/** Thrown when the user declines a restore, or the restore cannot be built. */
export class RestoreDeclinedError extends Error {
  constructor(message = "restore declined by user") {
    super(message);
    this.name = "RestoreDeclinedError";
  }
}

/** Extracts the restore preamble from a simulation response, if present. */
export function restorePreambleOf(
  tx: SimulatedTx | SimulationWithRestore,
): RestorePreamble | undefined {
  const sim = (tx as { simulation?: SimulationWithRestore } | undefined)
    ?.simulation as SimulationWithRestore | undefined;
  const preamble = sim?.restorePreamble ?? (tx as SimulationWithRestore).restorePreamble;
  if (!preamble || typeof preamble.transactionData !== "string") return undefined;
  return preamble;
}

function toBigIntFee(fee: string | number | bigint | undefined): bigint {
  if (fee === undefined || fee === null) return 0n;
  try {
    return BigInt(fee);
  } catch {
    return 0n;
  }
}

/**
 * Runs `call` and, if the simulation reports a `restorePreamble`, asks the
 * caller to confirm the restore, submits the restore transaction, and retries
 * the original call. Opt-in: without `options` this simply awaits `call`.
 *
 * The `call` factory is invoked again on retry so a fresh transaction is
 * assembled (the previous one is invalidated by the restore).
 */
export async function withRestore<T extends SimulatedTx>(
  call: () => Promise<T>,
  options?: RestoreOptions,
): Promise<T> {
  const maxAttempts = options?.maxAttempts ?? 1;
  let attempt = 0;
  for (;;) {
    const tx = await call();
    if (!options) return tx;
    const preamble = restorePreambleOf(tx);
    if (!preamble) return tx;
    if (attempt >= maxAttempts) {
      throw new Error(
        `archived entries still require restore after ${maxAttempts} attempt(s)`,
      );
    }
    attempt += 1;
    const details: RestoreConfirmation = {
      minResourceFee: toBigIntFee(preamble.minResourceFee),
      transactionData: preamble.transactionData,
    };
    const confirmed = await options.confirm(details);
    if (!confirmed) throw new RestoreDeclinedError();
    if (!options.submit) {
      throw new Error("restorePreamble present but no submit callback provided");
    }
    await options.submit(preamble.transactionData);
  }
}

/** Numeric `ContractError` codes (src/errors.rs). Codes are never renumbered. */
export const ErrorCode = {
  AlreadyInitialized: 1,
  NotInitialized: 2,
  FolderNameTaken: 3,
  FolderNotFound: 4,
  PortfolioNotFound: 5,
  TemplateNotFound: 6,
  Unauthorized: 7,
  InvalidCID: 8,
  InvalidFolderName: 9,
  AdminAlreadyExists: 10,
  AdminNotFound: 11,
  CannotRemoveLastAdmin: 12,
  PortfolioAlreadyMinted: 13,
  InvalidMetadataURI: 14,
  TemplateAlreadyExists: 15,
  FolderAlreadyClaimed: 16,
  InvalidTemplateID: 17,
  TemplateLimitReached: 18,
  TooManyAdmins: 19,
  InvalidAmount: 20,
  InsufficientBalance: 21,
  AdminChangeNotFound: 22,
  AdminChangeNotReady: 23,
  InvalidPortfolioFlag: 24,
  SubmissionNotFound: 25,
  SubmissionQueueFull: 26,
  InvalidRenewal: 27,
  InvalidPriceTiers: 28,
  InvalidFee: 30,
  FolderExpired: 31,
  AdminChangeQueueFull: 32,
  AddressBlocked: 34,
  CannotBlockAdmin: 35,
  InvalidLeaseConfig: 36,
  LeasesDisabled: 37,
  FolderRevoked: 29,
  AdminQuorumTooLow: 33,
  AlreadyApproved: 38,
  CidBadPrefix: 39,
  CommitmentMismatch: 40,
  CommitmentNotFound: 41,
  FolderNameBadChars: 42,
  FolderNameBadHyphen: 43,
  FolderNameTooLong: 44,
  FolderNameTooShort: 45,
  InvalidBatchSize: 46,
  InvalidConfig: 47,
  InvalidGuardians: 48,
  InvalidPrice: 49,
  InvalidReasonCode: 50,
  InvalidRecordKey: 51,
  InvalidRecordValue: 52,
  InvalidRoyaltyShare: 53,
  NotGuardian: 54,
  PortfolioLimitReached: 55,
  RecordLimitReached: 56,
  RecordNotFound: 57,
  RecoveryInProgress: 58,
  RecoveryNotFound: 59,
  RecoveryNotReady: 60,
  RevealTooEarly: 61,
  TokenNotFound: 62,
  TreasuryNotSet: 63,
  RevealWindowClosed: 64,
  TimelockRequired: 65,
  DailyWithdrawLimitExceeded: 66,
  RecoveryNotCancellable: 67,
  RecoveryCooldownActive: 68,
  InvalidTtl: 69,
  OracleNotConfigured: 70,
  OraclePriceStale: 71,
  OraclePriceDeviation: 72,
  OraclePriceInvalid: 73,
  TokenNotAllowed: 74,
  SlippageExceeded: 75,
  ReferralDisabled: 76,
  SelfReferral: 77,
  ReferrerInactive: 78,
  ReferralCapExceeded: 79,
  InvalidReferralConfig: 80,
  InvalidMerkleProof: 81,
  MerkleProofTooLong: 82,
  PortfolioRootNotSet: 83,
  InvalidVisibility: 84,
  GrantNotFound: 85,
  GrantLimitReached: 86,
  GrantExpired: 87,
  WrappedKeyTooLong: 88,
  InvalidDomain: 89,
  BatchTooLarge: 90,
  BatchItemInvalid: 91,
  ConnectionLimitReached: 92,
  ConnectionRequestNotFound: 93,
  ConnectionRequestExpired: 94,
  NotConnected: 95,
  FeaturePaused: 96,
  SchemaVersionMismatch: 97,
  InvalidTemplateMeta: 98,
  AdminQuorumNotReached: 99,
  ImportNotActive: 100,
  ImportAlreadyFinished: 101,
  ImportRootMismatch: 102,
  InvalidSignature: 103,
  SignatureExpired: 104,
  NonceAlreadyUsed: 105,
  InvalidSignedBatch: 106,
  ClaimLimitExceeded: 107,
} as const;

/** ContractError variant name for a numeric code, if known. */
export function errorName(code: number): ErrorName | undefined {
  return (ERROR_NAMES as Record<number, ErrorName | undefined>)[code];
}

/** Human-readable `errors.json` user message for a numeric code, if known. */
export function errorMessage(code: number, errorsJson: ReadonlyArray<{ code: number; user_message: string }>): string | undefined {
  return errorsJson.find((e) => e.code === code)?.user_message;
}

const CONTRACT_ERROR = /Error\(Contract, #(\d+)\)/;

/** Extracts the contract error code from an error message, if any. */
export function parseContractErrorCode(message: string): number | undefined {
  const match = CONTRACT_ERROR.exec(message);
  return match ? Number(match[1]) : undefined;
}

/**
 * Returns the contract error code of a simulated (not yet sent) transaction,
 * or undefined if the simulation succeeded.
 */
export function simulationErrorCode(tx: SimulatedTx): number | undefined {
  const error = (tx.simulation as { error?: unknown } | undefined)?.error;
  return typeof error === "string" ? parseContractErrorCode(error) : undefined;
}

/**
 * Awaits a contract call and returns its contract error code. Handles both a
 * failed simulation and a thrown error (e.g. a failed submission). Throws if
 * the call succeeded.
 */
export async function contractErrorCode(
  call: Promise<SimulatedTx>,
): Promise<number> {
  let tx: SimulatedTx;
  try {
    tx = await call;
  } catch (err) {
    const code = parseContractErrorCode(String((err as Error)?.message ?? err));
    if (code === undefined) throw err;
    return code;
  }
  const code = simulationErrorCode(tx);
  if (code === undefined) {
    throw new Error("expected a contract error, but the simulation succeeded");
  }
  return code;
}

/**
 * Like `contractErrorCode`, but transparently restores archived entries first
 * when `options` is supplied and the simulation returns a `restorePreamble`.
 */
export async function contractErrorCodeWithRestore(
  call: () => Promise<SimulatedTx>,
  options?: RestoreOptions,
): Promise<number> {
  if (!options) return contractErrorCode(call());
  let tx: SimulatedTx | undefined;
  try {
    tx = await withRestore(call, options);
  } catch (err) {
    const code = parseContractErrorCode(String((err as Error)?.message ?? err));
    if (code === undefined) throw err;
    return code;
  }
  const code = simulationErrorCode(tx);
  if (code === undefined) {
    throw new Error("expected a contract error, but the simulation succeeded");
  }
  return code;
}
