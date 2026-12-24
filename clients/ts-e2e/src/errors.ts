// Contract error helpers. Self-contained so the frontend and backend can copy
// this file as is: it has no imports and accepts any generated client's
// `AssembledTransaction`, whichever @stellar/stellar-sdk copy built it.

/** The part of an `AssembledTransaction` these helpers read. */
export interface SimulatedTx {
  simulation?: object;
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
  AddressBlocked: 22,
  CannotBlockAdmin: 23,
  InvalidPortfolioFlag: 24,
  SubmissionNotFound: 25,
  SubmissionQueueFull: 26,
  InvalidLeaseConfig: 27,
  InvalidRenewal: 28,
  LeasesDisabled: 29,
  InvalidPriceTiers: 30,
  InvalidFee: 31,
  FolderExpired: 32,
  AdminChangeQueueFull: 33,
  AdminChangeNotFound: 34,
  AdminChangeNotReady: 35,
  FolderRevoked: 36,
  AdminQuorumTooLow: 37,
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
