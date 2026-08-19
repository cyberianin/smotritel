from __future__ import annotations

import asyncio
from abc import ABC, abstractmethod
from dataclasses import asdict
from typing import Any

import aiohttp

from smotritel.core.docker_prov import DockerProvider
from smotritel.core.dto import ContainerStatus, ProviderResult, SystemStatus
from smotritel.core.f2b_prov import Fail2BanProvider
from smotritel.core.monitor import SystemMonitor


class TargetUnavailable(Exception):
    pass


class TargetError(Exception):
    pass


class BaseTarget(ABC):
    server_id: str
    server_name: str

    @abstractmethod
    async def status(self) -> SystemStatus:
        raise NotImplementedError

    @abstractmethod
    async def containers(self) -> list[ContainerStatus]:
        raise NotImplementedError

    @abstractmethod
    async def container_logs(self, name: str) -> str:
        raise NotImplementedError

    @abstractmethod
    async def restart_container(self, name: str) -> ProviderResult:
        raise NotImplementedError

    @abstractmethod
    async def banned(self) -> ProviderResult:
        raise NotImplementedError

    @abstractmethod
    async def unban_ips(self, ips: list[str]) -> ProviderResult:
        raise NotImplementedError

    @abstractmethod
    async def unban_all(self) -> ProviderResult:
        raise NotImplementedError

    async def close(self) -> None:
        return None


class LocalTarget(BaseTarget):
    def __init__(
        self,
        server_id: str,
        server_name: str,
        monitor: SystemMonitor,
        docker_provider: DockerProvider,
        f2b_provider: Fail2BanProvider,
    ) -> None:
        self.server_id = server_id
        self.server_name = server_name
        self.monitor = monitor
        self.docker = docker_provider
        self.f2b = f2b_provider

    async def status(self) -> SystemStatus:
        status = await self.monitor.get_status()
        if self.server_name and status.host_name in {"", self.server_id, "local"}:
            return SystemStatus(
                host_name=self.server_name,
                cpu_percent=status.cpu_percent,
                ram_total_gb=status.ram_total_gb,
                ram_used_gb=status.ram_used_gb,
                ram_percent=status.ram_percent,
                disk_total_gb=status.disk_total_gb,
                disk_used_gb=status.disk_used_gb,
                disk_percent=status.disk_percent,
                uptime=status.uptime,
                ping=status.ping,
            )
        return status

    async def containers(self) -> list[ContainerStatus]:
        return await self.docker.get_containers_status()

    async def container_logs(self, name: str) -> str:
        return await self.docker.get_container_logs(name)

    async def restart_container(self, name: str) -> ProviderResult:
        return await self.docker.restart_container(name)

    async def banned(self) -> ProviderResult:
        return await self.f2b.banned()

    async def unban_ips(self, ips: list[str]) -> ProviderResult:
        return await self.f2b.unban_ips(ips)

    async def unban_all(self) -> ProviderResult:
        return await self.f2b.unban_all()

    async def close(self) -> None:
        self.docker.close()


class RemoteTarget(BaseTarget):
    def __init__(self, server_id: str, server_name: str, base_url: str, token: str, timeout: float = 5.0) -> None:
        self.server_id = server_id
        self.server_name = server_name
        self.base_url = base_url.rstrip("/")
        self.token = token
        self.timeout = timeout
        self._session: aiohttp.ClientSession | None = None

    @property
    def session(self) -> aiohttp.ClientSession:
        if self._session is None or self._session.closed:
            timeout = aiohttp.ClientTimeout(total=self.timeout)
            self._session = aiohttp.ClientSession(timeout=timeout)
        return self._session

    async def status(self) -> SystemStatus:
        data = await self._request("GET", "/v1/status")
        return SystemStatus(**data)

    async def containers(self) -> list[ContainerStatus]:
        data = await self._request("GET", "/v1/docker")
        return [ContainerStatus(**item) for item in data]

    async def container_logs(self, name: str) -> str:
        data = await self._request("GET", f"/v1/docker/{name}/logs")
        return str(data.get("logs", "")) if isinstance(data, dict) else str(data)

    async def restart_container(self, name: str) -> ProviderResult:
        data = await self._request("POST", f"/v1/docker/{name}/restart")
        return _provider_result_from_data(data)

    async def banned(self) -> ProviderResult:
        data = await self._request("GET", "/v1/fail2ban/banned")
        return _provider_result_from_data(data)

    async def unban_ips(self, ips: list[str]) -> ProviderResult:
        data = await self._request("POST", "/v1/fail2ban/unban", json={"ips": ips})
        return _provider_result_from_data(data)

    async def unban_all(self) -> ProviderResult:
        data = await self._request("POST", "/v1/fail2ban/unban-all")
        return _provider_result_from_data(data)

    async def close(self) -> None:
        if self._session is not None:
            await self._session.close()

    async def _request(self, method: str, path: str, **kwargs: Any) -> Any:
        last_exc: Exception | None = None
        for attempt in range(2):
            try:
                async with self.session.request(
                    method,
                    f"{self.base_url}{path}",
                    headers={"Authorization": f"Bearer {self.token}"},
                    **kwargs,
                ) as response:
                    payload = await response.json(content_type=None)
                    if 400 <= response.status < 500:
                        raise TargetError(str(payload.get("error", response.reason)))
                    if response.status >= 500:
                        raise TargetUnavailable(str(payload.get("error", response.reason)))
                    if not payload.get("ok"):
                        raise TargetError(str(payload.get("error", "remote target error")))
                    return payload.get("data")
            except TargetError:
                raise
            except (aiohttp.ClientError, asyncio.TimeoutError, TargetUnavailable) as exc:
                last_exc = exc
                if attempt == 1:
                    raise TargetUnavailable("server unavailable") from exc
                await asyncio.sleep(0.1)
        raise TargetUnavailable("server unavailable") from last_exc


def dto_to_data(value: Any) -> Any:
    if isinstance(value, list):
        return [dto_to_data(item) for item in value]
    if isinstance(value, dict):
        return {key: dto_to_data(item) for key, item in value.items()}
    if hasattr(value, "__dataclass_fields__"):
        return dto_to_data(asdict(value))
    return value


def _provider_result_from_data(data: Any) -> ProviderResult:
    if isinstance(data, dict):
        return ProviderResult(bool(data.get("ok")), str(data.get("message", "")), dict(data.get("details") or {}))
    return ProviderResult(True, str(data))
