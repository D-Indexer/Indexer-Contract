# Release integrity

Release jobs attach a CycloneDX-compatible dependency report and `release-manifest.json`. The
manifest records each asset's SHA-256 and the source commit; consumers should verify both before
using a deployed artifact.
