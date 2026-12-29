import { describe, expect, it } from "vitest";
import { deployment } from "../src/env";
import {
  adminClient,
  adminKeypair,
  clientFor,
  fundedAccount,
  testTokenAsset,
  testTokenId,
} from "../src/env";
import { contractErrorCode, ErrorCode } from "../src/errors";
import { addTrustline, mintToken } from "../src/sac";

const CID = "bafkreicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
const TEMPLATE_ID = deployment.templates[0]?.template_id ?? 1;

describe("paid template royalty flow", () => {
  it("accrues the designer share, allows a single claim, then returns zero", async () => {
    const adminSigner = adminKeypair();
    const admin = adminClient();
    const designer = await fundedAccount();
    const buyer = await fundedAccount();
    const treasury = await fundedAccount();
    const designerClient = clientFor(designer);
    const buyerClient = clientFor(buyer);
    const token = testTokenId();

    const price = 10_000n;
    const designerBps = 2_500; // 25% to the designer
    const expectedDesignerShare = (price * BigInt(designerBps)) / 10_000n;

    await (
      await admin.set_treasury({
        admin: adminSigner.publicKey(),
        treasury: treasury.publicKey(),
      })
    ).signAndSend();

    await (
      await admin.set_template_price({
        admin: adminSigner.publicKey(),
        template_id: TEMPLATE_ID,
        price: {
          designer: designer.publicKey(),
          token,
          amount: price,
          designer_bps: designerBps,
        },
      })
    ).signAndSend();

    const stored = (
      await admin.get_template_price({ template_id: TEMPLATE_ID })
    ).result.unwrap();
    expect(BigInt(stored.amount)).toBe(price);
    expect(stored.designer).toBe(designer.publicKey());

    // Fund the buyer with the test SAC token and give them a Folder.
    const { code, issuer } = testTokenAsset();
    await addTrustline(buyer, code, issuer);
    await mintToken(adminSigner, token, buyer.publicKey(), 100_000n);
    const folder = `roy${Date.now().toString(36)}.folder`;
    await (
      await buyerClient.claim_folder({
        owner: buyer.publicKey(),
        folder_name: folder,
      })
    ).signAndSend();

    // Minting with the paid template transfers the full price and accrues the
    // designer share as a claimable royalty balance.
    await (
      await buyerClient.mint_portfolio({
        owner: buyer.publicKey(),
        template_id: TEMPLATE_ID,
        ipfs_cid: CID,
      })
    ).signAndSend();

    const accrued = BigInt(
      (
        await designerClient.get_royalty_balance({
          designer: designer.publicKey(),
          token,
        })
      ).result,
    );
    expect(accrued).toBe(expectedDesignerShare);

    const claimed = await (
      await designerClient.claim_royalties({
        designer: designer.publicKey(),
        token,
      })
    ).signAndSend();
    expect(BigInt(claimed.result)).toBe(expectedDesignerShare);

    expect(
      BigInt(
        (
          await designerClient.get_royalty_balance({
            designer: designer.publicKey(),
            token,
          })
        ).result,
      ),
    ).toBe(0n);

    const secondClaim = await (
      await designerClient.claim_royalties({
        designer: designer.publicKey(),
        token,
      })
    ).signAndSend();
    expect(BigInt(secondClaim.result)).toBe(0n);
  });

  it("rejects a designer share above 100% with InvalidRoyaltyShare", async () => {
    const adminSigner = adminKeypair();
    const token = testTokenId();
    const designer = await fundedAccount();
    expect(
      await contractErrorCode(
        adminClient().set_template_price({
          admin: adminSigner.publicKey(),
          template_id: TEMPLATE_ID,
          price: {
            designer: designer.publicKey(),
            token,
            amount: 1_000n,
            designer_bps: 10_001,
          },
        }),
      ),
    ).toBe(ErrorCode.InvalidRoyaltyShare);
  });
});
