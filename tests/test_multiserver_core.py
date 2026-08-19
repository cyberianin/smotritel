import asyncio

from smotritel.alerts import AlertManager
from smotritel.config import AlertSettings, Settings, parse_servers
from smotritel.core.dto import ContainerStatus, ProviderResult, SystemStatus
from smotritel.core.service import CoreService
from smotritel.core.storage import SQLiteStore
from smotritel.core.targets import BaseTarget


class FakeTarget(BaseTarget):
    def __init__(self, server_id="prod-1", fail=False):
        self.server_id = server_id
        self.server_name = server_id
        self.fail = fail
        self.restarts = []

    async def status(self):
        if self.fail:
            raise OSError("down")
        return SystemStatus(self.server_name, 1, 2, 1, 50, 10, 5, 50, "1 day", "1 ms")

    async def containers(self):
        return [ContainerStatus("web", "running", "1 day")]

    async def container_logs(self, name):
        return "logs"

    async def restart_container(self, name):
        self.restarts.append(name)
        return ProviderResult(True, f"{name} restarted")

    async def banned(self):
        return ProviderResult(True, "ok")

    async def unban_ips(self, ips):
        return ProviderResult(True, "ok")

    async def unban_all(self):
        return ProviderResult(True, "ok")


class FakePlatform:
    def __init__(self):
        self.alerts = []

    async def send_alert(self, server_id, message):
        self.alerts.append((server_id, message))


def test_settings_empty_servers_keeps_single_server_hub() -> None:
    settings = Settings.from_env({"SERVER_ID": "Cyber-Core.IO", "SERVER_NAME": "cyber-core.io"})
    assert settings.mode == "hub"
    assert settings.server_id == "cyber-core.io"
    assert settings.server_name == "cyber-core.io"
    assert settings.servers == []


def test_parse_servers_normalizes_ids_and_safe_aliases() -> None:
    servers = parse_servers(
        {
            "SERVERS": "Prod-1,prod-2",
            "SERVER_PROD_1_URL": "http://one",
            "SERVER_PROD_1_TOKEN": "a",
            "SERVER_prod-2_URL": "http://two",
            "SERVER_prod-2_TOKEN": "b",
        }
    )
    assert [server.id for server in servers] == ["prod-1", "prod-2"]
    assert servers[0].url == "http://one"
    assert servers[1].token == "b"


def test_core_uses_default_server_until_user_selects() -> None:
    core = CoreService({"prod-1": FakeTarget("prod-1"), "prod-2": FakeTarget("prod-2")})

    assert asyncio.run(core.get_selected_server("telegram:1")) == "prod-1"
    asyncio.run(core.set_server("telegram:1", "PROD-2"))
    assert asyncio.run(core.get_selected_server("telegram:1")) == "prod-2"


def test_alert_manager_sends_down_alert_and_ack_suppresses_next() -> None:
    core = CoreService({"prod-1": FakeTarget("prod-1", fail=True)})
    platform = FakePlatform()
    manager = AlertManager(core, AlertSettings(True, 60, 3, 60, 300), [platform])

    asyncio.run(manager.check_once())
    assert platform.alerts == [("prod-1", "❌ prod-1 недоступен")]

    core.acknowledge_alert("prod-1")
    state = manager._states["prod-1"]
    state.next_alert_at = 0
    asyncio.run(manager.check_once())
    assert len(platform.alerts) == 1


def test_sqlite_persists_selection_and_node_state(tmp_path) -> None:
    path = tmp_path / "smotritel.sqlite3"
    store = SQLiteStore(path)
    store.set_selection("telegram:1", "prod-2")
    store.update_node("prod-2", online=True, latency_ms=12.5, agent_version="0.2.0")
    store.close()

    restored = SQLiteStore(path)
    assert restored.get_selection("telegram:1") == "prod-2"
    state = restored.node_states()[0]
    assert state["online"] == 1
    assert state["latency_ms"] == 12.5
    restored.close()


def test_core_records_node_health_and_audit(tmp_path) -> None:
    store = SQLiteStore(tmp_path / "smotritel.sqlite3")
    core = CoreService({"prod-1": FakeTarget("prod-1")}, store)
    asyncio.run(core.status_for_server("prod-1"))
    assert asyncio.run(core.restart_container("telegram:1", "web")).ok
    assert core.node_health("prod-1").online
    rows = store._connection.execute("SELECT action, success FROM audit_log").fetchall()
    assert [(row["action"], row["success"]) for row in rows] == [("restart_container", 1)]
    asyncio.run(core.close())
