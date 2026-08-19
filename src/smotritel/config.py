from __future__ import annotations

import os
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping

from dotenv import load_dotenv


def parse_admin_ids(raw: str) -> list[int]:
    ids: list[int] = []
    for item in raw.split(","):
        item = item.strip()
        if item:
            ids.append(int(item))
    return ids


def _get_int(env: Mapping[str, str], key: str, default: int) -> int:
    raw = env.get(key, "").strip()
    if not raw:
        return default
    value = int(raw)
    if value <= 0:
        raise ValueError(f"{key} must be positive")
    return value


def _first_value(env: Mapping[str, str], *keys: str) -> str:
    for key in keys:
        value = env.get(key, "").strip()
        if value:
            return value
    return ""


def normalize_server_id(server_id: str) -> str:
    return server_id.strip().lower()


def server_env_alias(server_id: str, suffix: str) -> str:
    normalized = re.sub(r"[^A-Za-z0-9]+", "_", server_id).strip("_").upper()
    return f"SERVER_{normalized}_{suffix}"


@dataclass(frozen=True)
class ServerConfig:
    id: str
    name: str
    url: str | None = None
    token: str | None = None


@dataclass(frozen=True)
class AlertSettings:
    enabled: bool
    check_interval_seconds: int
    fast_attempts: int
    fast_interval_seconds: int
    slow_interval_seconds: int


@dataclass(frozen=True)
class Settings:
    mode: str
    app_lang: str
    monitor_interval_hours: int
    port: int
    api_token: str | None
    server_id: str
    server_name: str
    servers: list[ServerConfig]
    alerts: AlertSettings
    tg_bot_token: str | None
    tg_admin_ids: list[int]
    discord_bot_token: str | None
    discord_admin_ids: list[int]
    f2b_sock_path: str
    self_container_name: str
    db_path: str

    @classmethod
    def from_env(cls, env: Mapping[str, str] | None = None) -> "Settings":
        load_dotenv()
        source = env if env is not None else os.environ
        yaml_data = load_yaml_config(source)
        mode = str(_setting(source, yaml_data, "mode", "MODE", "hub")).strip().lower() or "hub"
        if mode not in {"hub", "agent"}:
            mode = "hub"
        lang = str(_setting(source, yaml_data, "app_lang", "APP_LANG", "en")).strip().lower() or "en"
        if lang not in {"en", "ru"}:
            lang = "en"
        server_id = normalize_server_id(str(_setting(source, yaml_data, "server_id", "SERVER_ID", "local")) or "local")
        server_name = str(_setting(source, yaml_data, "server_name", "SERVER_NAME", server_id)).strip() or server_id
        return cls(
            mode=mode,
            app_lang=lang,
            monitor_interval_hours=_int_setting(source, yaml_data, "monitor_interval_hours", "MONITOR_INTERVAL_HOURS", 1),
            port=_int_setting(source, yaml_data, "port", "PORT", 8799),
            api_token=str(_setting(source, yaml_data, "api_token", "API_TOKEN", "") or "") or None,
            server_id=server_id,
            server_name=server_name,
            servers=parse_servers(source, yaml_data),
            alerts=parse_alerts(source, yaml_data),
            tg_bot_token=_first_value(source, "BOT_TOKEN", "TG_BOT_TOKEN") or _yaml_str(yaml_data, "bot_token") or None,
            tg_admin_ids=parse_admin_ids(_first_value(source, "BOT_ADMIN_IDS", "TG_ADMIN_IDS") or _yaml_csv(yaml_data, "bot_admin_ids")),
            discord_bot_token=source.get("DISCORD_BOT_TOKEN") or _yaml_str(yaml_data, "discord_bot_token") or None,
            discord_admin_ids=parse_admin_ids(source.get("DISCORD_ADMIN_IDS", "") or _yaml_csv(yaml_data, "discord_admin_ids")),
            f2b_sock_path=str(_setting(source, yaml_data, "f2b_sock_path", "F2B_SOCK_PATH", "/var/run/fail2ban/fail2ban.sock")),
            self_container_name=str(_setting(source, yaml_data, "self_container_name", "SMOTRITEL_CONTAINER_NAME", "Smotritel")),
            db_path=str(_setting(source, yaml_data, "db_path", "DB_PATH", "/data/smotritel.sqlite3")),
        )


def load_yaml_config(env: Mapping[str, str]) -> dict[str, Any]:
    explicit = env.get("CONFIG_FILE", "").strip()
    candidates = [explicit] if explicit else ["smotritel.yml", "smotritel.yaml"]
    for candidate in candidates:
        if not candidate:
            continue
        path = Path(candidate)
        if not path.exists():
            continue
        try:
            import yaml

            data = yaml.safe_load(path.read_text(encoding="utf-8"))
        except Exception:
            return {}
        return data if isinstance(data, dict) else {}
    return {}


