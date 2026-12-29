// Runs fixtures/validation-vectors.json against the built JS package.
// Usage: node crates/folder-validation-js/tests/vectors.cjs <pkg-dir>
// where <pkg-dir> was built with the `nodejs` wasm-bindgen target.
const assert = require("node:assert/strict");
const path = require("node:path");

const pkg = require(path.resolve(process.argv[2], "folder_validation_js.js"));
const vectors = require("../../../fixtures/validation-vectors.json");

const validators = {
  folder: [pkg.isValidFolderName, pkg.checkFolderName],
  cid: [pkg.isValidCid, pkg.checkCid],
  uri: [pkg.isValidMetadataUri, pkg.checkMetadataUri],
};

let checked = 0;
for (const vector of vectors) {
  // Template IDs are integers, checked by the contract only.
  if (vector.kind === "template_id") continue;
  const [isValid, check] = validators[vector.kind];
  const label = JSON.stringify(vector);
  assert.equal(check(vector.input) ?? "ok", vector.reason, label);
  assert.equal(isValid(vector.input), vector.reason === "ok", label);
  checked += 1;
}
assert.ok(checked > 0, "no vectors were checked");
console.log(`${checked} vectors passed`);
