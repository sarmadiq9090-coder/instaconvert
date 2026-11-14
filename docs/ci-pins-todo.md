# CI action pins: still to do

`claude/ci-hygiene` pins every GitHub Action to a full commit SHA (version in a comment), using
the SHAs the other FastKiwi repositories (local-ai-chat, arabic-file-search) already run. Those
pins were made offline, so the actions below, which no other repository uses at this major
version, are still on a tag and carry `# TODO(pin)` in the workflow. Nothing was guessed.

| Workflow line | Action | Why it is open | Known pin elsewhere (a different major) |
|---|---|---|---|
| ci.yml, jobs `static` and `advisories` | `taiki-e/install-action@v2` | not used by any other repository | none |
| ci.yml, job `screenshots` | `actions/setup-node@v4` | the others use v5 and v7 | `a0853c24544627f65ddf259abe73b1d18a591444` v5.0.0, `949feb2413d6458794dcd2491c4babbbce0c15c1` v7.1.0 |
| release.yml, job `publish` | `actions/attest-build-provenance@v2` | the others use v4 | `4d101475d8b20a2381f78447822ac1eab6504dd8` v4.2.2 |

To close each one (online session):

1. Resolve the tag to its commit, for example
   `gh api repos/taiki-e/install-action/commits/v2 --jq .sha` (for an annotated tag, the commit
   it points to, not the tag object).
2. Check the commit is on the action's own default branch or release tag, then write it as
   `uses: owner/action@<40-hex sha> # vX.Y.Z` and remove the `TODO(pin)` comment.
3. Or move to the major the other repositories already pin (setup-node v5, attest v4) after
   reading its release notes: that is a version change, not only a pin, and needs a green run of
   the `screenshots` job (setup-node) or a release dry run (attest).
4. Run `zizmor .github/workflows/`: no `unpinned-uses` must remain. Then delete this file.

Pins taken from the other repositories: `actions/checkout` v4.4.0, `Swatinem/rust-cache` v2.9.3,
`dtolnay/rust-toolchain` stable branch, `actions/upload-artifact` v4.6.2,
`actions/download-artifact` v4.3.0.
