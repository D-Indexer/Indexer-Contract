import { describe, expect, it } from "vitest";
import type { Client } from "bindings";
import {
  clientFor,
  fundedAccount,
  waitForLedgers,
} from "../src/env";
import { contractErrorCode, ErrorCode } from "../src/errors";
import { SHORT_DELAYS } from "../src/timing";

/** Moves a recovered Folder, portfolio and identity to `new_owner`. */
describe("guardian recovery flow", () => {
  let ownerClient: Client;
  let guardian1Client: Client;
  let guardian2Client: Client;
  let newOwnerClient: Client;
  let folder: string;

  it("initiate -> approve -> wait -> execute rekeys the Folder", async () => {
    const owner = await fundedAccount();
    const guardian1 = await fundedAccount();
    const guardian2 = await fundedAccount();
    const newOwner = await fundedAccount();
    ownerClient = clientFor(owner);
    guardian1Client = clientFor(guardian1);
    guardian2Client = clientFor(guardian2);
    newOwnerClient = clientFor(newOwner);
    folder = `rec${Date.now().toString(36)}.folder`;

    await (
      await ownerClient.claim_folder({
        owner: owner.publicKey(),
        folder_name: folder,
      })
    ).signAndSend();

    await (
      await ownerClient.set_guardians({
        owner: owner.publicKey(),
        guardians: [guardian1.publicKey(), guardian2.publicKey()],
        threshold: 2,
      })
    ).signAndSend();

    const initiated = await (
      await guardian1Client.initiate_recovery({
        guardian: guardian1.publicKey(),
        owner: owner.publicKey(),
        new_owner: newOwner.publicKey(),
      })
    ).signAndSend();
    const requestId = Number(initiated.result);

    await (
      await guardian2Client.approve_recovery({
        guardian: guardian2.publicKey(),
        request_id: requestId,
      })
    ).signAndSend();

    // Before the recovery delay has elapsed the execution is a typed error.
    expect(
      await contractErrorCode(
        guardian1Client.execute_recovery({ request_id: requestId }),
      ),
    ).toBe(ErrorCode.RecoveryNotReady);

    await waitForLedgers(SHORT_DELAYS.recoveryDelayLedgers);
    await (
      await guardian1Client.execute_recovery({ request_id: requestId })
    ).signAndSend();

    const holder = (await newOwnerClient.get_folder({ folder_name: folder }))
      .result;
    expect(holder.unwrap()).toBe(newOwner.publicKey());
    const identity = (await newOwnerClient.get_identity({ owner: newOwner.publicKey() }))
      .result;
    expect(identity.unwrap()).toBe(folder);
  });

  it("rejects non-guardian initiation with NotGuardian", async () => {
    const owner = await fundedAccount();
    const guardian = await fundedAccount();
    const outsider = await fundedAccount();
    const newOwner = await fundedAccount();
    const ownerClient = clientFor(owner);
    const name = `ng${Date.now().toString(36)}.folder`;

    await (
      await ownerClient.claim_folder({ owner: owner.publicKey(), folder_name: name })
    ).signAndSend();
    await (
      await ownerClient.set_guardians({
        owner: owner.publicKey(),
        guardians: [guardian.publicKey()],
        threshold: 1,
      })
    ).signAndSend();

    expect(
      await contractErrorCode(
        clientFor(outsider).initiate_recovery({
          guardian: outsider.publicKey(),
          owner: owner.publicKey(),
          new_owner: newOwner.publicKey(),
        }),
      ),
    ).toBe(ErrorCode.NotGuardian);
  });
});
