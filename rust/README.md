# Smotritel Rust migration

The Rust runtime supports agent, Telegram hub, Discord hub and combined hub.
The root Python deployment is retained as a rollback path until validation
passes; the opt-in Compose overrides use the Rust Dockerfile.

For an agent:
`docker compose -f docker-compose.yml -f compose.rust-agent.yml up -d --build`

For a hub:
`docker compose -f docker-compose.yml -f compose.rust-hub.yml up -d --build`

Existing environment variables, API paths and SQLite schema remain supported.
Mount an existing YAML configuration into /app if required. The opt-in overrides
use a 32 MiB safety cap without swap, not the acceptance threshold.

The CI suite checks the agent HTTP contract and memory. The Telegram hub
fixture uses an isolated loopback HTTPS Bot API, a temporary CA and dummy
credentials to test native Rich Messages, authorization, scheduled reports
and working-set limits without contacting Telegram. An explicit
TELEGRAM_API_BASE override is restricted to loopback HTTPS or the default
official endpoint; SMOTRITEL_LOOPBACK_CA_FILE only applies to loopback HTTPS.
MONITOR_INTERVAL_SECONDS optionally overrides the hourly report interval.

Acceptance: <=10 MiB idle and <=20 MiB active working set (cgroup v2
memory.current minus inactive_file). A hard limit or passing a short
synthetic test is not evidence of live Discord/TG reliability. Live frontend
integration, mixed-mode memory, prolonged workload, lockfile and deployment
cutover remain separate release gates.

## Container publication

On main, the CI/CD workflow builds and tests the Rust image, including agent
and Telegram hub memory gates. Only a successful verification job exports the
exact tested image to a separate publishing job. That job publishes it to
`ghcr.io/cyberianin/smotritel:latest` and
`ghcr.io/cyberianin/smotritel:sha-<full-commit-sha>`. Pull requests and the
rust branch never publish images. The default image is Linux/amd64, matching
the CI runner. GHCR access depends on package visibility and permissions.
No automatic deployment to a production host is performed.

For a registry-based installation, preserve the existing environment,
host mounts and named SQLite volume, and use the explicit registry override:
`docker compose -f docker-compose.yml -f compose.ghcr.yml pull`
then
`docker compose -f docker-compose.yml -f compose.ghcr.yml up -d --no-build`.
Set SMOTRITEL_IMAGE to a tested SHA tag or digest to pin or roll back.
