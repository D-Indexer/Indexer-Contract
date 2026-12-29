import { describe, expect, it } from "vitest";
import { clientFor, fundedAccount, waitForLedgers } from "../src/env";
import { claimCommitment, randomSalt } from "../src/commitment";
import { contractErrorCode, ErrorCode } from "../src/errors";
import { SHORT_DELAYS } from "../src/timing";

describe("commit-reveal claim flow", () => {
  it("TS-computed commitment matches the contract and reveals the name", async () => {
    const owner = await fundedAccount();
    const client = clientFor(owner);
    const folder = `cmt${Date.now().toString(36)}.folder`;
    const salt = randomSalt();
    const expected = claimCommitment(folder, salt, owner.publicKey());

    // The contract view must agree byte-for-byte with the local computation.
    const contractCommitment = (
      await client.claim_commitment({
        owner: owner.publicKey(),
        folder_name: folder,
        salt,
      })
    ).result;
    const rawCommitment: unknown = contractCommitment;
    const contractHex =
      typeof rawCommitment === "string"
        ? rawCommitment.replace(/^0x/, "")
        : Buffer.from(rawCommitment as Uint8Array).toString("hex");
    expect(contractHex).toBe(expected.toString("hex"));

    await (
      await client.commit_claim({
        owner: owner.publicKey(),
        commitment: expected,
      })
    ).signAndSend();

    // A reveal in the same ledger (or before the delay) is rejected.
    const wrongSalt = randomSalt();
    const firstCode = await contractErrorCode(
      client.reveal_claim({
        owner: owner.publicKey(),
        folder_name: folder,
        salt: wrongSalt,
      }),
    );
    expect([ErrorCode.RevealTooEarly, ErrorCode.CommitmentMismatch]).toContain(
      firstCode,
    );

    await waitForLedgers(SHORT_DELAYS.minRevealDelayLedgers + 1);

    // After the delay a wrong preimage is still rejected with a typed error.
    expect(
      await contractErrorCode(
        client.reveal_claim({
          owner: owner.publicKey(),
          folder_name: folder,
          salt: wrongSalt,
        }),
      ),
    ).toBe(ErrorCode.CommitmentMismatch);

    await (
      await client.reveal_claim({
        owner: owner.publicKey(),
        folder_name: folder,
        salt,
      })
    ).signAndSend();

    const holder = (await client.get_folder({ folder_name: folder })).result;
    expect(holder.unwrap()).toBe(owner.publicKey());
    const identity = (
      await client.get_identity({ owner: owner.publicKey() })
    ).result;
    expect(identity.unwrap()).toBe(folder);
  });

  it("revealing without a commitment returns CommitmentNotFound", async () => {
    const owner = await fundedAccount();
    const client = clientFor(owner);
    expect(
      await contractErrorCode(
        client.reveal_claim({
          owner: owner.publicKey(),
          folder_name: `none${Date.now().toString(36)}.folder`,
          salt: randomSalt(),
        }),
      ),
    ).toBe(ErrorCode.CommitmentNotFound);
  });
});
