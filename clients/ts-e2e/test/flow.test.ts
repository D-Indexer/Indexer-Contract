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
import {
  buildMerkleTree,
  merkleProof,
  sectionLeaf,
  verifyMerkleProof,
} from "../src/merkle";
import {
  deriveViewerKeypair,
  unwrapKey,
  wrapKey,
} from "../src/keywrap";

import { withRestore } from "../src/restore";

const CID_1 = "bafkreicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
const CID_2 = "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce";
const TEMPLATE_ID = deployment.templates[0]?.template_id ?? 1;
const MAX_PROOF_LEN = 16;
const MAX_WRAPPED_KEY_LEN = 128;
const MAX_GRANTS_PER_OWNER = deployment.max_grants_per_owner ?? 8;
const REFERRAL_CAP_PER_PERIOD = deployment.referral_cap_per_period ?? 10_000n;
const REFERRAL_PERIOD_LEDGERS = deployment.referral_period_ledgers ?? 100;
const ORACLE_MAX_STALENESS_SECS = deployment.oracle_max_staleness_secs ?? 300;
const ORACLE_MAX_DEVIATION_BPS = deployment.oracle_max_deviation_bps ?? 500;
const ORACLE_DECIMALS = deployment.oracle_decimals ?? 7;
const PAYMENT_TOKEN_DECIMALS = deployment.payment_token_decimals ?? 7;
const REFERENCE_PRICE = deployment.reference_price ?? 1_000_000n;
const ORACLE_PRICE = deployment.oracle_price ?? 1_000_000n;
const SAMPLE_SECTIONS = [
  { id: "degree", title: "BSc Computer Science", year: 2021 },
  { id: "job", title: "Backend Engineer", year: 2023 },
  { id: "project", title: "Stellar Portfolio", year: 2024 },
];
const SAMPLE_SALT = "e2e-salt-0001";

