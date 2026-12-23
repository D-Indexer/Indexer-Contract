import { describe, expect, it, beforeAll } from "vitest";
import {
  Keypair,
  TransactionBuilder,
  authorizeInvocation,
  scValToNative,
  xdr,
} from "@stellar/stellar-sdk";
import type { Client } from "bindings";
import {
  clientFor,
  deployment,
  fundedAccount,
  server,
  waitForLedger,
} from "../src/env";
import { contractErrorCode, ErrorCode } from "../src/errors";
import { withRestore } from "../src/restore";

const CID_1 = "bafkreicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
const CID_2 = "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce";
const TEMPLATE_ID = deployment.templates[0]?.template_id ?? 1;

let user: Keypair;
let client: Client;
let folder: string;
let startLedger: number;

beforeAll(async () => {
  user = await fundedAccount();
  client = clientFor(user);
  folder = `e2e${Date.now().toString(36)}.folder`;
  startLedger = (await server.getLatestLedger()).sequence;
});

describe("full flow", () => {
  it("claims a folder", async () => {
    const tx = await client.claim_folder({
      owner: user.publicKey(),
      folder_name: folder,
    });
    const { result } = await tx.signAndSend();
    expect(result.isOk()).toBe(true);

    const owner = (await client.get_folder({ folder_name: folder })).result;
    expect(owner.unwrap()).toBe(user.publicKey());
    const identity = (await client.get_identity({ owner: user.publicKey() }))
      .result;
    expect(identity.unwrap()).toBe(folder);
  });

  it("mints a portfolio", async () => {
    const tx = await client.mint_portfolio({
      owner: user.publicKey(),
      template_id: TEMPLATE_ID,
      ipfs_cid: CID_1,
    });
    await tx.signAndSend();

    const nft = (await client.get_portfolio({ owner: user.publicKey() }))
      .result.unwrap();
    expect(nft.owner).toBe(user.publicKey());
    expect(nft.template_id).toBe(TEMPLATE_ID);
    expect(nft.ipfs_cid).toBe(CID_1);
    expect(typeof nft.minted_at).toBe("bigint");
  });

  it("updates the portfolio once the rate-limit interval has passed", async () => {
    const interval = (await client.get_min_update_interval()).result;
    expect(typeof interval).toBe("number");

    // Straight after the mint the update is rate-limited.
    if (interval > 0) {
      expect(
        await contractErrorCode(
          client.update_portfolio({ owner: user.publicKey(), ipfs_cid: CID_2 }),
        ),
      ).toBe(ErrorCode.UpdateTooSoon);
    }

    const latest = (await server.getLatestLedger()).sequence;
    await waitForLedger(latest + interval + 1);
    await (
      await client.update_portfolio({ owner: user.publicKey(), ipfs_cid: CID_2 })
    ).signAndSend();

    const nft = (await client.get_portfolio({ owner: user.publicKey() }))
      .result.unwrap();
    expect(nft.ipfs_cid).toBe(CID_2);
  });

  it("verifies portfolios", async () => {
    expect(
      (await client.verify_portfolio({ owner: user.publicKey() })).result.unwrap(),
    ).toBe(true);
    const stranger = Keypair.random().publicKey();
    expect(
      (await client.verify_portfolio({ owner: stranger })).result.unwrap(),
    ).toBe(false);
  });

  it("retrieves the flow's events with getEvents", async () => {
    const { events } = await server.getEvents({
      startLedger,
      filters: [{ type: "contract", contractIds: [deployment.contract_id] }],
      limit: 200,
    });
    const decoded = events.map((e) => ({
      topic: scValToNative(e.topic[0] as xdr.ScVal) as string,
      data: scValToNative(e.value) as unknown[],
    }));
    const mine = decoded.filter((e) => e.data[0] === user.publicKey());

    expect(mine.map((e) => e.topic)).toEqual([
      "folder_cl",
      "port_mint",
      "port_upd",
    ]);
    expect(mine[0].data).toEqual([user.publicKey(), folder]);
    expect(mine[1].data).toEqual([user.publicKey(), TEMPLATE_ID, CID_1]);
    expect(mine[2].data).toEqual([user.publicKey(), CID_2]);
  });
});

describe("error decoding by numeric code", () => {
  let other: Keypair;
  let otherClient: Client;

  beforeAll(async () => {
    other = await fundedAccount();
    otherClient = clientFor(other);
  });

  it("FolderNameTaken (3)", async () => {
    expect(
      await contractErrorCode(
        otherClient.claim_folder({ owner: other.publicKey(), folder_name: folder }),
      ),
    ).toBe(ErrorCode.FolderNameTaken);
  });

  it("FolderNotFound (4)", async () => {
    expect(
      await contractErrorCode(
        otherClient.mint_portfolio({
          owner: other.publicKey(),
          template_id: TEMPLATE_ID,
          ipfs_cid: CID_1,
        }),
      ),
    ).toBe(ErrorCode.FolderNotFound);
  });

  it("PortfolioNotFound (5)", async () => {
    expect(
      await contractErrorCode(
        otherClient.update_portfolio({ owner: other.publicKey(), ipfs_cid: CID_1 }),
      ),
    ).toBe(ErrorCode.PortfolioNotFound);
  });

  it("TemplateNotFound (6)", async () => {
    expect(
      await contractErrorCode(otherClient.get_template({ template_id: 9999 })),
    ).toBe(ErrorCode.TemplateNotFound);
  });

  it("Unauthorized (7)", async () => {
    expect(
      await contractErrorCode(
        otherClient.register_template({
          admin: other.publicKey(),
          template_id: 9999,
          metadata_uri: `ipfs://${CID_1}`,
        }),
      ),
    ).toBe(ErrorCode.Unauthorized);
  });

  it("InvalidCID (8)", async () => {
    expect(
      await contractErrorCode(
        client.update_portfolio({ owner: user.publicKey(), ipfs_cid: "not-a-cid" }),
      ),
    ).toBe(ErrorCode.InvalidCID);
  });

  it("InvalidFolderName (9)", async () => {
    expect(
      await contractErrorCode(
        otherClient.claim_folder({ owner: other.publicKey(), folder_name: "x.folder" }),
      ),
    ).toBe(ErrorCode.InvalidFolderName);
  });

  it("PortfolioAlreadyMinted (13)", async () => {
    expect(
      await contractErrorCode(
        client.mint_portfolio({
          owner: user.publicKey(),
          template_id: TEMPLATE_ID,
          ipfs_cid: CID_1,
        }),
      ),
    ).toBe(ErrorCode.PortfolioAlreadyMinted);
  });
});

