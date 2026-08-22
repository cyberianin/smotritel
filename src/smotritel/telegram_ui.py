from __future__ import annotations

from aiogram import F
from aiogram.types import CallbackQuery, KeyboardButton, Message, ReplyKeyboardMarkup

from .platforms.telegram.bot import TelegramPlatform as BaseTelegramPlatform


SERVERS_BTN = "🖥 Servers"
SERVER_BTN = "Server"
SELECT_SERVER_BTN = "Select server"


class TelegramPlatform(BaseTelegramPlatform):
    """Telegram UI additions for server health and server selection."""

    async def _main_keyboard(self, message_or_query: Message | CallbackQuery | None = None) -> ReplyKeyboardMarkup:
        keyboard = [
            [KeyboardButton(text="📊 Status"), KeyboardButton(text=SERVERS_BTN)],
            [KeyboardButton(text="📦 Docker"), KeyboardButton(text="🔓 Unban F2B")],
            [KeyboardButton(text="📋 Logs")],
        ]
        if self.core.server_count > 1:
            label = SELECT_SERVER_BTN
            if message_or_query is not None:
                label = f"{SERVER_BTN}: {await self._current_server_id(message_or_query)}"
            keyboard.append([KeyboardButton(text=label), KeyboardButton(text=SELECT_SERVER_BTN)])
        return ReplyKeyboardMarkup(keyboard=keyboard, resize_keyboard=True)

    def __init__(self, *args, **kwargs) -> None:
        super().__init__(*args, **kwargs)

        @self.router.message(F.text == SERVERS_BTN)
        async def servers_button(message: Message) -> None:
            if not self._is_admin(message):
                return
            lines = []
            for state in self.core.node_health_all():
                marker = "✅" if state.online else "❌"
                latency = f"{state.latency_ms:.0f} ms" if state.latency_ms is not None else "—"
                error = f" — {state.error}" if state.error and not state.online else ""
                lines.append(f"{marker} <b>{state.server_id}</b>: {latency}{error}")
            await message.answer("\n".join(lines) or "No servers", parse_mode="HTML")
