# Changelog

All notable changes to this repository are documented here. Spine is
source-available (see LICENSE), not open source.

## [0.2.0] - 2026-12-16

First tagged release.

- Nerve CLI v0.2.0 Windows x64 binary published as a GitHub release asset
  (`nerve-windows-x86_64.exe`). Linux/macOS assets are built by
  `.github/workflows/release-nerve.yml` on `v*` tag pushes but were not
  attached to this release; build from source on those platforms.
- Includes the hardened HTTP/TLS/credentials work, repository clone, and
  hashing/compression documentation from the tagged commit (`614b9d2`).
- Note: the provenance of the uploaded Windows binary cannot be
  independently verified against the tagged source (reproducible-build
  verification is planned).

## Before 0.2.0

No tagged releases. Development history is on `main`
(previously `origin/main`; see git history).

[0.2.0]: https://github.com/Neutron-0/Spine/releases/tag/v0.2.0