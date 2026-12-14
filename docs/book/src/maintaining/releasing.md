# Releasing

A release ships the `deadhead` binary for every target in `.github/workflows/release.yml` and
uploads wheels to PyPI. Nothing here runs until a version tag is pushed.

## Before the first release

- On PyPI, add a pending trusted publisher for the `deadhead` project: this repository, the
  `pypi.yml` workflow and the `pypi` environment. The first tagged upload creates the
  project.
- Create the `pypi` environment in the repository settings. Requiring a reviewer on it makes
  each upload wait for approval.

## Cutting a release

1. Bump `version` under `[workspace.package]` in `Cargo.toml`. Every crate inherits it. The
   `Release` workflow refuses a tag that does not name the `deadhead` crate's version, and the
   PyPI wheel takes its version from the same crate.
   Rename `## [Unreleased]` in `CHANGELOG.md` to the version, for example `## [0.2.0]`, and
   open a fresh `## [Unreleased]` above it. `.github/release-files.sh` copies that version's
   section into the release notes and fails the release when the section is missing.
2. Run the CI gates locally: `cargo fmt --all --check`, `cargo xtask docs`,
   `cargo clippy --workspace --all-targets -- -D warnings` and `cargo nextest run --workspace`.
3. Optionally run the `Release` workflow by hand on the release branch. It builds every
   archive without publishing.
4. Commit the bump, then tag it with the version, for example `git tag v0.2.0`.
5. Push the commit and the tag. The `Release` workflow builds every target, then creates the GitHub release with the archives and checksums. The `PyPI`
   workflow builds a wheel per target plus an sdist and uploads them.

Running the `PyPI` workflow by hand builds every wheel without uploading, which checks the
wheels before a tag.

Each build job packs its archive with `taiki-e/upload-rust-binary-action` and uploads nothing.
The publish job writes the checksums and creates the release with every archive at once, so a
failed target leaves no partial release.

Before publishing, the smoke jobs in both workflows run every archive and wheel on its own
platform. `.github/smoke-test.sh` checks a fixture and fails unless both a Rust rule and a
Lua rule report, which catches a LuaJIT that built but does not run. The gnu archives also
fail when they need a glibc newer than 2.30. Publishing waits on every smoke job except the
macOS ones, because macOS runners can queue past a job's timeout. A manual run before the
tag shows their result.

## Dependency updates

Dependabot opens one grouped pull request a week for each of the Cargo dependencies, the
actions pinned in the workflows, the cargo-zigbuild and zig pins in
`.github/actions/zig/requirements.txt`, and the toolchain in `rust-toolchain.toml`. Each
waits seven days after an upstream release. `.github/dependabot.yml` holds the configuration.

## Targets

| Target | Runner | Build |
| --- | --- | --- |
| `aarch64-apple-darwin` | `ubuntu-latest` | cargo-zigbuild |
| `x86_64-apple-darwin` | `ubuntu-latest` | cargo-zigbuild |
| `aarch64-unknown-linux-gnu` | `ubuntu-latest` | cargo-zigbuild |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` | cargo-zigbuild |
| `aarch64-unknown-linux-musl` | `ubuntu-latest` | cargo-zigbuild |
| `x86_64-unknown-linux-musl` | `ubuntu-24.04-arm` | cargo-zigbuild |
| `x86_64-pc-windows-msvc` | `windows-latest` | native |

The `build` job's matrix assigns the runners. Every target but Windows cross-compiles on Linux
with cargo-zigbuild. Each musl target builds on the runner of the other architecture. On its
own architecture, LuaJIT's `luajit` executable would link against the host glibc's
`libgcc_eh` and fail. The Windows build stays native because luajit-src builds LuaJIT for
MSVC with `msvcbuild.bat` and `cl.exe`, which no cross-compiler replaces.

The `.github/actions/zig` action runs before each cross-build. It installs pinned
cargo-zigbuild and zig into a venv and sets two variables for LuaJIT's `make -e`, which
luajit-src runs:

- `TARGET_LIBS=-lunwind`, because zig leaves the unwinder out when it links LuaJIT's
  `luajit` executable.
- `TARGET_STRIP=true`, because the host's `strip` cannot read that executable when it targets
  another architecture.

For a macOS target, the action also copies the macOS SDK out of a digest-pinned
cargo-zigbuild image into `SDKROOT`. It sets `TARGET_SYS=Darwin`, because luajit-src names no
target system for macOS and LuaJIT would otherwise build for the Linux host. The `PyPI`
workflow builds its musl and macOS wheels the same way.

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
