# Rust migration (in progress)

This is the first agent-side implementation, not a feature-complete hub replacement.
The root Dockerfile and compose deployment continue to run the original Python
implementation until feature parity and resource validation are established.

Build agent image: `docker build -t smotritel:rust-agent rust`.
Run it via the existing compose configuration using an override that changes
`build.context` to `./rust`, with MODE=agent, the same private agent token,
host mounts and network policy. Do not use the Rust image for MODE=hub yet.

Implemented: authenticated v1/legacy API, local Linux metrics, Docker list,
logs/restart, Fail2Ban socket commands, basic agent YAML/env settings. Docker
logs and JSON responses have explicit size bounds; oversize responses return
errors rather than consuming unbounded RAM. Host root disk is measured via
/hostfs. The self-restart guard resolves the container identity before acting.

Pending: Telegram and Discord hub, remote targets, persistent SQLite selection
and audit, node alerts, hourly reporting, UI parity, integration and memory
measurements, lockfile, final root Docker/compose migration. No claim of
compilation or resource compliance until the checks run on a Linux Docker host.

Budgets (working-set measurement using cgroup v2 memory.current minus
inactive_file, plus process RSS as a secondary metric): at most 10 MiB idle,
20 MiB during report generation and delivery. A hard Docker limit is not proof
of compliance. Test both modes and enabled frontend combinations.
