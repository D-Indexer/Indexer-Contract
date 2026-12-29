#!/usr/bin/env ts-node
/**
 * Reference verifier for linked domains (issue #357).
 *
 * A "linked domain" is a two-sided proof that the owner of a Folder controls
 * an external domain:
 *
 *   1. On-chain: the Folder has a reserved record `link.domain` whose value is
 *      a canonical domain name (lowercase, IDNA-normalised, no path/scheme).
 *   2. Off-chain: the domain publishes a proof pointing back at the Folder,
 *      either in `https://<domain>/.well-known/stellar.toml` or in a DNS TXT
 *      record at `_stellar.<domain>`.
 *
 * The proof carries two fields:
 *
 *   FOLDER_NAME="alice.folder"
 *   FOLDER_OWNER="G..."
 *
 * This module implements the verification logic and can be used either as a
 * library (`verifyLink`) or as a CLI (`ts-node scripts/verify_link.ts ...`).
 *
 * See docs/LINKED_DOMAINS.md for the normative specification.
 */

import { promises as dns } from 'dns';
import * as https from 'https';
import * as path from 'path';
import * as fs from 'fs';

export const LINK_DOMAIN_KEY = 'link.domain';
export const TXT_RECORD_PREFIX = '_stellar.';
export const WELL_KNOWN_PATH = '/.well-known/stellar.toml';

/** Maximum length of a single DNS label, per RFC 1035. */
const MAX_LABEL_LENGTH = 63;
/** Maximum length of a fully qualified domain name. */
const MAX_DOMAIN_LENGTH = 253;

export type VerifyOutcome =
  | 'valid'
  | 'mismatched-owner'
  | 'stale'
  | 'idna-invalid'
  | 'missing-proof'
  | 'missing-record'
  | 'invalid-domain';

export interface VerifyResult {
  outcome: VerifyOutcome;
  /** The canonical domain that was checked, when one could be derived. */
  domain?: string;
  /** Human readable explanation of the outcome. */
  reason: string;
  /** Fields parsed from the off-chain proof, when available. */
  proof?: {
    folderName?: string;
    folderOwner?: string;
    source: 'stellar.toml' | 'dns';
  };
}

export interface OnChainLink {
  /** Value of the `link.domain` record, as stored on-chain. */
  domain: string;
  /** Stellar address of the Folder owner (G...). */
  owner: string;
  /** Folder name, e.g. `alice.folder`. */
  folderName: string;
  /**
   * Optional ledger timestamp (seconds since epoch) at which the record was
   * last updated. Used to detect stale proofs.
   */
  updatedAt?: number;
}

export interface VerifyOptions {
  /** Maximum age of a proof, in seconds. Defaults to 30 days. */
  maxAgeSeconds?: number;
  /** Current time, in seconds since epoch. Defaults to `Date.now() / 1000`. */
  now?: number;
  /** Injectable fetcher for `stellar.toml` (used by tests). */
  fetchToml?: (domain: string) => Promise<string | null>;
  /** Injectable resolver for DNS TXT records (used by tests). */
  resolveTxt?: (domain: string) => Promise<string[]>;
}

const DEFAULT_MAX_AGE_SECONDS = 30 * 24 * 60 * 60;

/**
 * Canonicalise a domain name: lowercase, strip a trailing dot, and reject
 * anything that is not a bare hostname (scheme, path, port, whitespace).
 *
 * Returns `null` when the input is not a canonical domain.
 */
