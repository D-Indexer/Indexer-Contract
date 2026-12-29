# npm bindings releases

The generated TypeScript bindings are published as `@d-indexer/folder-contract` from the release
workflow with npm provenance. Package versions follow the Git release tag and must use semver;
interface, event, or storage breaks require a major version. Consumers can override network and
contract IDs through their deployment configuration rather than relying on package defaults.
