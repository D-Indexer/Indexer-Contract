.PHONY: errors-json readme readme-check sdk-compat help fmt fmt-check cargo-check clippy test build-wasm build-optimized optimize-wasm wasm-hash script-check snapshot-list check clean docker-build

STELLAR_CLI_VERSION ?= 28.1.0
WASM_OUT_DIR := target/stellar
OPTIMIZED_WASM := $(WASM_OUT_DIR)/indexer_contract.wasm
DOCKER_WASM := target/docker/indexer_contract.wasm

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
	@echo "  verify-deployment Verify a deployment's source commit and wasm hash (NETWORK=testnet)"
	@echo "  script-check  Validate scripts, errors.json and README table drift"
	@echo "  errors-json   Regenerate errors.json from src/errors.rs"
	@echo "  readme        Regenerate the README function and error tables"
	@echo "  readme-check  Fail when the README tables are stale"
	@echo "  sdk-compat    SDK upgrade compatibility report vs origin/main"
	@echo "  snapshot-list List tracked Soroban auth snapshots"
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

test:
	cargo test --workspace --locked

# soroban-sdk >= 26 only builds wasm through the Stellar CLI.
build-wasm:
	@command -v stellar >/dev/null || { echo "stellar CLI not found (expected $(STELLAR_CLI_VERSION))" >&2; exit 1; }
	# SEP-0055 revision 0.4.1 (Updated 2025-03-12): deterministic source metadata.
	stellar contract build --locked --meta source_repo=github:D-Indexer/Indexer-Contract --out-dir $(WASM_OUT_DIR)

build-optimized:
	@command -v stellar >/dev/null || { echo "stellar CLI not found (expected $(STELLAR_CLI_VERSION))" >&2; exit 1; }
	# SEP-0055 revision 0.4.1 (Updated 2025-03-12): deterministic source metadata.
	stellar contract build --locked --optimize --meta source_repo=github:D-Indexer/Indexer-Contract --out-dir $(WASM_OUT_DIR)
	@sha256sum $(OPTIMIZED_WASM)

# Kept for backwards compatibility with older docs.
optimize-wasm: build-optimized

wasm-hash: build-optimized
	@sha256sum $(OPTIMIZED_WASM) | cut -d' ' -f1

verify-deployment:
	@./scripts/verify-deployment.sh "$(NETWORK)"

script-check:
	@for f in scripts/*.sh; do bash -n "$$f" || exit 1; done
	./scripts/test_smoke_guard.sh
	python3 scripts/test_errors_json.py
	python3 scripts/errors_json.py --check
	python3 scripts/gen_readme_tables.py --check

errors-json:
	python3 scripts/errors_json.py

readme:
	python3 scripts/gen_readme_tables.py

readme-check:
	python3 scripts/gen_readme_tables.py --check

sdk-compat:
	./scripts/sdk-compat.sh

events-schema:
	python3 scripts/events_schema.py

events-schema-check:
	python3 scripts/events_schema.py --check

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

check: fmt-check cargo-check clippy test snapshot-check build-wasm script-check

# Reproducible build in the pinned linux/amd64 image (see Dockerfile).
docker-build:
	DOCKER_BUILDKIT=1 docker build --platform linux/amd64 --target artifact --output type=local,dest=target/docker .
	@sha256sum $(DOCKER_WASM)

clean:
	cargo clean

dev:
	./scripts/dev.sh up

dev-verify:
	./scripts/dev.sh verify

dev-down:
	./scripts/dev.sh down
