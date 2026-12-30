.PHONY: econ-sim econ-check errors-json errors-lock readme readme-check sdk-compat sdk-guard lockfile-check build-js help fmt fmt-check cargo-check clippy test build-wasm build-optimized optimize-wasm wasm-hash script-check snapshot-list check clean docker-build wasm-hash-file repro-wasm ttl-coverage perf-budget auth-matrix auth-matrix-check auth-matrix-test events-schema events-schema-check

STELLAR_CLI_VERSION ?= 28.1.0
WASM_OUT_DIR := target/stellar
OPTIMIZED_WASM := $(WASM_OUT_DIR)/indexer_contract.wasm
DOCKER_WASM := target/docker/indexer_contract.wasm
# Where the reproducibility matrix writes the sha256 of the optimized wasm.
WASM_HASH_FILE ?= $(WASM_OUT_DIR)/indexer_contract.wasm.sha256
# Optional checkout path used by the reproducibility matrix (defaults to the
# current directory). Kept separate from the build so CI can build from a
# different path without touching the source tree.
REPRO_CHECKOUT ?= .

help:
	@echo "Available targets:"
	@echo "  fmt           Format Rust sources"
	@echo "  fmt-check     Check Rust formatting"
	@echo "  cargo-check   Type-check the contract"
	@echo "  clippy        Run clippy with warnings denied"
	@echo "  test          Run unit tests"
	@echo "  build-wasm    Build release WASM with Stellar CLI (unoptimized)"
	@echo "  build-optimized Build optimized WASM with Stellar CLI -> $(OPTIMIZED_WASM)"
	@echo "  wasm-hash     Print the sha256 (on-chain wasm hash) of the optimized WASM"
	@echo "  wasm-hash-file Write the sha256 of the optimized WASM to $(WASM_HASH_FILE)"
	@echo "  repro-wasm    Build the optimized WASM from REPRO_CHECKOUT and record its hash"
	@echo "  verify-deployment Verify a deployment's source commit and wasm hash (NETWORK=testnet)"
	@echo "  ttl-coverage  Run the persistent-key TTL coverage test"
	@echo "  perf-budget   Run the max-fill read budget tests"
	@echo "  script-check  Validate scripts, errors.json and README table drift"
	@echo "  errors-json   Regenerate errors.json from src/errors.rs"
	@echo "  errors-lock   Verify errors.lock.json is append-only and matches errors.json"
	@echo "  readme        Regenerate the README function and error tables"
	@echo "  readme-check  Fail when the README tables are stale"
	@echo "  sdk-compat    SDK upgrade compatibility report vs origin/main"
	@echo "  sdk-guard     Fail if cargo metadata resolves more than one soroban-sdk version"
	@echo "  lockfile-check Fail if Cargo.lock is out of date with the workspace manifests"
	@echo "  build-js      Build folder-validation-js for wasm32-unknown-unknown"
	@echo "  econ-sim      Re-run the economic parameter sweeps and docs/ECONOMICS.md tables"
	@echo "  econ-check    Test the economic simulator and fail when its results are stale"
	@echo "  snapshot-list List tracked Soroban auth snapshots"
	@echo "  auth-matrix   Regenerate the generated auth matrix tests from docs/functions.meta.yaml"
	@echo "  auth-matrix-check Fail when docs/functions.meta.yaml is missing an exported function or the generated tests are stale"
	@echo "  auth-matrix-test Run the generated auth matrix tests"
	@echo "  events-schema Regenerate events.schema.json from the contract sources"
	@echo "  events-schema-check Fail when events.schema.json is stale"
	@echo "  mutants       Run cargo-mutants with mutants.toml"
	@echo "  check         Run local pre-PR gates"
	@echo "  docker-build  Build optimized WASM in the pinned container -> $(DOCKER_WASM)"
	@echo "  clean         Remove Cargo build artifacts"
	@echo "  dev           Start a local network, deploy and seed DEV_USERS (default 25) users"
	@echo "  dev-verify    Verify the seeded local state through reads"
	@echo "  dev-down      Stop the local network and remove deployments/local.json"

