# Smotritel Rust runtime

Version: **0.3.0** (Rust 2021). Rust became the default on `main` with [PR #2](https://github.com/cyberianin/smotritel/pull/2). The root Dockerfile builds the native binary with Rust 1.85 and runs it on Debian Bookworm Slim. Python is not a production dependency; the legacy Python sources and test suite remain as historical reference. See the [main README](../README.md) for deployment/configuration and the [changelog](../CHANGELOG.md) for release history.

## Runtime architecture

The runtime supports standalone HTTP agents, a local or multi-server hub, Telegram, Discord, and combined Telegram/Discord operation. `runtime.rs` coordinates frontend polling and scheduled reports; `hub.rs` manages targets, persistent SQLite state, auditing and alert state. `main.rs` exposes the authenticated agent API. `monitor.rs`, `docker.rs` and `fail2ban.rs` implement host operations, including direct Unix socket access for Docker and Fail2Ban. Telegram status, scheduled reports and logs use native Rich Messages; Discord uses its Gateway and interaction API.

Existing environment keys, legacy Telegram aliases, versioned and unversioned API routes, and existing SQLite table names are retained. The hub uses SQLite WAL mode with a bounded page-cache setting. Preserve the existing database volume and take a consistent backup before upgrading; do not assume every possible historical database has been tested. Agent authentication compares the full Bearer header in constant time for equal-length inputs. HTTP responses, JSON request bodies and configuration have explicit bounds.

## Deployment and rollback

Production: use `docker-compose.yml` plus `compose.ghcr.yml`:

```bash
docker compose -f docker-compose.yml -f compose.ghcr.yml pull
docker compose -f docker-compose.yml -f compose.ghcr.yml up -d --no-build
```

The registry override selects `ghcr.io/cyberianin/smotritel:latest` unless `SMOTRITEL_IMAGE` is specified; pin a verified SHA tag or digest for controlled upgrades and rollback. Preserve the existing .env, Compose project name, host mounts and named SQLite volume. YAML is not mounted by the base Compose file: use the explicit mount described in the main README when needed. The current root Dockerfile no longer builds Python; a Python rollback requires an explicitly saved compatible image or the pre-migration revision and, if necessary, a compatible data backup.

The optional local-build overrides select a runtime mode and use `rust/Dockerfile`:

```bash
docker compose -f docker-compose.yml -f compose.rust-agent.yml up -d --build
docker compose -f docker-compose.yml -f compose.rust-hub.yml up -d --build
```

Run only the command appropriate to the host. Both overrides and the registry override set a 32 MiB container memory limit with no extra swap. The base Compose file alone does not impose that limit. A hard cap is not a performance measurement.

## Build and verification

Run the same build and smoke commands as CI from the repository root:

```bash
docker build --target build -t smotritel-rust-build .
docker run --rm smotritel-rust-build cargo test --release
docker build -t smotritel-rust-agent .
bash rust/tests/agent-smoke.sh smotritel-rust-agent
bash rust/tests/hub-smoke.sh smotritel-rust-agent
```

The agent smoke suite exercises Bearer authorization, legacy and v1 status, health, Docker listing, self-restart prevention and invalid unban requests. The Telegram fixture runs an isolated loopback HTTPS Bot API with a temporary CA and dummy credentials; it checks authorization, native Rich Messages, manual status and scheduled reports, without contacting Telegram. `TELEGRAM_API_BASE` accepts the official endpoint or explicit loopback HTTPS; `SMOTRITEL_LOOPBACK_CA_FILE` applies to the loopback HTTPS fixture. `MONITOR_INTERVAL_SECONDS` optionally overrides the report interval.

The agent and isolated Telegram hub must each meet a peak working set of **10 MiB idle / 20 MiB active** in the smoke tests, calculated as max(0, cgroup v2 memory.current − inactive_file). CI uploads `rust-memory.tsv`, `rust-hub-memory.tsv` and `rust-hub-events.jsonl` for inspection. These short tests do not establish production latency, long-running memory stability, actual Telegram/Discord service behavior, combined-mode memory or full Python feature parity. The repository currently has no committed Cargo.lock, so dependency resolution is not fully reproducible; do not treat a successful build as a locked dependency build.

## Container publication

CI/CD runs on pushes and pull requests targeting `main` and `rust` and on manual dispatch. The verification job builds and tests the root Rust image. On successful non-PR runs on `main`, the exact tested image is exported to a separate publishing job and pushed as:

- `ghcr.io/cyberianin/smotritel:latest`
- `ghcr.io/cyberianin/smotritel:sha-<full-commit-sha>`

The runner produces Linux/amd64 images. No images are published from the Rust branch or pull requests. GHCR access depends on package visibility and permissions. Production deployment is manual; CI does not SSH into hosts.
