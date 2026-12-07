# Smotritel

Package version: **0.3.0** (Rust). The default Docker build runs the native Rust runtime; Python sources are retained for migration reference.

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
- Telegram, Discord, or both frontends.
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

The default Dockerfile builds Rust. After successful main-branch CI/CD, the prebuilt image is available via GHCR. To avoid compiling on the server, use:

```bash
docker compose -f docker-compose.yml -f compose.ghcr.yml pull
docker compose -f docker-compose.yml -f compose.ghcr.yml up -d --no-build
```

For details on compatibility, validation scope and rollback tags, see [Rust migration](rust/README.md).

```bash
git clone git@github.com:cyberianin/smotritel.git
cd smotritel
cp .env.example .env
nano .env
docker compose up --build -d
docker compose logs -f
```

Update from Git:

```bash
git pull origin main
docker compose up --build -d
docker compose logs -f
```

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

Start it:

```bash
docker compose up --build -d
docker compose logs -f
```

Open the agent port. The default is `8799/tcp`:

```bash
sudo ufw allow 8799/tcp
sudo ufw status
```

Check that the agent listens:

```bash
ss -tulpn | grep 8799
```

Test the API from a machine that must reach the agent:

```bash
curl -H "Authorization: Bearer replace-with-long-random-secret" http://SERVER_IP:8799/status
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

`smotritel.yml` on the hub server:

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

The `token` in `smotritel.yml` must match `API_TOKEN` on the matching agent.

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

These keys are read by `src/smotritel/config.py`:

```env
MODE=hub
APP_LANG=ru
MONITOR_INTERVAL_HOURS=1
CONFIG_FILE=smotritel.yml

SERVER_ID=local
SERVER_NAME=Server
SMOTRITEL_CONTAINER_NAME=Smotritel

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
- `CONFIG_FILE`: explicit YAML file. If empty, the code tries `smotritel.yml`, then `smotritel.yaml`.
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

Environment variables override matching YAML values. Remote server values can also be overridden through `SERVER_<SAFE_ID>_TOKEN`, `SERVER_<SAFE_ID>_URL`, and `SERVER_<SAFE_ID>_NAME`.

## Troubleshooting

### `curl` hangs on `Trying SERVER_IP:8799`

Usually the agent is not running, listens on another port, or the port is blocked.

```bash
docker compose logs -f
ss -tulpn | grep 8799
sudo ufw allow 8799/tcp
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

## Legacy Python development (reference only)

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