export function canonicaliseDomain(input: string): string | null {
  if (typeof input !== 'string') return null;
  const trimmed = input.trim();
  if (trimmed.length === 0) return null;
  // Reject schemes, paths, ports, queries and fragments.
  if (/[\s/?#:@]/.test(trimmed)) return null;
  // Reject leading/trailing dots other than a single trailing root dot.
  let domain = trimmed.toLowerCase();
  if (domain.endsWith('.')) domain = domain.slice(0, -1);
  if (domain.length === 0 || domain.length > MAX_DOMAIN_LENGTH) return null;
  if (domain.startsWith('.') || domain.endsWith('.')) return null;
  if (domain.includes('..')) return null;

  const labels = domain.split('.');
  if (labels.length < 2) return null;
  for (const label of labels) {
    if (label.length === 0 || label.length > MAX_LABEL_LENGTH) return null;
    // IDNA-normalised labels are ASCII (punycode) or plain ASCII letters,
    // digits and hyphens. Non-ASCII input must be converted by the caller
    // using `toAsciiDomain` before canonicalisation.
    if (!/^[a-z0-9-]+$/.test(label)) return null;
    if (label.startsWith('-') || label.endsWith('-')) return null;
  }
  // The TLD must not be all-numeric.
  const tld = labels[labels.length - 1];
  if (/^[0-9]+$/.test(tld)) return null;
  return domain;
}

/**
 * Convert a possibly-internationalised domain to its ASCII (punycode) form
 * using the built-in `URL` parser, then canonicalise it.
 */
export function toAsciiDomain(input: string): string | null {
  if (typeof input !== 'string') return null;
  const trimmed = input.trim();
  if (trimmed.length === 0) return null;
  if (/[\s/?#:@]/.test(trimmed)) return null;
  try {
    const url = new URL(`http://${trimmed}`);
    const host = url.hostname.toLowerCase();
    if (host.length === 0) return null;
    return canonicaliseDomain(host);
  } catch {
    return null;
  }
}

/**
 * Parse a `stellar.toml` document and extract the `FOLDER_NAME` and
 * `FOLDER_OWNER` fields. Only the top-level (unqualified) keys are considered.
 */
export function parseStellarToml(
  toml: string,
): { folderName?: string; folderOwner?: string } {
  const result: { folderName?: string; folderOwner?: string } = {};
  for (const rawLine of toml.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line.length === 0 || line.startsWith('#')) continue;
    // Stop at the first table header: the proof fields are top-level.
    if (line.startsWith('[')) break;
    const eq = line.indexOf('=');
    if (eq === -1) continue;
    const key = line.slice(0, eq).trim();
    let value = line.slice(eq + 1).trim();
    // Strip an inline comment that is not inside quotes.
    if (!value.startsWith('"') && !value.startsWith("'")) {
      const hash = value.indexOf('#');
      if (hash !== -1) value = value.slice(0, hash).trim();
    }
    // Unquote.
    if (
      (value.startsWith('"') && value.endsWith('"')) ||
      (value.startsWith("'") && value.endsWith("'"))
    ) {
      value = value.slice(1, -1);
    }
    if (key === 'FOLDER_NAME') result.folderName = value;
    if (key === 'FOLDER_OWNER') result.folderOwner = value;
  }
  return result;
}

/**
 * Parse a DNS TXT record value of the form
 *   FOLDER_NAME="alice.folder" FOLDER_OWNER="G..."
 * Multiple key/value pairs may appear in a single record.
 */
export function parseTxtRecord(
  record: string,
): { folderName?: string; folderOwner?: string } {
  const result: { folderName?: string; folderOwner?: string } = {};
  const re = /(FOLDER_NAME|FOLDER_OWNER)\s*=\s*"([^"]*)"/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(record)) !== null) {
    if (match[1] === 'FOLDER_NAME') result.folderName = match[2];
    if (match[1] === 'FOLDER_OWNER') result.folderOwner = match[2];
  }
  return result;
}

