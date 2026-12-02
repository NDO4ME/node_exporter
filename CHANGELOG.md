# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
the project adheres to [Semantic Versioning](https://semver.org/).

## [1.0.1]

### Added
- GitHub Actions: CI (format, clippy, tests, static musl build and smoke test)
  and a tag-driven release workflow publishing the static binary, a tarball
  and `SHA256SUMS`.
- Dependabot configuration for Cargo and GitHub Actions.

### Changed
- Source is `rustfmt`-formatted and clean under `clippy -D warnings`.

### Fixed
- Concurrent connections are capped (64); excess connections are dropped
  instead of spawning unbounded threads. Handler threads use a small stack.
- A failed thread spawn no longer aborts the process.
- Logging no longer panics when stdout is closed or a pipe is broken.
- `accept()` errors (e.g. file-descriptor exhaustion) back off instead of
  spinning the CPU.

## [1.0.0]

- Initial release: stateless `/proc` and `/sys` metrics (CPU, memory, disk,
  load) as JSON, IPv4 IP/CIDR allowlist, root-optional operation, systemd
  install / update / uninstall lifecycle, client I/O timeouts, static musl
  binary.

[1.0.1]: https://github.com/NDO4ME/node_exporter/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/NDO4ME/node_exporter/releases/tag/v1.0.0