def parse_servers(env: Mapping[str, str], yaml_data: Mapping[str, Any] | None = None) -> list[ServerConfig]:
    yaml_data = yaml_data or {}
    yaml_servers = yaml_data.get("servers")
    if isinstance(yaml_servers, list) and yaml_servers:
        return _parse_yaml_servers(env, yaml_servers)
    raw = env.get("SERVERS", "").strip()
    if not raw:
        return []
    configs: list[ServerConfig] = []
    seen: set[str] = set()
    for item in raw.split(","):
        server_id = normalize_server_id(item)
        if not server_id or server_id in seen:
            continue
        seen.add(server_id)
        legacy_prefix = f"SERVER_{server_id}_"
        safe_url_key = server_env_alias(server_id, "URL")
        safe_token_key = server_env_alias(server_id, "TOKEN")
        safe_name_key = server_env_alias(server_id, "NAME")
        url = _first_value(env, f"{legacy_prefix}URL", safe_url_key)
        token = _first_value(env, f"{legacy_prefix}TOKEN", safe_token_key)
        name = _first_value(env, f"{legacy_prefix}NAME", safe_name_key) or server_id
        configs.append(ServerConfig(id=server_id, name=name, url=url or None, token=token or None))
    return configs


def parse_alerts(env: Mapping[str, str], yaml_data: Mapping[str, Any] | None = None) -> AlertSettings:
    yaml_data = yaml_data or {}
    raw_alerts = yaml_data.get("alerts") if isinstance(yaml_data.get("alerts"), dict) else {}
    alerts = raw_alerts if isinstance(raw_alerts, dict) else {}
    return AlertSettings(
        enabled=_bool_value(env.get("ALERTS_ENABLED"), alerts.get("enabled"), True),
        check_interval_seconds=_positive_int(env.get("ALERT_CHECK_INTERVAL_SECONDS"), alerts.get("check_interval_seconds"), 60),
        fast_attempts=_positive_int(env.get("ALERT_FAST_ATTEMPTS"), alerts.get("fast_attempts"), 3),
        fast_interval_seconds=_positive_int(env.get("ALERT_FAST_INTERVAL_SECONDS"), alerts.get("fast_interval_seconds"), 60),
        slow_interval_seconds=_positive_int(env.get("ALERT_SLOW_INTERVAL_SECONDS"), alerts.get("slow_interval_seconds"), 300),
    )


def _parse_yaml_servers(env: Mapping[str, str], items: list[Any]) -> list[ServerConfig]:
    configs: list[ServerConfig] = []
    seen: set[str] = set()
    for item in items:
        if isinstance(item, str):
            raw = {"id": item}
        elif isinstance(item, dict):
            raw = item
        else:
            continue
        server_id = normalize_server_id(str(raw.get("id", "")))
        if not server_id or server_id in seen:
            continue
        seen.add(server_id)
        token = _first_value(env, server_env_alias(server_id, "TOKEN")) or str(raw.get("token", "") or "")
        url = _first_value(env, server_env_alias(server_id, "URL")) or str(raw.get("url", "") or "")
        name = _first_value(env, server_env_alias(server_id, "NAME")) or str(raw.get("name", "") or "") or server_id
        configs.append(ServerConfig(id=server_id, name=name, url=url or None, token=token or None))
    return configs


def _setting(env: Mapping[str, str], yaml_data: Mapping[str, Any], yaml_key: str, env_key: str, default: Any) -> Any:
    if env.get(env_key, "").strip():
        return env[env_key]
    return yaml_data.get(yaml_key, default)


def _int_setting(env: Mapping[str, str], yaml_data: Mapping[str, Any], yaml_key: str, env_key: str, default: int) -> int:
    raw = _setting(env, yaml_data, yaml_key, env_key, default)
    return _positive_int(None, raw, default)


def _positive_int(env_value: str | None, yaml_value: Any, default: int) -> int:
    raw = env_value if env_value not in {None, ""} else yaml_value
    try:
        value = int(raw)
    except Exception:
        value = default
    if value <= 0:
        return default
    return value


def _bool_value(env_value: str | None, yaml_value: Any, default: bool) -> bool:
    raw = env_value if env_value not in {None, ""} else yaml_value
    if isinstance(raw, bool):
        return raw
    if raw is None:
        return default
    return str(raw).strip().lower() in {"1", "true", "yes", "on"}


def _yaml_str(yaml_data: Mapping[str, Any], key: str) -> str:
    value = yaml_data.get(key, "")
    return str(value).strip() if value is not None else ""


def _yaml_csv(yaml_data: Mapping[str, Any], key: str) -> str:
    value = yaml_data.get(key, "")
    if isinstance(value, list):
        return ",".join(str(item) for item in value)
    return str(value).strip() if value is not None else ""