/** Default `stellar.toml` fetcher using HTTPS. */
async function defaultFetchToml(domain: string): Promise<string | null> {
  return new Promise((resolve) => {
    const req = https.get(
      {
        host: domain,
        path: WELL_KNOWN_PATH,
        timeout: 10_000,
        headers: { accept: 'text/plain, application/toml, */*' },
      },
      (res) => {
        if (res.statusCode !== 200) {
          res.resume();
          resolve(null);
          return;
        }
        let body = '';
        res.setEncoding('utf8');
        res.on('data', (chunk: string) => {
          body += chunk;
        });
        res.on('end', () => resolve(body));
      },
    );
    req.on('timeout', () => {
      req.destroy();
      resolve(null);
    });
    req.on('error', () => resolve(null));
  });
}

/** Default DNS TXT resolver. */
async function defaultResolveTxt(domain: string): Promise<string[]> {
  try {
    const records = await dns.resolveTxt(`${TXT_RECORD_PREFIX}${domain}`);
    return records.map((parts) => parts.join(''));
  } catch {
    return [];
  }
}

/**
 * Verify a linked domain.
 *
 * The check proceeds as follows:
 *   1. Canonicalise the on-chain `link.domain` value. Non-canonical values
 *      yield `invalid-domain` (or `idna-invalid` when the input looks like an
 *      internationalised domain that cannot be converted).
 *   2. Fetch the off-chain proof from `stellar.toml`, falling back to DNS TXT.
 *   3. Compare `FOLDER_NAME` and `FOLDER_OWNER` against the on-chain data.
 *   4. If the record carries an `updatedAt` timestamp, reject proofs older
 *      than `maxAgeSeconds` as `stale`.
 */
export async function verifyLink(
  link: OnChainLink,
  options: VerifyOptions = {},
): Promise<VerifyResult> {
  const maxAge = options.maxAgeSeconds ?? DEFAULT_MAX_AGE_SECONDS;
  const now = options.now ?? Math.floor(Date.now() / 1000);
  const fetchToml = options.fetchToml ?? defaultFetchToml;
  const resolveTxt = options.resolveTxt ?? defaultResolveTxt;

  // 1. Canonicalise the on-chain domain.
  const domain = canonicaliseDomain(link.domain);
  if (domain === null) {
    const ascii = toAsciiDomain(link.domain);
    if (ascii === null) {
      return {
        outcome: 'idna-invalid',
        reason: `domain "${link.domain}" is not a valid IDNA domain`,
      };
    }
    return {
      outcome: 'invalid-domain',
      domain: ascii,
      reason: `domain "${link.domain}" is not canonical (expected "${ascii}")`,
    };
  }

  // 2. Fetch the off-chain proof.
  let proof: VerifyResult['proof'];
  const toml = await fetchToml(domain);
  if (toml !== null) {
    const parsed = parseStellarToml(toml);
    if (parsed.folderName !== undefined || parsed.folderOwner !== undefined) {
      proof = { ...parsed, source: 'stellar.toml' };
    }
  }
  if (!proof) {
    const txtRecords = await resolveTxt(domain);
    for (const record of txtRecords) {
      const parsed = parseTxtRecord(record);
      if (parsed.folderName !== undefined || parsed.folderOwner !== undefined) {
        proof = { ...parsed, source: 'dns' };
        break;
      }
    }
  }
  if (!proof) {
    return {
      outcome: 'missing-proof',
      domain,
      reason: `no FOLDER_NAME/FOLDER_OWNER proof found for ${domain}`,
    };
  }

  // 3. Compare against the on-chain data.
  if (proof.folderOwner !== link.owner) {
    return {
      outcome: 'mismatched-owner',
      domain,
      proof,
      reason: `proof owner "${proof.folderOwner ?? ''}" does not match on-chain owner "${link.owner}"`,
    };
  }
  if (proof.folderName !== link.folderName) {
    return {
      outcome: 'mismatched-owner',
      domain,
      proof,
      reason: `proof folder "${proof.folderName ?? ''}" does not match on-chain folder "${link.folderName}"`,
    };
  }

  // 4. Staleness check.
  if (link.updatedAt !== undefined && now - link.updatedAt > maxAge) {
    return {
      outcome: 'stale',
      domain,
      proof,
      reason: `proof is older than ${maxAge}s (updated ${now - link.updatedAt}s ago)`,
    };
  }

  return {
    outcome: 'valid',
    domain,
    proof,
    reason: `proof for ${domain} matches folder ${link.folderName}`,
  };
}

