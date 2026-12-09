# Releasing

A release ships the `deadhead` binary for every target in `dist-workspace.toml`, publishes
every crate but `xtask` to crates.io, and uploads wheels to PyPI. Nothing here runs until a
version tag is pushed.

## Before the first release

- Create the GitHub repository and check that `repository` in the workspace `Cargo.toml`
  names it. `dist` writes that URL into the release manifest.
- Publish 0.1.0 to crates.io by hand, since trusted publishing needs the crates to exist:
  `cargo login`, then `cargo publish --workspace`. Then add this repository's `crates.yml`
  workflow and its `crates-io` environment as a trusted publisher on each crate's settings
  page.
- On PyPI, add a pending trusted publisher for the `deadhead` project: this repository, the
  `pypi.yml` workflow and the `pypi` environment. The first tagged upload creates the
  project.
- Create the `crates-io` and `pypi` environments in the repository settings. Requiring a
  reviewer on them makes each upload wait for approval.
- Pick installers, if any. `installers = []` ships archives alone; `dist init` can add shell,
  PowerShell or Homebrew installers later.

## Cutting a release

1. Bump `version` under `[workspace.package]` in `Cargo.toml`, and the `version` of each
   `deadhead-*` entry under `[workspace.dependencies]` with it. Every crate inherits the
   first, and `dist` releases the packages whose version matches the tag.
   Rename `## [Unreleased]` in `CHANGELOG.md` to the version, for example `## [0.2.0]`, and
   open a fresh `## [Unreleased]` above it. `dist` copies that version's section into the
   release notes.
2. Run the CI gates locally: `cargo fmt --all --check`, `cargo xtask docs`,
   `cargo clippy --workspace --all-targets -- -D warnings` and `cargo nextest run --workspace`.
3. Run `dist plan` and read the artifact list. It needs no network.
4. Optionally run `dist build --artifacts=local` to build the host's archives under
   `target/distrib/`.
5. Commit the bump, then tag it with the version, for example `git tag v0.2.0`.
6. Push the commit and the tag. The `Release` workflow builds every target on a native
   runner, then creates the GitHub release with the archives and checksums. The
   `crates.io` workflow publishes the crates in dependency order, and the `PyPI` workflow
   builds a wheel per target plus an sdist and uploads them.

Running the `PyPI` workflow by hand builds every wheel without uploading, which checks the
wheels before a tag.

A pull request runs only the `plan` job of that workflow. A push to a branch runs none of it.

## Changing the dist configuration

`dist generate` writes `.github/workflows/release.yml` from `dist-workspace.toml` and the
`[package.metadata.dist]` tables. Edit those, then run it. A hand edit to the workflow fails
`dist plan`, in CI and locally. `[dist.github-action-commits]` pins each action to a commit
SHA, as `ci.yml` does.

## Targets

| Target | Runner |
| --- | --- |
| `aarch64-apple-darwin` | `macos-latest` |
| `x86_64-apple-darwin` | `macos-15-intel` |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` |
| `x86_64-unknown-linux-musl` | `ubuntu-latest` |
| `aarch64-unknown-linux-musl` | `ubuntu-24.04-arm` |
| `x86_64-pc-windows-msvc` | `windows-latest` |

Each target builds natively on its own runner, so the release never cross-compiles. The
`[dist.github-custom-runners]` table in `dist-workspace.toml` assigns them.

A gnu binary needs at least the glibc of the runner that built it: 2.39 on `ubuntu-24.04-arm`,
and whatever image `ubuntu-latest` names at release time. dist has no setting that lowers that
floor for a native build. The musl binaries run on any Linux.

## Local cross-build check

[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) builds the Linux targets from a
Mac, which catches a vendored C dependency that fails on one of them before CI does. It needs
`zig` on `PATH` and the targets installed with `rustup target add`:

```bash
cargo install cargo-zigbuild --locked
cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.17 -p deadhead
cargo zigbuild --release --locked --target aarch64-unknown-linux-musl -p deadhead
```

The `.2.17` suffix links against glibc 2.17 and checks that the code needs nothing newer.
It is a smoke check only; the release archives come from the CI runners. zigbuild cannot
target MSVC, so the Windows build is checked in CI alone.
