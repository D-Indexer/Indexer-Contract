// Contract error helpers. Self-contained so the frontend and backend can copy
// this file as is: it has no imports and accepts any generated client's
// `AssembledTransaction`, whichever @stellar/stellar-sdk copy built it.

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
  UpdateTooSoon: 20,
  InvalidUpdateInterval: 21,
  InvalidBatchSize: 22,
  AdminChangeNotFound: 23,
  AdminChangeNotReady: 24,
  CommitmentNotFound: 25,
  NotGuardian: 26,
  AddressBlocked: 27,
  CannotBlockAdmin: 28,
  InvalidLeaseConfig: 29,
  LeasesDisabled: 30,
  AdminChangeQueueFull: 31,
  AdminQuorumTooLow: 23,
  AlreadyApproved: 24,
  CidBadPrefix: 39,
  CommitmentMismatch: 26,
  CommitmentNotFound: 27,
  FolderNameBadChars: 42,
  FolderNameBadHyphen: 43,
  FolderNameTooLong: 44,
  FolderNameTooShort: 45,
  FolderRevoked: 32,
  InvalidConfig: 33,
  InvalidGuardians: 34,
  InvalidPrice: 35,
  InvalidReasonCode: 36,
  InvalidRecordKey: 37,
  InvalidRecordValue: 38,
  InvalidRoyaltyShare: 39,
  NotGuardian: 40,
  PortfolioLimitReached: 41,
  RecordLimitReached: 42,
  RecordNotFound: 43,
  RecoveryInProgress: 44,
  RecoveryNotFound: 45,
  RecoveryNotReady: 46,
  RevealTooEarly: 47,
  TokenNotFound: 48,
  TreasuryNotSet: 49,
  OracleNotConfigured: 50,
  OraclePriceStale: 51,
  OraclePriceDeviation: 52,
  OraclePriceInvalid: 53,
  OracleDecimalMismatch: 54,
  TokenNotAllowed: 55,
  SlippageExceeded: 56,
  ReferralDisabled: 57,
  SelfReferral: 58,
  ReferrerInactive: 59,
  ReferralCapExceeded: 60,
  InvalidReferralBps: 61,
  InvalidMerkleProof: 62,
  ProofTooLong: 63,
  InvalidVisibility: 64,
  GrantNotFound: 65,
  GrantLimitReached: 66,
  WrappedKeyTooLarge: 67,
} as const;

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
