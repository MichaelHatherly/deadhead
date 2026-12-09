# Releasing

A release ships the `deadhead` binary for every target in `dist-workspace.toml` and uploads
wheels to PyPI. Nothing here runs until a
version tag is pushed.

## Before the first release

- Create the GitHub repository and check that `repository` in the workspace `Cargo.toml`
  names it. `dist` writes that URL into the release manifest.
- On PyPI, add a pending trusted publisher for the `deadhead` project: this repository, the
  `pypi.yml` workflow and the `pypi` environment. The first tagged upload creates the
  project.
- Create the `pypi` environment in the repository settings. Requiring a reviewer on it makes
  each upload wait for approval.
- Pick installers, if any. `installers = []` ships archives alone; `dist init` can add shell,
  PowerShell or Homebrew installers later.

## Cutting a release

1. Bump `version` under `[workspace.package]` in `Cargo.toml`. Every crate inherits it, and
   `dist` releases the packages whose version matches the tag. The PyPI wheel takes its
   version from the `deadhead` crate.
   Rename `## [Unreleased]` in `CHANGELOG.md` to the version, for example `## [0.2.0]`, and
   open a fresh `## [Unreleased]` above it. `dist` copies that version's section into the
   release notes.
2. Run the CI gates locally: `cargo fmt --all --check`, `cargo xtask docs`,
   `cargo clippy --workspace --all-targets -- -D warnings` and `cargo nextest run --workspace`.
3. Run `dist plan` and read the artifact list. It needs no network.
4. Optionally run `dist build --artifacts=local` to build the host's archives under
   `target/distrib/`.
5. Commit the bump, then tag it with the version, for example `git tag v0.2.0`.
6. Push the commit and the tag. The `Release` workflow builds every target, then creates the GitHub release with the archives and checksums. The `PyPI`
   workflow builds a wheel per target plus an sdist and uploads them.

Running the `PyPI` workflow by hand builds every wheel without uploading, which checks the
wheels before a tag.

A pull request runs only the `plan` job of that workflow. A push to a branch runs none of it.

## Changing the dist configuration

`dist generate` writes `.github/workflows/release.yml` from `dist-workspace.toml` and the
`[package.metadata.dist]` tables. Edit those, then run it. A hand edit to the workflow fails
`dist plan`, in CI and locally. `[dist.github-action-commits]` pins each action to a commit
SHA, as `ci.yml` does.

## Targets

| Target | Runner | Build |
| --- | --- | --- |
| `aarch64-apple-darwin` | `macos-latest` | native |
| `x86_64-apple-darwin` | `macos-15-intel` | native |
| `aarch64-unknown-linux-gnu` | `macos-latest` | cargo-zigbuild |
| `x86_64-unknown-linux-gnu` | `macos-latest` | cargo-zigbuild |
| `aarch64-unknown-linux-musl` | `macos-latest` | cargo-zigbuild |
| `x86_64-unknown-linux-musl` | `macos-latest` | cargo-zigbuild |
| `x86_64-pc-windows-msvc` | `windows-latest` | native |

The `[dist.github-custom-runners]` table in `dist-workspace.toml` assigns the runners. dist
cross-compiles to Linux from macOS with cargo-zigbuild. On a Linux runner it would build the
musl target of the runner's own architecture with Ubuntu's `musl-gcc`, which links LuaJIT's
`luajit` executable against the host glibc's `libgcc_eh` and fails.

`.github/build-setup.yml` runs before each Linux build. It installs pinned cargo-zigbuild and
zig into a venv, and sets `TARGET_LIBS=-lunwind`: zig leaves the unwinder out when it links
LuaJIT's `luajit` executable, and luajit-src runs LuaJIT's `make -e`, which reads the variable.

The gnu binaries need glibc 2.30 or later, set by the symbols they use. The musl binaries
are static.

## Local cross-build check

[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) builds the Linux targets from a
Mac, which catches a vendored C dependency that fails on one of them before CI does. Put `zig`
on `PATH`, add the targets with `rustup target add`, and set `TARGET_LIBS=-lunwind` as the
release build does:

```bash
cargo install cargo-zigbuild --locked
TARGET_LIBS=-lunwind cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu -p deadhead
TARGET_LIBS=-lunwind cargo zigbuild --release --locked --target aarch64-unknown-linux-musl -p deadhead
```

zigbuild cannot target MSVC, so the Windows build is checked in CI alone.
