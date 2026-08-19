from __future__ import annotations

import sqlite3
import threading
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat()


class SQLiteStore:
    """Small SQLite store for Hub state and command audit events."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        if str(self.path) != ":memory:":
            self.path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.RLock()
        self._connection = sqlite3.connect(self.path, check_same_thread=False)
        self._connection.row_factory = sqlite3.Row
        self._connection.execute("PRAGMA journal_mode=WAL")
        self._connection.execute("PRAGMA foreign_keys=ON")
        self._migrate()

    def _migrate(self) -> None:
        with self._lock, self._connection:
            self._connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS user_selections (
                    user_key TEXT PRIMARY KEY, server_id TEXT NOT NULL, updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS node_state (
                    server_id TEXT PRIMARY KEY, online INTEGER NOT NULL DEFAULT 0,
                    last_seen TEXT, latency_ms REAL, agent_version TEXT, error TEXT, updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS audit_log (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, created_at TEXT NOT NULL,
                    actor TEXT NOT NULL, server_id TEXT NOT NULL, action TEXT NOT NULL,
                    resource TEXT, success INTEGER NOT NULL, details TEXT
                );
                """
            )

    def get_selection(self, user_key: str) -> str | None:
        with self._lock:
            row = self._connection.execute("SELECT server_id FROM user_selections WHERE user_key = ?", (user_key,)).fetchone()
        return str(row["server_id"]) if row else None

    def set_selection(self, user_key: str, server_id: str) -> None:
        with self._lock, self._connection:
            self._connection.execute(
                """INSERT INTO user_selections(user_key, server_id, updated_at) VALUES (?, ?, ?)
                   ON CONFLICT(user_key) DO UPDATE SET server_id=excluded.server_id, updated_at=excluded.updated_at""",
                (user_key, server_id, utc_now()),
            )

    def update_node(self, server_id: str, *, online: bool, latency_ms: float | None = None,
                    agent_version: str | None = None, error: str | None = None) -> None:
        now = utc_now()
        with self._lock, self._connection:
            self._connection.execute(
                """INSERT INTO node_state(server_id, online, last_seen, latency_ms, agent_version, error, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT(server_id) DO UPDATE SET online=excluded.online,
                   last_seen=CASE WHEN excluded.online THEN excluded.last_seen ELSE node_state.last_seen END,
                   latency_ms=excluded.latency_ms, agent_version=COALESCE(excluded.agent_version, node_state.agent_version),
                   error=excluded.error, updated_at=excluded.updated_at""",
                (server_id, int(online), now if online else None, latency_ms, agent_version, error, now),
            )

    def node_states(self) -> list[dict[str, Any]]:
        with self._lock:
            rows = self._connection.execute("SELECT * FROM node_state ORDER BY server_id").fetchall()
        return [dict(row) for row in rows]

    def audit(self, actor: str, server_id: str, action: str, *, resource: str = "", success: bool, details: str = "") -> None:
        with self._lock, self._connection:
            self._connection.execute(
                "INSERT INTO audit_log(created_at, actor, server_id, action, resource, success, details) VALUES (?, ?, ?, ?, ?, ?, ?)",
                (utc_now(), actor, server_id, action, resource, int(success), details),
            )

    def close(self) -> None:
        with self._lock:
            self._connection.close()
