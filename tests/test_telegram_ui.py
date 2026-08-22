from types import SimpleNamespace

import pytest

from smotritel.telegram_ui import SERVERS_BTN, TelegramPlatform


class FakeCore:
    def __init__(self, server_count: int) -> None:
        self.server_count = server_count

    async def get_selected_server(self, user_key: str) -> str:
        return "sunshine"


def _platform(server_count: int) -> TelegramPlatform:
    platform = object.__new__(TelegramPlatform)
    platform.core = FakeCore(server_count)
    return platform


@pytest.mark.asyncio
async def test_main_keyboard_has_server_health_button_for_single_server() -> None:
    markup = await _platform(1)._main_keyboard()
    labels = [button.text for row in markup.keyboard for button in row]

    assert SERVERS_BTN in labels
    assert "Select server" not in labels


@pytest.mark.asyncio
async def test_main_keyboard_has_selection_controls_for_multiple_servers() -> None:
    markup = await _platform(2)._main_keyboard(SimpleNamespace(from_user=None))
    labels = [button.text for row in markup.keyboard for button in row]

    assert SERVERS_BTN in labels
    assert "Server: sunshine" in labels
    assert "Select server" in labels
