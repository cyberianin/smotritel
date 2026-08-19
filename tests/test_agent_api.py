import pytest
from aiohttp.test_utils import TestClient, TestServer

from smotritel.agent import create_agent_app
from smotritel.core.dto import ContainerStatus, ProviderResult, SystemStatus
from smotritel.core.targets import BaseTarget


class ApiTarget(BaseTarget):
    server_id = "node-1"
    server_name = "node-1.example"

    async def status(self):
        return SystemStatus("node-1.example", 1, 2, 1, 50, 10, 5, 50, "1 day", "1 ms")

    async def containers(self):
        return [ContainerStatus("web", "running", "1 day")]

    async def container_logs(self, name):
        return "logs"

    async def restart_container(self, name):
        return ProviderResult(True, "restarted")

    async def banned(self):
        return ProviderResult(True, "ok")

    async def unban_ips(self, ips):
        return ProviderResult(True, "ok")

    async def unban_all(self):
        return ProviderResult(True, "ok")


@pytest.mark.asyncio
async def test_versioned_health_and_auth() -> None:
    client = TestClient(TestServer(create_agent_app(ApiTarget(), "secret")))
    await client.start_server()
    try:
        unauthorized = await client.get("/v1/health")
        assert unauthorized.status == 401
        response = await client.get("/v1/health", headers={"Authorization": "Bearer secret"})
        payload = await response.json()
        assert response.status == 200
        assert payload["data"]["api_version"] == "v1"
        assert payload["data"]["server_id"] == "node-1"
    finally:
        await client.close()
