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

/** Numeric code -> ContractError variant name, mirroring `errors.json`. */
export const ERROR_NAMES = {
  1: "AlreadyInitialized",
  2: "NotInitialized",
  3: "FolderNameTaken",
  4: "FolderNotFound",
  5: "PortfolioNotFound",
  6: "TemplateNotFound",
  7: "Unauthorized",
  8: "InvalidCID",
  9: "InvalidFolderName",
  10: "AdminAlreadyExists",
  11: "AdminNotFound",
  12: "CannotRemoveLastAdmin",
  13: "PortfolioAlreadyMinted",
  14: "InvalidMetadataURI",
  15: "TemplateAlreadyExists",
  16: "FolderAlreadyClaimed",
  17: "InvalidTemplateID",
  18: "TemplateLimitReached",
  19: "TooManyAdmins",
  20: "InvalidAmount",
  21: "InsufficientBalance",
  22: "AdminChangeNotFound",
  23: "AdminChangeNotReady",
  24: "AdminChangeQueueFull",
  25: "FolderExpired",
  26: "InvalidPriceTiers",
  27: "InvalidRenewal",
  28: "LeasesDisabled",
  29: "CommitmentNotFound",
  30: "CommitmentMismatch",
  31: "RevealTooEarly",
  32: "InvalidGuardians",
  33: "NotGuardian",
  34: "RecoveryInProgress",
  35: "RecoveryNotFound",
  36: "RecoveryNotReady",
  37: "AlreadyApproved",
  38: "AddressBlocked",
  39: "CannotBlockAdmin",
  40: "InvalidLeaseConfig",
  41: "AdminQuorumTooLow",
  42: "CidBadPrefix",
  43: "FolderNameBadChars",
  44: "FolderNameBadHyphen",
  45: "FolderNameTooLong",
  46: "FolderNameTooShort",
  47: "FolderRevoked",
  48: "InvalidBatchSize",
  49: "InvalidConfig",
  50: "InvalidPrice",
  51: "InvalidReasonCode",
  52: "InvalidRecordKey",
  53: "InvalidRecordValue",
  54: "InvalidRoyaltyShare",
  55: "PortfolioLimitReached",
  56: "RecordLimitReached",
  57: "RecordNotFound",
  58: "RevealWindowClosed",
  59: "TokenNotFound",
  60: "TreasuryNotSet",
} as const;

export type ErrorName = (typeof ERROR_NAMES)[keyof typeof ERROR_NAMES];

/** Variant name -> numeric `ContractError` code, mirroring `errors.json`. */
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
  AdminChangeQueueFull: 24,
  FolderExpired: 25,
  InvalidPriceTiers: 26,
  InvalidRenewal: 27,
  LeasesDisabled: 28,
  CommitmentNotFound: 29,
  CommitmentMismatch: 30,
  RevealTooEarly: 31,
  InvalidGuardians: 32,
  NotGuardian: 33,
  RecoveryInProgress: 34,
  RecoveryNotFound: 35,
  RecoveryNotReady: 36,
  AlreadyApproved: 37,
  AddressBlocked: 38,
  CannotBlockAdmin: 39,
  InvalidLeaseConfig: 40,
  AdminQuorumTooLow: 41,
  CidBadPrefix: 42,
  FolderNameBadChars: 43,
  FolderNameBadHyphen: 44,
  FolderNameTooLong: 45,
  FolderNameTooShort: 46,
  FolderRevoked: 47,
  InvalidBatchSize: 48,
  InvalidConfig: 49,
  InvalidPrice: 50,
  InvalidReasonCode: 51,
  InvalidRecordKey: 52,
  InvalidRecordValue: 53,
  InvalidRoyaltyShare: 54,
  PortfolioLimitReached: 55,
  RecordLimitReached: 56,
  RecordNotFound: 57,
  RevealWindowClosed: 58,
  TokenNotFound: 59,
  TreasuryNotSet: 60,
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
