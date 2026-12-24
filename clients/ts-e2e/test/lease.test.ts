import { describe, expect, it } from "vitest";
import { adminClient, adminKeypair, clientFor, fundedAccount } from "../src/env";
import { contractErrorCode, ErrorCode } from "../src/errors";

describe("lease expiry and renewal flow", () => {
  it("configures leases, exposes expiry, and renews for multiple periods", async () => {
    const adminSigner = adminKeypair();
    const admin = adminClient();
    const owner = await fundedAccount();
    const ownerClient = clientFor(owner);

    // 30-day period, 14-day grace (the minimum accepted by set_lease_config).
    await (
      await admin.set_lease_config({
        admin: adminSigner.publicKey(),
        period_days: 30,
        grace_days: 14,
      })
    ).signAndSend();

    const config = (await ownerClient.get_lease_config()).result.unwrap();
    expect(BigInt(config.period_secs)).toBe(BigInt(30 * 24 * 60 * 60));
    expect(BigInt(config.grace_secs)).toBe(BigInt(14 * 24 * 60 * 60));

    // Vec<(u32, i128)> round-trips through the generated bindings.
    const tiers = { by_len: [[1, 100n], [3, 50n]] as [number, bigint][] };
    await (
      await admin.set_price_tiers({
        admin: adminSigner.publicKey(),
        tiers,
      })
    ).signAndSend();
    const storedTiers = (await ownerClient.get_price_tiers()).result;
    expect(
      storedTiers.by_len.map(([len, amount]) => [Number(len), BigInt(amount)]),
    ).toEqual(tiers.by_len);

    const folder = `lease${Date.now().toString(36)}.folder`;
    await (
      await ownerClient.claim_folder({
        owner: owner.publicKey(),
        folder_name: folder,
      })
    ).signAndSend();

    const firstExpiry = BigInt(
      (await ownerClient.get_folder_expiry({ folder_name: folder }))
        .result.unwrap(),
    );
    expect(firstExpiry).toBeGreaterThan(0n);

    const renewed = await (
      await ownerClient.renew_folder({
        owner: owner.publicKey(),
        periods: 2,
      })
    ).signAndSend();
    const secondExpiry = BigInt(renewed.result);
    expect(secondExpiry).toBeGreaterThan(firstExpiry);

    const current = (await ownerClient.get_folder_expiry({ folder_name: folder }))
      .result;
    expect(BigInt(current.unwrap())).toBe(secondExpiry);

    expect(
      await contractErrorCode(
        ownerClient.renew_folder({ owner: owner.publicKey(), periods: 0 }),
      ),
    ).toBe(ErrorCode.InvalidRenewal);
  });

  it("rejects non-admin lease configuration with Unauthorized", async () => {
    const outsider = await fundedAccount();
    expect(
      await contractErrorCode(
        clientFor(outsider).set_lease_config({
          admin: outsider.publicKey(),
          period_days: 30,
          grace_days: 14,
        }),
      ),
    ).toBe(ErrorCode.Unauthorized);
  });
});