fmt:
	cargo fmt

fmt-check:
	cargo fmt -- --check

cargo-check:
	cargo check --locked

clippy:
	cargo clippy --workspace --all-targets --locked -- -D warnings

kani-mutants:
	./scripts/kani-seeded-mutants.sh

test:
	cargo test --workspace --locked

nextest:
	@if command -v cargo-nextest >/dev/null 2>&1; then cargo nextest run --workspace --profile ci; else cargo test --workspace --locked; fi

# soroban-sdk >= 26 only builds wasm through the Stellar CLI.
# The JS binding crate targets wasm32-unknown-unknown and is excluded from the
# workspace, so it is never compiled into the contract wasm.
build-wasm:
	@command -v stellar >/dev/null || { echo "stellar CLI not found (expected $(STELLAR_CLI_VERSION))" >&2; exit 1; }
	# SEP-0055 revision 0.4.1 (Updated 2025-03-12): deterministic source metadata.
	stellar contract build --locked --meta source_repo=github:D-Indexer/Indexer-Contract --out-dir $(WASM_OUT_DIR)

build-optimized:
	@command -v stellar >/dev/null || { echo "stellar CLI not found (expected $(STELLAR_CLI_VERSION))" >&2; exit 1; }
	# SEP-0055 revision 0.4.1 (Updated 2025-03-12): deterministic source metadata.
	stellar contract build --locked --optimize --meta source_repo=github:D-Indexer/Indexer-Contract --out-dir $(WASM_OUT_DIR)
	@sha256sum $(OPTIMIZED_WASM)

# E2E-only build: shrinks commit-reveal, recovery and admin-timelock delays so
# the TypeScript suite does not have to wait days. NEVER release this wasm;
# release.yml and a compile_error guard reject the feature in release builds.
build-e2e:
	@command -v stellar >/dev/null || { echo "stellar CLI not found (expected $(STELLAR_CLI_VERSION))" >&2; exit 1; }
	stellar contract build --locked --features testing-short-delays --meta source_repo=github:D-Indexer/Indexer-Contract --out-dir $(WASM_OUT_DIR)

# Dedicated build path for the JS binding crate (wasm32-unknown-unknown).
build-js:
	cargo build -p folder-validation-js --target wasm32-unknown-unknown --locked

# Kept for backwards compatibility with older docs.
optimize-wasm: build-optimized

wasm-hash: build-optimized
	@sha256sum $(OPTIMIZED_WASM) | cut -d' ' -f1

# Record the optimized wasm hash in a file so CI jobs can compare it across
# runners, toolchains and checkout paths.
wasm-hash-file: build-optimized
	@sha256sum $(OPTIMIZED_WASM) | cut -d' ' -f1 > $(WASM_HASH_FILE)
	@cat $(WASM_HASH_FILE)

# Reproducibility matrix entry point: build the optimized wasm from
# REPRO_CHECKOUT (which may be a different path than the current directory)
# and write its hash to WASM_HASH_FILE.
repro-wasm:
	@test -d "$(REPRO_CHECKOUT)" || { echo "REPRO_CHECKOUT '$(REPRO_CHECKOUT)' is not a directory" >&2; exit 1; }
	$(MAKE) -C "$(REPRO_CHECKOUT)" build-optimized WASM_OUT_DIR="$(abspath $(WASM_OUT_DIR))"
	@sha256sum "$(abspath $(WASM_OUT_DIR))/indexer_contract.wasm" | cut -d' ' -f1 > "$(WASM_HASH_FILE)"
	@cat "$(WASM_HASH_FILE)"

# Persistent-key TTL coverage: every persistent DataKey must have an extension
# path or an allowlist entry (see docs/STORAGE.md).
ttl-coverage:
	cargo test --locked --test ttl_coverage -- --nocapture