describe("sponsored claims", () => {
  let sponsor: Keypair;
  let owner: Keypair;
  let sponsorClient: Client;
  let ownerClient: Client;

  beforeAll(async () => {
    sponsor = await fundedAccount();
    owner = await fundedAccount();
    sponsorClient = clientFor(sponsor);
    ownerClient = clientFor(owner);
  });

  it("rejects a claim submitted after its deadline_ledger", async () => {
    const name = `late${Date.now().toString(36)}.folder`;
    const latest = (await server.getLatestLedger()).sequence;
    // Deadline is already in the past relative to the ledger the claim lands in.
    const deadlineLedger = latest;

    const tx = await sponsorClient.sponsored_claim({
      sponsor: sponsor.publicKey(),
      owner: owner.publicKey(),
      folder_name: name,
      max_fee: 0,
      deadline_ledger: deadlineLedger,
    });

    // Build the auth entries by hand so the owner's signature carries a short
    // signature_expiration_ledger, exercising the custom-expiration path.
    const built = tx.build();
    const auth = built.operations[0]?.auth ?? [];
    const signedAuth = await Promise.all(
      auth.map((entry) =>
        authorizeInvocation(
          entry,
          owner,
          latest + 10,
          deployment.network_passphrase,
        ),
      ),
    );
    built.operations[0].auth = signedAuth;

    await waitForLedger(deadlineLedger + 1);

    const { result } = await server.submitTransaction(built);
    expect(result.isOk()).toBe(false);
    expect(await contractErrorCode(Promise.resolve(tx))).toBe(
      ErrorCode.DeadlineExceeded,
    );
  });

  it("accepts a claim before its deadline_ledger", async () => {
    const name = `ok${Date.now().toString(36)}.folder`;
    const latest = (await server.getLatestLedger()).sequence;
    const deadlineLedger = latest + 100;

    const tx = await sponsorClient.sponsored_claim({
      sponsor: sponsor.publicKey(),
      owner: owner.publicKey(),
      folder_name: name,
      max_fee: 0,
      deadline_ledger: deadlineLedger,
    });
    const { result } = await tx.signAndSend();
    expect(result.isOk()).toBe(true);

    const holder = (await ownerClient.get_folder({ folder_name: name })).result;
    expect(holder.unwrap()).toBe(owner.publicKey());
  });
});

describe("archived entries", () => {
  let archived: Keypair;
  let archivedClient: Client;
  let archivedFolder: string;

  beforeAll(async () => {
    archived = await fundedAccount();
    archivedClient = clientFor(archived);
    archivedFolder = `arch${Date.now().toString(36)}.folder`;

    const claim = await archivedClient.claim_folder({
      owner: archived.publicKey(),
      folder_name: archivedFolder,
    });
    expect((await claim.signAndSend()).result.isOk()).toBe(true);

    const mint = await archivedClient.mint_portfolio({
      owner: archived.publicKey(),
      template_id: TEMPLATE_ID,
      ipfs_cid: CID_1,
    });
    expect((await mint.signAndSend()).result.isOk()).toBe(true);
  });

  it("restores archived entries and retries the original call", async () => {
    // Fast-forward the ledger until the contract's persistent entries expire.
    // The local network is configured with short TTL limits (see
    // `clients/ts-e2e/README.md`), so waiting for the TTL is enough to force
    // archival without any extra tooling.
    const ttl = await archivedClient.get_min_update_interval();
    expect(typeof ttl.result).toBe("number");

    const latest = (await server.getLatestLedger()).sequence;
    const archivalLedger = latest + Math.max(ttl.result, 1) + 1;
    await waitForLedger(archivalLedger);

    // The write now fails in simulation with an archived-entry error, and the
    // RPC response carries a `restorePreamble`.
    const pending = archivedClient.update_portfolio({
      owner: archived.publicKey(),
      ipfs_cid: CID_2,
    });

    const confirmations: Array<{ fee: string; keys: number }> = [];
    const restored = await withRestore(pending, {
      enabled: true,
      onConfirm: async ({ fee, keys }) => {
        confirmations.push({ fee, keys });
        return true;
      },
    });

    expect(confirmations.length).toBeGreaterThan(0);
    expect(confirmations[0].keys).toBeGreaterThan(0);

    const { result } = await restored.signAndSend();
    expect(result.isOk()).toBe(true);

    const nft = (await archivedClient.get_portfolio({
      owner: archived.publicKey(),
    })).result.unwrap();
    expect(nft.ipfs_cid).toBe(CID_2);
  });

  it("does not restore when the opt-in is disabled", async () => {
    const pending = archivedClient.update_portfolio({
      owner: archived.publicKey(),
      ipfs_cid: CID_1,
    });

    await expect(
      withRestore(pending, { enabled: false }),
    ).rejects.toThrow();
  });
});
