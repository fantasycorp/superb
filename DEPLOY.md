# Releasing Superb

How to release `superb`, `superb-cli` and `tauri-plugin-superb` to
crates.io, at one version, and `@fantasycorp/superb` to npm. Publishing is permanent:
a version number can be yanked but never deleted or reused, so run the
dry run and read it before the real publish.

## One-time setup

1. Create an account at <https://crates.io> and sign in with GitHub.
2. Create an API token at <https://crates.io/me> with the `publish-new` and
   `publish-update` scopes.
3. Log in locally. The token is stored in `~/.cargo/credentials.toml`; never
   commit it.

```bash
cargo login
```

## Each release

Work from a clean checkout of `main`. The repository is
<https://github.com/fantasycorp/superb>; `git remote -v` should show it as
`origin`.

### 1. Check the tree

```bash
git switch main
git pull --ff-only origin main
git status --short        # must print nothing
```

### 2. Run every check

```bash
cargo test --features daw,plugin
cargo test --doc --features daw,plugin,hardware,files
cargo clippy --all-targets --features daw,hardware -- -D warnings
cargo clippy --all-targets --features plugin -- -D warnings
cargo fmt --all -- --check
cargo doc --no-deps --features daw,plugin
```

### 3. Set the version

Pick the version by [SemVer](https://semver.org/); `X.Y.Z` stands for it
below. The last release is the newest `## [x.y.z]` heading in
[CHANGELOG.md](CHANGELOG.md), and `git tag --list 'v*'` lists them all.
Before 1.0, a change that breaks the API raises the middle number. Then:

- Set `version = "X.Y.Z"` in [Cargo.toml](Cargo.toml),
  [crates/superb-cli/Cargo.toml](crates/superb-cli/Cargo.toml) and
  [crates/tauri-plugin-superb/Cargo.toml](crates/tauri-plugin-superb/Cargo.toml),
  and the `superb` version the last two depend on.
- When `packages/react` changed, set `version` in its
  [package.json](packages/react/package.json), which counts on its own. When
  the middle number goes up, `REACT` in
  [crates/superb-cli/src/new.rs](crates/superb-cli/src/new.rs) follows (a
  test checks it).
- In [CHANGELOG.md](CHANGELOG.md), rename `## [Unreleased]` to
  `## [X.Y.Z] - YYYY-MM-DD` and add a fresh empty `## [Unreleased]` above it.
- Run `cargo check` so `Cargo.lock` takes the new version, and again with
  `--manifest-path` for each crate with a lockfile of its own:
  `crates/tauri-plugin-superb`, `examples/tauri` and the three under
  `examples/plugins/`.

### 4. Commit and push

```bash
git commit -am "release: superb X.Y.Z"
git push origin main
```

### 5. Check the package

`cargo publish --dry-run` builds the exact tarball crates.io will receive.
Read the file list before publishing.

```bash
cargo package --list
cargo publish --dry-run --workspace        # superb and superb-cli
(cd packages/react && npm publish --dry-run)
```

`tauri-plugin-superb` needs the new `superb`, so before that is on
crates.io its dry run is pointed at this checkout:

```bash
cd crates/tauri-plugin-superb
cargo publish --dry-run --config 'patch.crates-io.superb.path="../.."'
```

The list should contain `src/`, `examples/`, `tests/`, `README.md`,
`CHANGELOG.md`, the licence files and `Cargo.toml`. It should not contain
`www/`, `docs/`, `scripts/` or `.github/`.

### 6. Publish

In this order: a plugin made by the new CLI needs the other two.

```bash
cargo publish -p superb
(cd packages/react && npm publish)         # builds pkg/ and runs its tests first
cargo publish -p superb-cli
(cd crates/tauri-plugin-superb && cargo publish)
```

A crate appears at <https://crates.io/crates/superb> within a minute or so.

### 7. Tag the release

Tag the release commit of step 4, the one on `main` that was published.
The tag is annotated, named `vX.Y.Z`, with the message `superb X.Y.Z`.

```bash
git tag -a vX.Y.Z -m "superb X.Y.Z"
git push origin vX.Y.Z
```

A pushed tag is not moved afterwards: people and tools that fetched it
keep the old one. If `main` is ever rewritten, the tag stays on the commit
that was published.

### 8. When Hermes changed

`superb setup` downloads a ready-made Hermes on macOS from the GitHub
release `hermes-<first 7 of the revision>`, and takes only the file whose
SHA-256 is in [hermes.sh](crates/superb-cli/src/hermes.sh). When that
file's `REV`, build options or the packaging changed, make a new one, put
the SHA-256 it prints in `hermes.sh`, and upload it before publishing
`superb-cli`:

```bash
scripts/hermes_package.sh
gh release create hermes-a16ff07 --latest=false --title "Hermes a16ff07" \
  --notes "The JavaScript engine superb setup downloads on macOS." \
  target/hermes/hermes-a16ff07-macos-universal.tar.gz
```

Never replace an uploaded file: published versions of `superb-cli` expect
the one they were made with. For a new build of the same revision, change
`NAME` in both scripts.

### 9. Check that it installs

From any directory outside this repo:

```bash
cargo new superb-check && cd superb-check
cargo add superb
cargo check
```

### 10. Update the website

The install line in [www/components/Hero.tsx](www/components/Hero.tsx) is
`cargo add superb` and names no version, so it needs no change. Redeploy
`www/` only if the page itself changed.

## Mistakes

- **Broken release:** `cargo yank --version X.Y.Z superb` stops new projects
  from picking it up. Existing lockfiles still build. Then publish the next
  patch version. Undo a yank with `cargo yank --undo --version X.Y.Z superb`.
- **Wrong files in the tarball:** fix `exclude` in `Cargo.toml`, bump the
  version, and publish again. A published version cannot be replaced.
- **Leaked token:** revoke it at <https://crates.io/me> and run `cargo login`
  again.
