# One-time PhotoCraft 0.24.0 Flatpak OCI promotion

This workflow consumes only the staged OCI artifacts from release run 47528703633
at f5957d6ba1d83a3e340bc9696df325e22876cf2d. It does not rebuild, sign, publish a
GitHub release, change Docker Hub, or deploy the website.

After the release team reviews and installs the workflow on the protected
`release` ref through normal change control, use the authorized `FredApps` account for dispatch and any rerun, with the exact
inputs `oci_draft_id: "470496413"` and `oci_publish: false` for verification. Confirm both platform
digests and package smoke results. Then change only `oci_publish` to `true`. Inspect
both version and stable tags and verify the public Flatpak index and lookaside
before announcing distribution. If one tag update fails after another succeeds,
keep the GitHub release unpublished; inspect the tags and rerun only this exact
promotion after fixing the failure. There is no cross-architecture registry
transaction and no automatic rollback.

GitHub requires the manual workflow on the default branch and at the dispatch
ref. Merging this PR to main alone does not install it on the protected
release ref. Do not cherry-pick the entire PR. On the protected release branch,
install only these paths, which the release push filter ignores:

- `.github/workflows/release.yml`, retaining the frozen producer pin and inputs
- `packaging/linux/promote-024-oci.py`
- `packaging/linux/promote-024-oci-tests.py`
- `packaging/nightly-release-tests.py`, only the closure fixture for both pinned callers

Keep this runbook, `packaging/nightly-tests.py` and `sonar-project.properties`
on main only. Do not change the release ref, its protections, or environment
rules to run it without a separate reviewed rollout decision. The signed
draft and eventual tag must still point to the frozen build commit above.