# Worst-case resource budgets for every collection read at maximum fill.
perf-budget:
	cargo test --locked --test perf_budget -- --nocapture

verify-deployment:
	@./scripts/verify-deployment.sh "$(NETWORK)"

script-check:
	@for f in scripts/*.sh; do bash -n "$$f" || exit 1; done
	./scripts/test_smoke_guard.sh
	python3 scripts/test_errors_json.py
	python3 scripts/errors_json.py --check
	python3 scripts/gen_readme_tables.py --check
python3 scripts/gen_validation_vectors.py --check scripts/auth_matrix.py scripts/events_schema.py

errors-json:
	python3 scripts/errors_json.py

econ-sim:
	python3 tools/econ-sim/run_sweep.py

econ-check:
	python3 -m unittest discover -s tools/econ-sim/tests
	python3 tools/econ-sim/run_sweep.py --check

errors-lock:
	python3 scripts/errors_json.py --lock --check

readme:
	python3 scripts/gen_readme_tables.py

readme-check:
	python3 scripts/gen_readme_tables.py --check

sdk-compat:
	./scripts/sdk-compat.sh

# Fail when the manifest resolves more than one soroban-sdk version.
# Reuses the version extraction logic from scripts/sdk-compat.sh.
sdk-guard:
	@cargo metadata --locked --format-version 1 > /dev/null
	@versions=$$(cargo metadata --locked --format-version 1 \
		| python3 -c 'import json,sys; d=json.load(sys.stdin); print("\n".join(sorted({p["version"] for p in d["packages"] if p["name"]=="soroban-sdk"})))'); \
	count=$$(printf '%s\n' "$$versions" | grep -c . || true); \
	if [ "$$count" -ne 1 ]; then \
		echo "Expected exactly one soroban-sdk version, found $$count:" >&2; \
		printf '%s\n' "$$versions" >&2; \
		exit 1; \
	fi; \
	echo "soroban-sdk version: $$versions"

# Fail early when Cargo.lock drifts from the workspace manifests.
lockfile-check:
	cargo update --workspace --locked --dry-run

events-schema:
	python3 scripts/events_schema.py

events-schema-check:
	python3 scripts/events_schema.py --check

network-limits: python3 scripts/fetch_network_limits.py --network "$${NETWORK:?set NETWORK=testnet or mainnet}" --rpc "$${RPC_URL:?set RPC_URL}" # Regenerate the generated auth matrix tests from docs/functions.meta.yaml. auth-matrix: scripts/auth_matrix.py Fail when an exported function has no meta entry drift. auth-matrix-check: --check Run only tests. auth-matrix-test: cargo test --locked auth_matrix
preflight-test:
	./scripts/tests/test-mainnet-preflight.sh

snapshot-list:
	@find test_snapshots -type f | sort

# Regenerate the tracked auth snapshots from the current test suite.
snapshots:
	@rm -rf test_snapshots
	cargo test --locked
	@find test_snapshots -type f | sort

# Fail when `cargo test` rewrote any tracked auth snapshot.
snapshot-check:
	@git diff --exit-code -- test_snapshots/ || { \
		echo "Stale auth snapshots (run 'make snapshots' and commit):" >&2; \
		git diff --name-only -- test_snapshots/ >&2; \
		exit 1; \
	}

check: fmt-check cargo-check clippy test snapshot-check build-wasm script-check sdk-guard lockfile-check errors-lock econ-check ttl-coverage perf-budget auth-matrix-check events-schema-check

# Reproducible build in the pinned linux/amd64 image (see Dockerfile).
docker-build:
	DOCKER_BUILDKIT=1 docker build --platform linux/amd64 --target artifact --output type=local,dest=target/docker .
	@sha256sum $(DOCKER_WASM)

clean:
	cargo clean

dev:
	SCENARIO="$${SCENARIO:-all}" ./scripts/dev.sh up

dev-verify:
	./scripts/dev.sh verify

dev-down:
	./scripts/dev.sh down