let user: Keypair;
let client: Client;
let folder: string;
let startLedger: number;
let referrerFolderName: string;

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

  it("CidBadPrefix (39)", async () => {
    expect(
      await contractErrorCode(
        client.update_portfolio({ owner: user.publicKey(), ipfs_cid: "not-a-cid" }),
      ),
    ).toBe(ErrorCode.CidBadPrefix);
  });

  it("FolderNameTooShort (45)", async () => {
    expect(
      await contractErrorCode(
        otherClient.claim_folder({ owner: other.publicKey(), folder_name: "x.folder" }),
      ),
    ).toBe(ErrorCode.FolderNameTooShort);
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

    // A fresh call after the deadline fails simulation with a contract error.
    const code = await contractErrorCode(
      sponsorClient.sponsored_claim({
        sponsor: sponsor.publicKey(),
        owner: owner.publicKey(),
        folder_name: name,
        max_fee: 0,
        deadline_ledger: deadlineLedger,
      }),
    );
    expect(code).toBeGreaterThan(0);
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

describe("oracle-priced claim fees", () => {
  let payer: Keypair;
  let payerClient: Client;

  beforeAll(async () => {
    payer = await fundedAccount();
    payerClient = clientFor(payer);
  });

  it("quotes a claim in an allowlisted token through the mock oracle", async () => {
    const quote = (
      await payerClient.quote_claim_in({
        folder_name: `quote${Date.now().toString(36)}.folder`,
        token: deployment.payment_token,
      })
    ).result;
    expect(typeof quote).toBe("bigint");
    expect(quote).toBeGreaterThan(0n);
  });

  it("rejects a stale oracle price", async () => {
    await deployment.setOraclePrice({
      price: ORACLE_PRICE,
      timestamp: Math.floor(Date.now() / 1000) - ORACLE_MAX_STALENESS_SECS - 60,
      decimals: ORACLE_DECIMALS,
    });
    expect(
      await contractErrorCode(
        payerClient.quote_claim_in({
          folder_name: `stale${Date.now().toString(36)}.folder`,
          token: deployment.payment_token,
        }),
      ),
    ).toBe(ErrorCode.OraclePriceStale);
  });

  it("rejects a deviating oracle price", async () => {
    await deployment.setOraclePrice({
      price: ORACLE_PRICE * 2n,
      timestamp: Math.floor(Date.now() / 1000),
      decimals: ORACLE_DECIMALS,
    });
    expect(
      await contractErrorCode(
        payerClient.quote_claim_in({
          folder_name: `dev${Date.now().toString(36)}.folder`,
          token: deployment.payment_token,
        }),
      ),
    ).toBe(ErrorCode.OraclePriceDeviation);
  });

  it("rejects a zero oracle price", async () => {
    await deployment.setOraclePrice({
      price: 0n,
      timestamp: Math.floor(Date.now() / 1000),
      decimals: ORACLE_DECIMALS,
    });
    expect(
      await contractErrorCode(
        payerClient.quote_claim_in({
          folder_name: `zero${Date.now().toString(36)}.folder`,
          token: deployment.payment_token,
        }),
      ),
    ).toBe(ErrorCode.OraclePriceInvalid);
  });

  it("rejects a decimal mismatch between oracle and token", async () => {
    await deployment.setOraclePrice({
      price: ORACLE_PRICE,
      timestamp: Math.floor(Date.now() / 1000),
      decimals: ORACLE_DECIMALS + 1,
    });
    expect(
      await contractErrorCode(
        payerClient.quote_claim_in({
          folder_name: `dec${Date.now().toString(36)}.folder`,
          token: deployment.payment_token,
        }),
      ),
    ).toBe(ErrorCode.OracleDecimalMismatch);
  });

  it("enforces the max_amount slippage guard", async () => {
    await deployment.setOraclePrice({
      price: ORACLE_PRICE,
      timestamp: Math.floor(Date.now() / 1000),
      decimals: ORACLE_DECIMALS,
    });
    const name = `slip${Date.now().toString(36)}.folder`;
    const quote = (
      await payerClient.quote_claim_in({
        folder_name: name,
        token: deployment.payment_token,
      })
    ).result;
    expect(
      await contractErrorCode(
        payerClient.claim_folder_in({
          owner: payer.publicKey(),
          folder_name: name,
          token: deployment.payment_token,
          max_amount: quote - 1n,
        }),
      ),
    ).toBe(ErrorCode.SlippageExceeded);
  });

  it("accepts a claim within the slippage guard", async () => {
    await deployment.setOraclePrice({
      price: ORACLE_PRICE,
      timestamp: Math.floor(Date.now() / 1000),
      decimals: ORACLE_DECIMALS,
    });
    const name = `slipok${Date.now().toString(36)}.folder`;
    const quote = (
      await payerClient.quote_claim_in({
        folder_name: name,
        token: deployment.payment_token,
      })
    ).result;
    const { result } = await payerClient.claim_folder_in({
      owner: payer.publicKey(),
      folder_name: name,
      token: deployment.payment_token,
      max_amount: quote,
    });
    expect(result.isOk()).toBe(true);
  });
});

describe("referral rebates", () => {
  let referrer: Keypair;
  let referee: Keypair;
  let referrerClient: Client;
  let refereeClient: Client;

  beforeAll(async () => {
    referrer = await fundedAccount();
    referee = await fundedAccount();
    referrerClient = clientFor(referrer);
    refereeClient = clientFor(referee);
    const referrerFolder = `ref${Date.now().toString(36)}.folder`;
    await (
      await referrerClient.claim_folder({
        owner: referrer.publicKey(),
        folder_name: referrerFolder,
      })
    ).signAndSend();
    referrerFolderName = referrerFolder;
  });

  it("rejects self-referral", async () => {
    expect(
      await contractErrorCode(
        refereeClient.claim_folder_ref({
          owner: referrer.publicKey(),
          folder_name: `self${Date.now().toString(36)}.folder`,
          referrer_name: referrerFolderName,
        }),
      ),
    ).toBe(ErrorCode.SelfReferral);
  });

  it("rejects an inactive referrer", async () => {
    expect(
      await contractErrorCode(
        refereeClient.claim_folder_ref({
          owner: referee.publicKey(),
          folder_name: `inact${Date.now().toString(36)}.folder`,
          referrer_name: `missing${Date.now().toString(36)}.folder`,
        }),
      ),
    ).toBe(ErrorCode.ReferrerNotFound);
  });

  it("accrues a claimable rebate for the referrer", async () => {
    const name = `refd${Date.now().toString(36)}.folder`;
    const { result } = await refereeClient.claim_folder_ref({
      owner: referee.publicKey(),
      folder_name: name,
      referrer_name: referrerFolderName,
    });
    expect(result.isOk()).toBe(true);

    const accrued = (
      await referrerClient.get_referral_accrual({ referrer: referrer.publicKey() })
    ).result;
    expect(accrued).toBeGreaterThan(0n);

    const before = await deployment.tokenBalance(referrer.publicKey());
    await (await referrerClient.claim_referral_rewards()).signAndSend();
    const after = await deployment.tokenBalance(referrer.publicKey());
    expect(after - before).toBe(accrued);
  });

  it("enforces the per-period referral cap", async () => {
    const start = (await server.getLatestLedger()).sequence;
    let capped = false;
    for (let i = 0; i < 25 && !capped; i++) {
      const name = `cap${i}${Date.now().toString(36)}.folder`;
      const code = await contractErrorCode(
        refereeClient.claim_folder_ref({
          owner: referee.publicKey(),
          folder_name: name,
          referrer_name: referrerFolderName,
        }),
      );
      capped = code === ErrorCode.ReferralCapExceeded;
    }
    expect(capped).toBe(true);
    expect((await server.getLatestLedger()).sequence - start).toBeLessThan(
      REFERRAL_PERIOD_LEDGERS * 2,
    );
    expect(REFERRAL_CAP_PER_PERIOD).toBeGreaterThan(0n);
  });
});

describe("portfolio Merkle root and selective disclosure", () => {
  let owner: Keypair;
  let ownerClient: Client;
  let root: Uint8Array;
  let proofs: Uint8Array[][];

  beforeAll(async () => {
    owner = await fundedAccount();
    ownerClient = clientFor(owner);
    const folderName = `merkle${Date.now().toString(36)}.folder`;
    await (
      await ownerClient.claim_folder({
        owner: owner.publicKey(),
        folder_name: folderName,
      })
    ).signAndSend();
    await (
      await ownerClient.mint_portfolio({
        owner: owner.publicKey(),
        template_id: TEMPLATE_ID,
        ipfs_cid: CID_1,
      })
    ).signAndSend();

    const leaves = SAMPLE_SECTIONS.map((section) =>
      sectionLeaf(section, SAMPLE_SALT),
    );
    const tree = buildMerkleTree(leaves);
    root = tree.root;
    proofs = leaves.map((_, i) => merkleProof(tree, i));

    // The shared vectors must agree with the reference implementation.
    for (let i = 0; i < leaves.length; i++) {
      expect(verifyMerkleProof(leaves[i], proofs[i], i, root)).toBe(true);
    }

    const { result } = await ownerClient.update_portfolio_v2({
      owner: owner.publicKey(),
      ipfs_cid: CID_2,
      root: Buffer.from(root),
    });
    expect(result.isOk()).toBe(true);
  });

  it("stores the root atomically with the portfolio update", async () => {
    const stored = (await ownerClient.get_portfolio_root({ owner: owner.publicKey() }))
      .result;
    expect(Buffer.from(stored).equals(Buffer.from(root))).toBe(true);
    const nft = (await ownerClient.get_portfolio({ owner: owner.publicKey() }))
      .result.unwrap();
    expect(nft.ipfs_cid).toBe(CID_2);
  });

  it("verifies a valid section inclusion proof", async () => {
    const leaf = sectionLeaf(SAMPLE_SECTIONS[1], SAMPLE_SALT);
    expect(
      (
        await ownerClient.verify_section({
          owner: owner.publicKey(),
          leaf: Buffer.from(leaf),
          proof: proofs[1].map((p) => Buffer.from(p)),
          index: 1,
        })
      ).result.unwrap(),
    ).toBe(true);
  });

  it("rejects a tampered proof and a wrong index", async () => {
    const leaf = sectionLeaf(SAMPLE_SECTIONS[0], SAMPLE_SALT);
    const tampered = proofs[0].map((p) => Buffer.from(p));
    tampered[0][0] ^= 0xff;
    expect(
      (
        await ownerClient.verify_section({
          owner: owner.publicKey(),
          leaf: Buffer.from(leaf),
          proof: tampered,
          index: 0,
        })
      ).result.unwrap(),
    ).toBe(false);
    expect(
      (
        await ownerClient.verify_section({
          owner: owner.publicKey(),
          leaf: Buffer.from(leaf),
          proof: proofs[0].map((p) => Buffer.from(p)),
          index: 2,
        })
      ).result.unwrap(),
    ).toBe(false);
  });

  it("rejects an oversized proof", async () => {
    const leaf = sectionLeaf(SAMPLE_SECTIONS[0], SAMPLE_SALT);
    const oversized = Array.from({ length: MAX_PROOF_LEN + 1 }, () =>
      Buffer.alloc(32, 0x01),
    );
    expect(
      await contractErrorCode(
        ownerClient.verify_section({
          owner: owner.publicKey(),
          leaf: Buffer.from(leaf),
          proof: oversized,
          index: 0,
        }),
      ),
    ).toBe(ErrorCode.ProofTooLong);
  });
});

describe("private portfolio key grants", () => {
  let owner: Keypair;
  let viewer: Keypair;
  let ownerClient: Client;
  let viewerClient: Client;
  let wrappedKey: Uint8Array;

  beforeAll(async () => {
    owner = await fundedAccount();
    viewer = await fundedAccount();
    ownerClient = clientFor(owner);
    viewerClient = clientFor(viewer);
    const folderName = `priv${Date.now().toString(36)}.folder`;
    await (
      await ownerClient.claim_folder({
        owner: owner.publicKey(),
        folder_name: folderName,
      })
    ).signAndSend();
    await (
      await ownerClient.mint_portfolio({
        owner: owner.publicKey(),
        template_id: TEMPLATE_ID,
        ipfs_cid: CID_1,
      })
    ).signAndSend();
  });

  it("round-trips a wrapped key through the contract", async () => {
    const contentKey = new Uint8Array(32).fill(0x2a);
    const viewerKeys = deriveViewerKeypair(viewer);
    wrappedKey = wrapKey(contentKey, viewerKeys.publicKey);
    expect(wrappedKey.length).toBeLessThanOrEqual(MAX_WRAPPED_KEY_LEN);

    const { result } = await ownerClient.grant_access({
      owner: owner.publicKey(),
      viewer: viewer.publicKey(),
      wrapped_key: Buffer.from(wrappedKey),
    });
    expect(result.isOk()).toBe(true);

    const stored = (
      await viewerClient.get_grant({
        owner: owner.publicKey(),
        viewer: viewer.publicKey(),
      })
    ).result.unwrap();
    expect(Buffer.from(stored).equals(Buffer.from(wrappedKey))).toBe(true);

    const unwrapped = unwrapKey(Buffer.from(stored), viewerKeys.secretKey);
    expect(Buffer.from(unwrapped).equals(Buffer.from(contentKey))).toBe(true);
  });

  it("revokes access and reports no grant", async () => {
    const { result } = await ownerClient.revoke_access({
      owner: owner.publicKey(),
      viewer: viewer.publicKey(),
    });
    expect(result.isOk()).toBe(true);
    expect(
      (
        await viewerClient.get_grant({
          owner: owner.publicKey(),
          viewer: viewer.publicKey(),
        })
      ).result.isNone(),
    ).toBe(true);
  });

  it("rejects an oversized wrapped key", async () => {
    expect(
      await contractErrorCode(
        ownerClient.grant_access({
          owner: owner.publicKey(),
          viewer: viewer.publicKey(),
          wrapped_key: Buffer.alloc(MAX_WRAPPED_KEY_LEN + 1, 0x01),
        }),
      ),
    ).toBe(ErrorCode.WrappedKeyTooLarge);
  });

  it("enforces the per-owner grant cap", async () => {
    let capped = false;
    for (let i = 0; i < MAX_GRANTS_PER_OWNER + 2 && !capped; i++) {
      const other = Keypair.random();
      const code = await contractErrorCode(
        ownerClient.grant_access({
          owner: owner.publicKey(),
          viewer: other.publicKey(),
          wrapped_key: Buffer.from(wrappedKey),
        }),
      );
      capped = code === ErrorCode.TooManyGrants;
    }
    expect(capped).toBe(true);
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
