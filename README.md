# Smotritel

Package version: **0.3.0** (Rust, edition 2021). The Rust runtime is the default on `main` since the [migration merge](https://github.com/cyberianin/smotritel/pull/2). The production image runs a native binary on Debian Bookworm Slim; it does not include Python. The old Python 0.1.0 package is retained for historical reference.

[Changelog](CHANGELOG.md) · [Rust runtime, testing and migration](rust/README.md)

Maintainer: [cyberianin](https://github.com/cyberianin).

Smotritel is a lightweight DevOps control bot for Linux servers.

Runtime modes:

- `hub` - Telegram/Discord frontend for operators.
- `agent` - HTTP API on a remote server, controlled by a hub.

If `hub` has no remote servers configured, it controls the local host directly.

Repository: [cyberianin/smotritel](https://github.com/cyberianin/smotritel.git)

## Features

- Host status: hostname, uptime, CPU, RAM, disk usage, and ping.
- Docker container list with status and uptime.
- Docker container logs.
- Docker container restart, with protection against restarting Smotritel itself.
- Fail2Ban banned IP view and unban actions through the host Unix socket.
- Telegram long polling, Discord Gateway, or both frontends.
- Native Telegram Rich Messages for status, scheduled reports and logs.
- Bounded HTTP responses, request bodies and configuration; release binary optimized for size.
- Single local host mode or multi-server `hub`/`agent` mode.
- Availability alerts when a target becomes unavailable.
- Versioned authenticated agent API under `/v1`.
- SQLite persistence for selections, node health, and audit events.
- `/servers` bot command for node health and latency.

## Architecture

Single server:

```text
Telegram/Discord -> Smotritel hub -> local Docker/Fail2Ban/system
```

Multiple servers:

```text
Telegram/Discord -> Smotritel hub -> Smotritel agent on server 1
                                  -> Smotritel agent on server 2
                                  -> Smotritel agent on server N
```

The server where users talk to the bot runs `MODE=hub`. Each remote server runs `MODE=agent`. The hub calls the agent API with this header:

```http
Authorization: Bearer <API_TOKEN>
```

The Hub uses `GET /v1/health`, `GET /v1/status`, `GET /v1/docker`,
container logs/restart, and Fail2Ban actions under `/v1/fail2ban/...`.
The old unversioned routes remain available for compatibility. Keep agent
ports on a private network such as WireGuard or Tailscale; a Bearer token is
not a replacement for TLS.

## Install

For Linux/amd64 production hosts, use the prebuilt GHCR image. Docker and the Compose plugin are required; neither Rust nor Python is required on the host.

```bash
git clone https://github.com/cyberianin/smotritel.git
cd smotritel
cp .env.example .env
chmod 600 .env
nano .env
docker compose -f docker-compose.yml -f compose.ghcr.yml pull
docker compose -f docker-compose.yml -f compose.ghcr.yml up -d --no-build
docker compose logs -f
```

Set `SMOTRITEL_IMAGE` in the shell or the existing `.env` to an exact tested tag (`ghcr.io/cyberianin/smotritel:sha-<full-commit-sha>`) or digest for repeatable deployment. The default `latest` tag moves after successful main-branch verification and publication.

The GHCR Compose override applies `init: true`, a 32 MiB memory ceiling and an equal memory+swap limit (no additional swap). The CI working-set targets are 10 MiB idle and 20 MiB active for the agent and isolated Telegram hub. These are test acceptance thresholds, not a guarantee for every production workload.

For an existing deployment, preserve the current Compose project name, configuration, tokens, host mounts and named SQLite volume. Back up the database consistently (including WAL state, or use SQLite's backup API) before replacing the container; never run two polling hubs with the same Telegram token.

Update the checkout and registry image:

```bash
git pull --ff-only origin main
docker compose -f docker-compose.yml -f compose.ghcr.yml pull
docker compose -f docker-compose.yml -f compose.ghcr.yml up -d --no-build
docker compose ps
docker compose logs --tail=100 smotritel
```

If `SMOTRITEL_IMAGE` is pinned, change it deliberately before pulling. Roll back by restoring a previously verified image reference and, if needed, a compatible database backup; the current root Dockerfile no longer builds Python. Do not remove the data volume with `down -v`.

Local source builds remain available through `docker compose up -d --build`; use the registry path in production to avoid compilation on small servers.

## Single-Server Setup

Use `MODE=hub` and provide at least one frontend token.

```env
MODE=hub
APP_LANG=ru
SERVER_ID=local
SERVER_NAME=My Server

BOT_TOKEN=telegram-bot-token
BOT_ADMIN_IDS=123456789

DISCORD_BOT_TOKEN=
DISCORD_ADMIN_IDS=
```

Legacy Telegram names are still supported by the code:

```env
TG_BOT_TOKEN=telegram-bot-token
TG_ADMIN_IDS=123456789
```

The preferred Telegram names are `BOT_TOKEN` and `BOT_ADMIN_IDS`.

## Multi-Server Setup

### Agent on each remote server

`.env` on the agent server:

```env
MODE=agent
APP_LANG=ru
SERVER_ID=agent-1
SERVER_NAME=agent-1.example.com
PORT=8799
API_TOKEN=replace-with-long-random-secret
SMOTRITEL_CONTAINER_NAME=Smotritel
F2B_SOCK_PATH=/var/run/fail2ban/fail2ban.sock
DB_PATH=/data/smotritel.sqlite3
```

Start it using the registry deployment in [Install](#install).

The agent listens on `0.0.0.0:8799` by default. Allow access only from the hub's trusted private network address or through a TLS reverse proxy. For example, replace `HUB_PRIVATE_IP` below with the actual private IP before running:

```bash
sudo ufw allow from HUB_PRIVATE_IP to any port 8799 proto tcp
sudo ufw status
```

Check that the agent listens:

```bash
ss -tulpn | grep 8799
```

Test the API from a machine that must reach the agent:

```bash
curl -H "Authorization: Bearer replace-with-long-random-secret" http://SERVER_IP:8799/v1/status
```

Expected shape:

```json
{"ok": true, "data": {...}}
```

`401 Unauthorized` means the agent is reachable, but the token is missing or wrong.

### Hub on the main server

`.env` on the hub server:

```env
MODE=hub
APP_LANG=ru
CONFIG_FILE=smotritel.yml

BOT_TOKEN=telegram-bot-token
BOT_ADMIN_IDS=123456789

DISCORD_BOT_TOKEN=
DISCORD_ADMIN_IDS=
```

`smotritel.yml` on the hub server (keep permissions restrictive):

```yaml
mode: hub
app_lang: ru
monitor_interval_hours: 1

servers:
  - id: agent-1
    name: agent-1.example.com
    url: http://AGENT_1_IP:8799
    token: replace-with-long-random-secret
  - id: agent-2
    name: agent-2.example.com
    url: http://AGENT_2_IP:8799
    token: replace-with-another-secret

alerts:
  enabled: true
  check_interval_seconds: 60
  fast_attempts: 3
  fast_interval_seconds: 60
  slow_interval_seconds: 300
```

The `token` in `smotritel.yml` must match `API_TOKEN` on the matching agent. The base Compose file does not mount YAML configuration automatically. If you use YAML, create `compose.config.yml` beside it:

```yaml
services:
  smotritel:
    volumes:
      - ./smotritel.yml:/app/smotritel.yml:ro
```

Include `-f compose.config.yml` after the other Compose files in every deployment command. With `CONFIG_FILE=smotritel.yml`, the runtime reads it from `/app`. Alternatively, configure all remote targets using `.env`.

## Remote Servers Through `.env`

YAML is usually easier, but the code can also read remote servers from `.env`:

```env
MODE=hub
SERVERS=agent-1,agent-2

SERVER_AGENT_1_NAME=agent-1.example.com
SERVER_AGENT_1_URL=http://AGENT_1_IP:8799
SERVER_AGENT_1_TOKEN=replace-with-long-random-secret

SERVER_AGENT_2_NAME=agent-2.example.com
SERVER_AGENT_2_URL=http://AGENT_2_IP:8799
SERVER_AGENT_2_TOKEN=replace-with-another-secret
```

Safe env key rule: `agent-1` becomes `SERVER_AGENT_1_URL`, `SERVER_AGENT_1_TOKEN`, and `SERVER_AGENT_1_NAME`.

## Caddy

Caddy is optional. The agent already listens on HTTP `PORT`. Use Caddy if you want HTTPS and a domain.

Example `/etc/caddy/Caddyfile` on an agent server:

```caddyfile
smotritel-agent.example.com {
    reverse_proxy 127.0.0.1:8799
}
```

Apply changes:

```bash
sudo caddy validate --config /etc/caddy/Caddyfile
sudo systemctl reload caddy
```

Then use the HTTPS URL on the hub:

```yaml
servers:
  - id: agent-1
    name: agent-1.example.com
    url: https://smotritel-agent.example.com
    token: replace-with-long-random-secret
```

If the agent should be reachable only through Caddy, close external `8799/tcp` and keep only `80/tcp` and `443/tcp` open. Without firewall rules, the agent listens on `0.0.0.0:8799` because compose uses `network_mode: host`.

## Full `.env` Reference

These keys are read by the Rust runtime (`rust/src/config.rs`, `hub.rs`, `runtime.rs`, `main.rs` and frontend modules):

```env
MODE=hub
APP_LANG=ru
MONITOR_INTERVAL_HOURS=1
# MONITOR_INTERVAL_SECONDS=3600
CONFIG_FILE=smotritel.yml

SERVER_ID=local
SERVER_NAME=Server
SMOTRITEL_CONTAINER_NAME=Smotritel
DB_PATH=/data/smotritel.sqlite3

PORT=8799
API_TOKEN=

SERVERS=agent-1,agent-2
SERVER_AGENT_1_NAME=agent-1.example.com
SERVER_AGENT_1_URL=http://AGENT_1_IP:8799
SERVER_AGENT_1_TOKEN=replace-with-long-random-secret

ALERTS_ENABLED=true
ALERT_CHECK_INTERVAL_SECONDS=60
ALERT_FAST_ATTEMPTS=3
ALERT_FAST_INTERVAL_SECONDS=60
ALERT_SLOW_INTERVAL_SECONDS=300

BOT_TOKEN=
BOT_ADMIN_IDS=
TG_BOT_TOKEN=
TG_ADMIN_IDS=

DISCORD_BOT_TOKEN=
DISCORD_ADMIN_IDS=

F2B_SOCK_PATH=/var/run/fail2ban/fail2ban.sock
```

Notes:

- `MODE`: `hub` or `agent`; unknown values fall back to `hub`.
- `APP_LANG`: `ru` or `en`; unknown values fall back to `en`.
- `CONFIG_FILE`: explicit YAML file. If empty, the runtime tries `smotritel.yml`, then `smotritel.yaml`. YAML input is limited to 256 KiB.
- `DB_PATH`: hub SQLite database path; preserve its volume on upgrades.
- `MONITOR_INTERVAL_SECONDS`: optional report interval override; the runtime clamps the interval to 5–31,536,000 seconds.
- `API_TOKEN`: required only for `MODE=agent`.
- `BOT_TOKEN` and `BOT_ADMIN_IDS`: Telegram hub frontend.
- `TG_BOT_TOKEN` and `TG_ADMIN_IDS`: legacy Telegram names, still supported.
- `DISCORD_BOT_TOKEN` and `DISCORD_ADMIN_IDS`: Discord hub frontend.
- If hub has no `servers`, Smotritel controls the local host.

## Full YAML Reference

These keys are read from YAML:

```yaml
mode: hub
app_lang: ru
monitor_interval_hours: 1
# monitor_interval_seconds: 3600
server_id: local
server_name: Server
self_container_name: Smotritel
db_path: /data/smotritel.sqlite3

port: 8799
api_token: ""

servers:
  - id: agent-1
    name: agent-1.example.com
    url: http://AGENT_1_IP:8799
    token: replace-with-long-random-secret

alerts:
  enabled: true
  check_interval_seconds: 60
  fast_attempts: 3
  fast_interval_seconds: 60
  slow_interval_seconds: 300

bot_token: ""
bot_admin_ids: []
discord_bot_token: ""
discord_admin_ids: []
f2b_sock_path: /var/run/fail2ban/fail2ban.sock
```

Nonempty environment variables override matching YAML values for ordinary scalar settings; frontend credentials and remote target lists also have dedicated parsing rules. Remote server values can also be overridden through `SERVER_<SAFE_ID>_TOKEN`, `SERVER_<SAFE_ID>_URL`, and `SERVER_<SAFE_ID>_NAME`.

## Troubleshooting

### `curl` hangs on `Trying SERVER_IP:8799`

Usually the agent is not running, listens on another port, or the port is blocked.

```bash
docker compose logs -f
ss -tulpn | grep 8799
sudo ufw status
```

Also check the provider firewall or security group.

### `401 Unauthorized`

The agent is reachable, but the token is wrong or missing.

```bash
curl -H "Authorization: Bearer YOUR_API_TOKEN" http://SERVER_IP:8799/status
```

Check that the hub server `token` matches the agent `API_TOKEN`.

### Bot says `server unavailable`

The hub cannot reach the agent. Run this from the hub server:

```bash
curl -H "Authorization: Bearer AGENT_TOKEN" http://AGENT_IP:8799/status
```

If curl hangs, check network, firewall, address, and Caddy. If curl returns `401`, check the token.

### Agent does not start

`MODE=agent` requires `API_TOKEN`.

```bash
docker compose logs -f
grep API_TOKEN .env
```

### Hub does not start

`MODE=hub` requires at least one frontend token: `BOT_TOKEN`/`TG_BOT_TOKEN` or `DISCORD_BOT_TOKEN`.

```bash
docker compose logs -f
```

### Docker actions fail

```bash
ls -l /var/run/docker.sock
docker compose logs -f
```

The compose file must mount Docker socket:

```yaml
- /var/run/docker.sock:/var/run/docker.sock:rw
```

### Fail2Ban actions fail

```bash
systemctl status fail2ban
ls -l /var/run/fail2ban/fail2ban.sock
```

If Fail2Ban is not installed, status and Docker features can still work, while Fail2Ban actions return an error.

## Security

Smotritel is an admin tool. Keep `.env`, `smotritel.yml`, bot tokens, and `API_TOKEN` private.

The container gets access to:

- `/var/run/docker.sock`
- `/var/run/fail2ban/fail2ban.sock`
- `/hostfs` read-only

Docker socket access effectively gives control over host containers.

The Hub stores durable state in SQLite: selected server, latest node health
and latency, and an audit log for restart and Fail2Ban actions. Docker Compose
mounts this database in the `smotritel_data` volume.

## Rust development and CI/CD

From the repository root, using the same build environment as CI:

```bash
docker build --target build -t smotritel-rust-build .
docker run --rm smotritel-rust-build cargo test --release
docker build -t smotritel-rust-agent .
bash rust/tests/agent-smoke.sh smotritel-rust-agent
bash rust/tests/hub-smoke.sh smotritel-rust-agent
```

The smoke scripts require Linux, Docker, cgroup v2, curl, jq, OpenSSL and Python 3 for the isolated Telegram test fixture only. With a native Rust 1.85+ toolchain and system libcurl/SQLite development packages, use `cargo test --manifest-path rust/Cargo.toml --release` or `cargo build --manifest-path rust/Cargo.toml --release`.

CI verifies `main`, `rust` and their pull requests. Only a successful non-PR run on `main` publishes the exact tested image to GHCR as `latest` and `sha-<full-commit-sha>`. This does not deploy to hosts automatically. See [validation scope and known limitations](rust/README.md).

## Legacy Python development (reference only)

These commands are only for historical Python tests, not for the supported Rust runtime or deployment.

Windows PowerShell:

```powershell
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install -e .[dev]
.\.venv\Scripts\python.exe -m pytest
```

Linux/macOS:

```bash
python -m venv .venv
. .venv/bin/activate
python -m pip install -e .[dev]
python -m pytest
```

## License

Smotritel is source-available under the Smotritel Non-Commercial License 1.0.

## Repository Hygiene

Never commit `.env`, `.venv`, IDE folders, caches, or generated package metadata. Commit `.env.example` and `smotritel.example.yml` instead.
