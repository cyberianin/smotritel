from __future__ import annotations

import time
from collections.abc import Mapping

from smotritel.config import normalize_server_id
from smotritel.core.dto import ContainerStatus, NodeHealth, ProviderResult, SystemStatus
from smotritel.core.storage import SQLiteStore
from smotritel.core.targets import BaseTarget


class UnknownServerError(ValueError):
    pass


class CoreService:
    def __init__(self, targets: Mapping[str, BaseTarget], store: SQLiteStore | None = None) -> None:
        self.targets = {normalize_server_id(server_id): target for server_id, target in targets.items()}
        if not self.targets:
            raise ValueError("CoreService requires at least one target")
        self.default_server = next(iter(self.targets))
        self._selected: dict[str, str] = {}
        self.panic_enabled = True
        self._acknowledged_alerts: set[str] = set()
        self.store = store

    @property
    def server_count(self) -> int:
        return len(self.targets)

    def server_ids(self) -> list[str]:
        return list(self.targets)

    async def set_server(self, user_key: str, server_id: str) -> str:
        normalized = normalize_server_id(server_id)
        if normalized not in self.targets:
            raise UnknownServerError(f"Unknown server: {server_id}")
        self._selected[user_key] = normalized
        if self.store:
            self.store.set_selection(user_key, normalized)
        return normalized

    async def get_selected_server(self, user_key: str) -> str:
        if self.server_count == 1:
            return self.default_server
        selected = self._selected.get(user_key)
        if selected is None and self.store:
            selected = self.store.get_selection(user_key)
            if selected:
                self._selected[user_key] = selected
        if selected in self.targets:
            return selected
        return self.default_server

    async def target_for(self, user_key: str) -> BaseTarget:
        return self.targets[await self.get_selected_server(user_key)]

    async def status_for_server(self, server_id: str) -> SystemStatus:
        normalized = normalize_server_id(server_id)
        started = time.monotonic()
        try:
            result = await self._target_by_id(normalized).status()
        except Exception as exc:
            self._record_node(normalized, False, error=str(exc))
            raise
        self._record_node(normalized, True, latency_ms=(time.monotonic() - started) * 1000)
        return result

    async def get_status(self, user_key: str) -> SystemStatus:
        return await self.status_for_server(await self.get_selected_server(user_key))

    async def containers(self, user_key: str) -> list[ContainerStatus]:
        return await (await self.target_for(user_key)).containers()

    async def container_logs(self, user_key: str, name: str) -> str:
        return await (await self.target_for(user_key)).container_logs(name)

    async def restart_container(self, user_key: str, name: str) -> ProviderResult:
        server_id = await self.get_selected_server(user_key)
        result = await self.targets[server_id].restart_container(name)
        self._audit(user_key, server_id, "restart_container", resource=name, result=result)
        return result

    async def banned(self, user_key: str) -> ProviderResult:
        return await (await self.target_for(user_key)).banned()

    async def unban_ips(self, user_key: str, ips: list[str]) -> ProviderResult:
        server_id = await self.get_selected_server(user_key)
        result = await self.targets[server_id].unban_ips(ips)
        self._audit(user_key, server_id, "unban_ips", resource=",".join(ips), result=result)
        return result

    async def unban_all(self, user_key: str) -> ProviderResult:
        server_id = await self.get_selected_server(user_key)
        result = await self.targets[server_id].unban_all()
        self._audit(user_key, server_id, "unban_all", result=result)
        return result

    def node_health(self, server_id: str) -> NodeHealth:
        normalized = normalize_server_id(server_id)
        if self.store:
            for state in self.store.node_states():
                if state["server_id"] == normalized:
                    return NodeHealth(normalized, bool(state["online"]), state["last_seen"], state["latency_ms"], state["agent_version"], state["error"])
        return NodeHealth(normalized, False, error="not checked yet")

    def node_health_all(self) -> list[NodeHealth]:
        return [self.node_health(server_id) for server_id in self.server_ids()]

    def set_panic_enabled(self, enabled: bool) -> None:
        self.panic_enabled = enabled
        if enabled:
            self._acknowledged_alerts.clear()

    def acknowledge_alert(self, server_id: str) -> None:
        self._acknowledged_alerts.add(normalize_server_id(server_id))

    def is_alert_acknowledged(self, server_id: str) -> bool:
        return normalize_server_id(server_id) in self._acknowledged_alerts

    def clear_alert_acknowledgement(self, server_id: str) -> None:
        self._acknowledged_alerts.discard(normalize_server_id(server_id))

    async def close(self) -> None:
        for target in self.targets.values():
            await target.close()
        if self.store:
            self.store.close()

    def _record_node(self, server_id: str, online: bool, *, latency_ms: float | None = None, error: str | None = None) -> None:
        if self.store:
            self.store.update_node(server_id, online=online, latency_ms=latency_ms, error=error)

    def _audit(self, actor: str, server_id: str, action: str, *, resource: str = "", result: ProviderResult) -> None:
        if self.store:
            self.store.audit(actor, server_id, action, resource=resource, success=result.ok, details=result.message)

    def _target_by_id(self, server_id: str) -> BaseTarget:
        normalized = normalize_server_id(server_id)
        if normalized not in self.targets:
            raise UnknownServerError(f"Unknown server: {server_id}")
        return self.targets[normalized]
