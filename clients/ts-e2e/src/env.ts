// Local-network test environment: reads the deployment written by
// `scripts/deploy.sh local` and creates funded, signing clients.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { Keypair, rpc } from "@stellar/stellar-sdk";
import { basicNodeSigner } from "@stellar/stellar-sdk/contract";
import { Client } from "bindings";
import {
  buildPortfolioTree,
  verifySectionProof,
  deriveViewerKeypair,
  wrapPortfolioKey,
  unwrapPortfolioKey,
  type PortfolioSection,
  type MerkleTree,
} from "./portfolio-crypto";

const deploymentPath = resolve(
  import.meta.dirname,
  "../../..",
  process.env.DEPLOYMENT ?? "deployments/local.json",
);
export const deployment = JSON.parse(readFileSync(deploymentPath, "utf8")) as {
  contract_id: string;
  rpc_url: string;
  network_passphrase: string;
  admin: string;
  templates: { template_id: number; metadata_uri: string }[];
};

const friendbotUrl =
  process.env.FRIENDBOT_URL ?? "http://localhost:8000/friendbot";

export const server = new rpc.Server(deployment.rpc_url, { allowHttp: true });

/** Admin keypair for admin-gated e2e flows. CI passes this after deployment. */
export function adminKeypair(): Keypair {
  const secret = process.env.E2E_ADMIN_SECRET;
  if (!secret) {
    throw new Error(
      "E2E_ADMIN_SECRET is required for admin-gated flows (export the deployment admin secret)",
    );
  }
  const pair = Keypair.fromSecret(secret);
  if (pair.publicKey() !== deployment.admin) {
    throw new Error(
      `E2E_ADMIN_SECRET does not match deployment.admin (${deployment.admin})`,
    );
  }
  return pair;
}

export function adminClient(): Client {
  return clientFor(adminKeypair());
}

/** Token contract ID used by the royalty flow (created by CI). */
export function testTokenId(): string {
  const tokenId = process.env.E2E_TOKEN_ID;
  if (!tokenId) {
    throw new Error("E2E_TOKEN_ID is required for the royalty e2e flow");
  }
  return tokenId;
}

/** Classic asset backing the test SAC token; CI deploys `E2E:<admin>`. */
export function testTokenAsset(): { code: string; issuer: string } {
  return {
    code: process.env.E2E_TOKEN_CODE ?? "E2E",
    issuer: process.env.E2E_TOKEN_ISSUER ?? deployment.admin,
  };
}

export function clientFor(keypair: Keypair): Client {
  return new Client({
    contractId: deployment.contract_id,
    networkPassphrase: deployment.network_passphrase,
    rpcUrl: deployment.rpc_url,
    allowHttp: true,
    publicKey: keypair.publicKey(),
    ...basicNodeSigner(keypair, deployment.network_passphrase),
  });
}

/** A new account funded by the local Friendbot. */
export async function fundedAccount(): Promise<Keypair> {
  const keypair = Keypair.random();
  const res = await fetch(`${friendbotUrl}?addr=${keypair.publicKey()}`);
  if (!res.ok) throw new Error(`friendbot failed: ${res.status}`);
  return keypair;
}

/** Waits until the network has closed `sequence`. */
export async function waitForLedger(sequence: number): Promise<void> {
  while ((await server.getLatestLedger()).sequence < sequence) {
    await new Promise((r) => setTimeout(r, 500));
  }
}

// Re-exported portfolio crypto helpers so e2e tests can build Merkle roots,
// verify inclusion proofs, and wrap/unwrap portfolio keys without importing
// the reference library directly.
export {
  buildPortfolioTree,
  verifySectionProof,
  deriveViewerKeypair,
  wrapPortfolioKey,
  unwrapPortfolioKey,
};
export type { PortfolioSection, MerkleTree };