/* -------------------------------------------------------------------------- */
/* CLI                                                                        */
/* -------------------------------------------------------------------------- */

interface CliArgs {
  domain: string;
  owner: string;
  folderName: string;
  updatedAt?: number;
  maxAgeSeconds?: number;
  json: boolean;
}

function parseArgs(argv: string[]): CliArgs {
  const args: Partial<CliArgs> = { json: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    switch (arg) {
      case '--domain':
        args.domain = argv[++i];
        break;
      case '--owner':
        args.owner = argv[++i];
        break;
      case '--folder':
        args.folderName = argv[++i];
        break;
      case '--updated-at':
        args.updatedAt = Number(argv[++i]);
        break;
      case '--max-age':
        args.maxAgeSeconds = Number(argv[++i]);
        break;
      case '--json':
        args.json = true;
        break;
      default:
        if (!arg.startsWith('--') && args.domain === undefined) {
          args.domain = arg;
        }
        break;
    }
  }
  if (!args.domain || !args.owner || !args.folderName) {
    throw new Error(
      'usage: verify_link.ts --domain <domain> --owner <G...> --folder <name> [--updated-at <unix>] [--max-age <seconds>] [--json]',
    );
  }
  return args as CliArgs;
}

async function main(): Promise<void> {
  const args = parseArgs(process.argv.slice(2));
  const result = await verifyLink(
    {
      domain: args.domain,
      owner: args.owner,
      folderName: args.folderName,
      updatedAt: args.updatedAt,
    },
    { maxAgeSeconds: args.maxAgeSeconds },
  );
  if (args.json) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
  } else {
    process.stdout.write(`${result.outcome}: ${result.reason}\n`);
  }
  process.exitCode = result.outcome === 'valid' ? 0 : 1;
}

/* -------------------------------------------------------------------------- */
/* Fixture-driven tests                                                       */
/* -------------------------------------------------------------------------- */

interface Fixture {
  name: string;
  link: OnChainLink;
  toml?: string;
  txt?: string[];
  now: number;
  expected: VerifyOutcome;
}

function loadFixtures(): Fixture[] {
  const fixturePath = path.join(__dirname, 'fixtures', 'link_domains.json');
  const raw = fs.readFileSync(fixturePath, 'utf8');
  return JSON.parse(raw) as Fixture[];
}

async function runFixtureTests(): Promise<void> {
  const fixtures = loadFixtures();
  let failures = 0;
  for (const fixture of fixtures) {
    const result = await verifyLink(fixture.link, {
      now: fixture.now,
      fetchToml: async () => fixture.toml ?? null,
      resolveTxt: async () => fixture.txt ?? [],
    });
    if (result.outcome !== fixture.expected) {
      failures++;
      process.stderr.write(
        `FAIL ${fixture.name}: expected ${fixture.expected}, got ${result.outcome} (${result.reason})\n`,
      );
    } else {
      process.stdout.write(`ok   ${fixture.name}: ${result.outcome}\n`);
    }
  }
  if (failures > 0) {
    process.stderr.write(`${failures} fixture(s) failed\n`);
    process.exitCode = 1;
  } else {
    process.stdout.write(`${fixtures.length} fixture(s) passed\n`);
  }
}

if (require.main === module) {
  const argv = process.argv.slice(2);
  if (argv[0] === '--test') {
    runFixtureTests().catch((err) => {
      process.stderr.write(`${err instanceof Error ? err.message : String(err)}\n`);
      process.exitCode = 1;
    });
  } else {
    main().catch((err) => {
      process.stderr.write(`${err instanceof Error ? err.message : String(err)}\n`);
      process.exitCode = 1;
    });
  }
}