# folder-validation-js

JavaScript/WebAssembly bindings for the `folder-validation` contract.

This crate is a **workspace member** but is built with a **different toolchain and target** than the contract itself:

| Crate | Target | Toolchain |
| --- | --- | --- |
| `folder-validation` (contract) | `wasm32v1-none` | Rust stable, no `wasm-bindgen` |
| `folder-validation-js` (this crate) | `wasm32-unknown-unknown` | `wasm-bindgen` / `wasm-pack` |

Because the two targets are incompatible, the JS crate is **excluded from the contract's `wasm32v1-none` build** and is built in its **own CI job** (see `.github/workflows/contract-ci.yml`). Do not add it to the contract build step.

## Prerequisites

- Rust toolchain with the `wasm32-unknown-unknown` target:

  ```sh
  rustup target add wasm32-unknown-unknown
  ```

- [`wasm-pack`](https://rustwasm.github.io/wasm-pack/) (recommended), or `wasm-bindgen-cli` if you build with plain `cargo`:

  ```sh
  cargo install wasm-pack
  # or
  cargo install wasm-bindgen-cli
  ```

## Building the npm package

### With `wasm-pack` (recommended)

From the repository root:

```sh
wasm-pack build crates/folder-validation-js --target web --out-dir pkg
```

This produces a self-contained npm package in `crates/folder-validation-js/pkg/` containing:

- `folder_validation_js_bg.wasm` — the compiled WebAssembly module
- `folder_validation_js.js` — the JS glue / loader
- `folder_validation_js.d.ts` — TypeScript type definitions
- `package.json` — package metadata for publishing or local linking

Use `--target bundler` instead of `--target web` if you consume the package through a bundler (webpack, Vite, Rollup, etc.):

```sh
wasm-pack build crates/folder-validation-js --target bundler --out-dir pkg
```

### With plain `cargo` + `wasm-bindgen`

If you prefer not to use `wasm-pack`:

```sh
cargo build -p folder-validation-js --target wasm32-unknown-unknown --release
wasm-bindgen \
  --target web \
  --out-dir crates/folder-validation-js/pkg \
  target/wasm32-unknown-unknown/release/folder_validation_js.wasm
```

## Consuming the output

### From a bundler project

Link or install the generated package directory:

```sh
npm install ./crates/folder-validation-js/pkg
```

Then import it in your application:

```js
import init, { validate_folder } from 'folder-validation-js';

await init();
const result = validate_folder(/* ... */);
```

### Directly in the browser (no bundler)

Serve the contents of `pkg/` and load the module with an ES module import:

```html
<script type="module">
  import init, { validate_folder } from './pkg/folder_validation_js.js';

  await init();
  const result = validate_folder(/* ... */);
</script>
```

### In Node.js

Build with `--target nodejs`:

```sh
wasm-pack build crates/folder-validation-js --target nodejs --out-dir pkg
```

Then:

```js
const { validate_folder } = require('./pkg/folder_validation_js.js');
```

## CI

The JS crate is built in a dedicated job in `.github/workflows/contract-ci.yml` that:

1. Installs the `wasm32-unknown-unknown` target and `wasm-pack`.
2. Runs `wasm-pack build crates/folder-validation-js --target web --out-dir pkg`.
3. Uploads the resulting `pkg/` directory as a build artifact.

The contract build job runs separately against `wasm32v1-none` and does **not** compile this crate.

## Lockfile and offline builds

`Cargo.lock` is committed and all workspace commands run with `--locked`. If you change dependencies in this crate, regenerate the lockfile from the repository root:

```sh
cargo update --workspace
```

and commit the updated `Cargo.lock` in the same change. CI runs a lockfile-drift check (`cargo update --workspace --locked --dry-run`) to catch drift early.

To verify the workspace resolves offline once dependencies are fetched:

```sh
cargo check --workspace --locked --offline
```

## License and dependency policy

New dependencies must pass `cargo deny check` (licenses, advisories, and sources) as configured in `deny.toml` at the repository root. Run it locally before opening a PR:

```sh
cargo deny check