// Minimal Stellar Asset Contract helper for e2e setup (minting test tokens).
// Uses raw contract invocation so no generated token bindings are needed.
import {
  Address,
  Asset,
  BASE_FEE,
  Contract,
  Keypair,
  Operation,
  TransactionBuilder,
  nativeToScVal,
  xdr,
} from "@stellar/stellar-sdk";
import { deployment, server } from "./env";

async function submit(
  signer: Keypair,
  operation: xdr.Operation,
  label: string,
): Promise<void> {
  const account = await server.getAccount(signer.publicKey());
  let tx = new TransactionBuilder(account, {
    fee: BASE_FEE,
    networkPassphrase: deployment.network_passphrase,
  })
    .addOperation(operation)
    .setTimeout(60)
    .build();
  tx = await server.prepareTransaction(tx);
  tx.sign(signer);
  const sent = await server.sendTransaction(tx);
  if (sent.status === "ERROR") {
    throw new Error(`${label} submission failed`);
  }
  for (let i = 0; i < 60; i++) {
    const res = await server.getTransaction(sent.hash);
    const status = String(res.status);
    if (status === "SUCCESS") return;
    if (status === "FAILED") throw new Error(`${label} failed`);
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error(`${label} timed out`);
}

export async function invokeToken(
  signer: Keypair,
  tokenId: string,
  method: string,
  args: xdr.ScVal[],
): Promise<void> {
  const contract = new Contract(tokenId);
  await submit(signer, contract.call(method, ...args), `SAC ${method}`);
}

/** Adds the classic trustline a Stellar Asset Contract requires for an account. */
export async function addTrustline(
  account: Keypair,
  assetCode: string,
  issuer: string,
): Promise<void> {
  await submit(
    account,
    Operation.changeTrust({ asset: new Asset(assetCode, issuer) }),
    `trustline ${assetCode}`,
  );
}

export async function mintToken(
  issuer: Keypair,
  tokenId: string,
  to: string,
  amount: bigint,
): Promise<void> {
  await invokeToken(issuer, tokenId, "mint", [
    Address.fromString(to).toScVal(),
    nativeToScVal(amount, { type: "i128" }),
  ]);
}
