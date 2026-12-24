# Working on Rostod

## Branches

Always work in a **version branch**: `0.1.0`, `0.2.0`, and so on, named for the
version it will release. If none exists, create one from `main` and work there.
Release tags are the same number with a `v` in front (`v0.1.0`).

`main` is the integration branch. `release` is the branch that builds a release;
create it if it doesn't exist yet.

## Commits

No AI attribution: no `Co-Authored-By` trailer, no "Generated with" line, no
mention of the assistant in the message.

## "Release to GitHub"

When the user says **"release to GitHub"**, do all of this, in order. No review
step: publish as soon as the build is good and signed.

1. **Commit** any uncommitted work (everything, not a selection), with a message
   in the repo's style.
2. **Push** the commit to `origin`.
3. **Merge** the version branch into `main` with a plain `git merge` (a
   fast-forward when the branch is ahead), and push `main`.
4. **Push `main` to `release`**, creating the branch if it isn't there yet. This
   is the trigger: pushing to `release` runs `.github/workflows/release.yml`,
   which checks, tests, builds the MSI and portable zip, and creates (or
   updates) a *draft* release tagged `v<version>` for `rostod-app`'s version.
5. **Wait** for that run to finish: `gh run list --workflow release.yml --limit 1`,
   then `gh run watch <id>`. Do not publish a run that failed.
6. **Have the user sign it.** Installed copies update only from a release whose
   checksums are signed with the maintainer's key, and the passphrase is the
   user's to type. Stop and ask them to run `./tools/sign-release.ps1` (it signs
   the draft's `SHA256SUMS.txt` and uploads `SHA256SUMS.txt.minisig`). Wait until
   `gh release view v<version> --json assets` lists `SHA256SUMS.txt.minisig`.
7. **Publish** the draft, without editing or reviewing it:
   `gh release edit v<version> --draft=false`.
8. **Create the next version branch** from `main` — the next minor, e.g. `0.2.0`
   after `0.1.0` — **switch to it**, and push it.
9. **Bump the app version** to that number: `version` in `[workspace.package]` in
   the root `Cargo.toml`; all three crates inherit it. Refresh `Cargo.lock` so the
   bump lands there too (`cargo metadata --format-version 1 > /dev/null`), then
   commit and push the bump.
10. **Delete the previous version branch**, locally and on `origin`, once its work
   is in `main`.

Release notes to know:

- Versions rise by one minor step each release: 0.1.0, 0.2.0, 0.3.0, and so on.
- The version is read from `rostod-app` via `cargo metadata`; nothing else
  hard-codes it. The WiX installer strips any `-rc.1` suffix, because MSI
  versions are numbers only.
- The draft job refuses to touch a tag that is already published, or a tag that
  exists on another commit. Raising the version is the only way forward.
- Releases are Windows x64 only. The MSI is not Authenticode-signed; the
  checksum file is signed with minisign (`tools/sign-release.ps1`). The public key is
  `crates/rostod-windows/src/updates/update-key.pub`; the private key is
  `%USERPROFILE%\.minisign\rostod.key`, never in the repository or CI. The first time,
  `./tools/sign-release.ps1 -Init` makes the pair; commit the public key.

## Checks

Before a pull request: `cargo test --workspace`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo fmt --all --check`.
