# Scribbler

> Scribbler is a writing and story-planning app in active development. Breaking changes are expected, and updates may make existing projects incompatible.

## Free disk space

Finish any Scribbler builds or tests before running cleanup. From the repository root, preview the paths and sizes, then run the script to delete them.

```sh
./scripts/clean-build-assets.sh --dry-run
./scripts/clean-build-assets.sh
```

Cleanup removes generated Cargo debug and release outputs from the workspace and recognized Scribbler temporary directories. It also removes local Apple Silicon Swift build outputs and the Swift module cache. Source files, packaged apps, tester ZIPs, and verification logs outside the generated directories are preserved. The next build recreates the deleted outputs.

## Windows x64 tester releases

Build on macOS and publish through the local GitHub CLI. No Actions runner is
needed. Prerequisites are Python 3.11+, Git, tar, a Rust toolchain that can build
this checkout, `cargo-xwin`, the installed `x86_64-pc-windows-msvc` Rust target,
and the link tools and cached MSVC CRT/Windows SDK required by cargo-xwin.
Cargo runs offline and needs its locked dependencies cached. Cargo-xwin may
try to download SDK components if its cache is incomplete. Prepare these
prerequisites separately. GitHub release commands also need
`python-dotenv` in the `python3` environment and an authenticated `gh` with
release write access. In the repository root, create a `.env` file with:

```dotenv
SCRIBBLER_RELEASE_REPO=jawight/scribbler
```

Use your target GitHub.com `OWNER/REPO` value. Git ignores this file.

### One-command publication

With Node.js and npm available, run this from the repository root. No npm
dependency installation is needed.

```sh
npm run release:windows
```

The command chooses the next beta version using GitHub tags and releases,
including drafts. A stable Cargo version `X.Y.Z` starts the
`X.Y.(Z+1)-beta.N` series. A beta Cargo version continues its series. It
builds local HEAD, which must already exist in the target repository.
The selected version is applied to Cargo files in the temporary source
snapshot only. The release points to the original source commit, and the ZIP
records the selected version and source commit. The checkout stays unchanged.

This command uploads a draft, verifies its assets, then publishes the
prerelease without prompting. It does not run a Windows smoke test. Use the
separate commands below if you want to smoke-test the exact ZIP before publishing.

### Separate commands

Build a reviewed commit already available in the target repository. The script
archives that Git snapshot into temporary storage and builds there. Local edits
and untracked files are excluded. Set the desired version in `Cargo.toml` and
update `Cargo.lock` before selecting the commit. The release tag is the Cargo
version prefixed with `v`. Use a fresh version for each tester build.

```sh
python3 scripts/windows-tester-release.py build \
  --ref FULL_COMMIT_SHA --output .build/tester-v0.1.1-beta.1
```

The new output directory contains an unsigned portable ZIP and its SHA-256
checksum. The ZIP includes the executable, notices, and commit metadata.
Smoke-test the exact checksum-verified ZIP on Windows x64. Extract it, launch
Scribbler, create and reopen a disposable project, and run Compile. Record the
Windows version, ZIP checksum, and result. Check SmartScreen and missing DLL
behavior on a clean tester-like system. A successful cross-build does not
verify any of these checks.

Use the tag printed by the build.

```sh
python3 scripts/windows-tester-release.py draft \
  --tag v0.1.1-beta.1 \
  --artifacts .build/tester-v0.1.1-beta.1
```

Review the draft in GitHub. Run publication separately after
the Windows smoke test passes. Publication verifies the draft's commit and GitHub asset digests against your local files.

```sh
python3 scripts/windows-tester-release.py publish \
  --tag v0.1.1-beta.1 \
  --artifacts .build/tester-v0.1.1-beta.1
```

Both commands reject an existing remote tag. GitHub creates the tag when the
draft is published. Draft creation also rejects an existing release for that
tag. If an upload fails after GitHub creates the draft, inspect the partial
draft in GitHub before retrying. Coordinate one operator per tag and leave
the local artifacts and draft assets untouched during publication. Keep GitHub
credentials in the CLI's credential store. Published prereleases in public
repositories are public. Testers need read access to download private releases.

## License

Scribbler is dual-licensed under [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option. See [NOTICE](NOTICE) for the
license scope and bundled third-party material.
