# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- GitHub release archives for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`.

### Changed

- The Linux release binaries are cross-compiled with cargo-zigbuild and need glibc 2.30 or later.
- `trivial_wrapper` no longer reports a call whose block or closure holds more than one
  statement, such as a `describe` callback holding a test suite.
- `low_cohesion` no longer scores test files, nor counts them in its percentile baseline.

### Fixed

- A Rust block's label or attribute no longer counts as a statement, so `trivial_wrapper`
  reports a one-call body with an attribute on its call.
- `unreferenced` no longer reports Go `init` functions, package `main`'s `main`, Java
  serialization hooks, or a JUnit test class, nor what those reach.
- A Julia `include(joinpath(@__DIR__, "a", "b.jl"))` now joins the included file, so its
  helpers no longer report as `unreferenced`.
- Two Julia scripts that include one shared file no longer see each other's definitions, so a
  definition only a sibling script's namesake uses reports as `unreferenced`.
- The musllinux wheels no longer print a `libunwind: __unw_add_dynamic_fde` line on every scan.

## [0.1.0] - 2026-12-09

### Added

- Initial release.
