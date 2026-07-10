from __future__ import annotations

from collections.abc import Mapping

from smotritel.config import normalize_server_id
from smotritel.core.dto import ContainerStatus, ProviderResult, SystemStatus
from smotritel.core.targets import BaseTarget


class UnknownServerError(ValueError):
    pass


class CoreService:
    def __init__(self, targets: Mapping[str, BaseTarget]) -> None:
        self.targets = {normalize_server_id(server_id): target for server_id, target in targets.items()}
        if not self.targets:
            raise ValueError("CoreService requires at least one target")
        self.default_server = next(iter(self.targets))
        self._selected: dict[str, str] = {}
        self.panic_enabled = True
        self._acknowledged_alerts: set[str] = set()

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
        return normalized

    async def get_selected_server(self, user_key: str) -> str:
        if self.server_count == 1:
            return self.default_server
        selected = self._selected.get(user_key)
        if selected in self.targets:
            return selected
        return self.default_server

    async def target_for(self, user_key: str) -> BaseTarget:
        return self.targets[await self.get_selected_server(user_key)]

    async def status_for_server(self, server_id: str) -> SystemStatus:
        return await self._target_by_id(server_id).status()

    async def get_status(self, user_key: str) -> SystemStatus:
        return await (await self.target_for(user_key)).status()

    async def containers(self, user_key: str) -> list[ContainerStatus]:
        return await (await self.target_for(user_key)).containers()

    async def container_logs(self, user_key: str, name: str) -> str:
        return await (await self.target_for(user_key)).container_logs(name)

    async def restart_container(self, user_key: str, name: str) -> ProviderResult:
        return await (await self.target_for(user_key)).restart_container(name)

    async def banned(self, user_key: str) -> ProviderResult:
        return await (await self.target_for(user_key)).banned()

    async def unban_ips(self, user_key: str, ips: list[str]) -> ProviderResult:
        return await (await self.target_for(user_key)).unban_ips(ips)

    async def unban_all(self, user_key: str) -> ProviderResult:
        return await (await self.target_for(user_key)).unban_all()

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

    def _target_by_id(self, server_id: str) -> BaseTarget:
        normalized = normalize_server_id(server_id)
        if normalized not in self.targets:
            raise UnknownServerError(f"Unknown server: {server_id}")
        return self.targets[normalized]