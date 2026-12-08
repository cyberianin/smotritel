# Changelog

Notable runtime, deployment and compatibility changes are recorded here. Versions refer to the package manifests, not necessarily Git tags or GitHub Releases. Historical entries are reconstructed from the repository history.

## 0.3.0 — 2026-12-07

Rust runtime migration merged into main in [PR #2](https://github.com/cyberianin/smotritel/pull/2).

### Added

- Native Rust agent with authenticated v1 HTTP API and legacy route compatibility, Linux host monitoring, Docker and Fail2Ban socket operations.
- Rust hub with local and remote targets, persistent selections and node health, SQLite audit events, scheduled reports and availability alerts.
- Telegram long polling, native Rich Messages for status tables, reports and logs, and Discord Gateway integration; both frontends can operate in a single hub.
- Bounded configuration and HTTP payload handling, authorization checks and self-restart protection.
- Agent and isolated Telegram TLS smoke tests with cgroup v2 working-set acceptance thresholds of 10 MiB idle and 20 MiB active; CI exports measurements.
- Main-only GHCR publication of the exact verified Linux/amd64 image, tagged `latest` and `sha-<full-commit-sha>`, and registry deployment override.

### Changed

- Default Docker build and entrypoint switched from Python 3.11 to a native Rust binary on Debian Bookworm Slim.
- Release profile uses size optimization, LTO, one codegen unit and stripped symbols.
- Existing environment settings, legacy Telegram aliases, API paths and SQLite table names retained; YAML remains optional and must be mounted explicitly with Compose.
- Registry and mode-specific Compose overrides impose a 32 MiB ceiling without additional swap; the base file alone is uncapped.

### Known limitations

- Smoke-test budgets are not production memory guarantees. Live frontend validation, combined-mode memory, prolonged workload, and complete legacy feature parity are not established by these checks.
- Cargo.lock is not committed; dependency resolution is not fully reproducible.
- Python sources remain for reference; rollback to Python requires a compatible pre-migration image or revision and data backup. Automatic production deployment is not provided.

## 0.1.0 — legacy Python runtime

Historical package version recorded in pyproject.toml.

- Python 3.11+ DevOps bot for Telegram and Discord, Linux host status, Docker controls and Fail2Ban integration.
- Added local/multi-server hub and agent modes, authenticated versioned agent API, persistent SQLite hub state and Telegram server controls in subsequent commits before the Rust migration.
- Historical code and tests retained; not the default runtime after 0.3.0.
