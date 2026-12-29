import { createHash } from "node:crypto";
import { Address } from "@stellar/stellar-sdk";

/**
 * Computes the commitment expected by `commit_claim`:
 * `sha256(folder_name_bytes || salt_bytes || owner_xdr)`.
 *
 * `owner_xdr` is the XDR encoding of the `ScVal::Address` for the owner, which
 * is what `Address::to_xdr` produces on the contract side.
 */
export function claimCommitment(
  folderName: string,
  salt: Uint8Array,
  owner: string,
): Buffer {
  if (salt.length !== 32) {
    throw new Error(`salt must be 32 bytes, got ${salt.length}`);
  }
  const ownerScValXdr = Address.fromString(owner).toScVal().toXDR();
  return createHash("sha256")
    .update(Buffer.from(folderName, "utf8"))
    .update(Buffer.from(salt))
    .update(Buffer.from(ownerScValXdr))
    .digest();
}

export function randomSalt(): Buffer {
  return createHash("sha256")
    .update(`${Date.now()}-${Math.random()}-${process.pid}`)
    .digest();
}
