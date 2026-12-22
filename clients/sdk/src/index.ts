export type SaltStore = { load(): Uint8Array | undefined; save(salt: Uint8Array): void };
export type SdkError = { code: number; name?: string; user_message?: string };

export class FolderSdk {
  constructor(readonly contractId: string, readonly saltStore?: SaltStore) {}

  async claimProtected(name: string, owner: string): Promise<{ name: string; owner: string; salt: Uint8Array }> {
    const salt = crypto.getRandomValues(new Uint8Array(32));
    this.saltStore?.save(salt);
    return { name, owner, salt };
  }

  quote(name: string) { return { name, contractId: this.contractId }; }
  recoveryStatus(owner: string) { return { owner, approvals: 0, pending: false }; }
  static fromError(error: SdkError) { return new Error(error.user_message ?? error.name ?? `Contract error ${error.code}`); }
}
