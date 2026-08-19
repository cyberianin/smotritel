from __future__ import annotations

import logging

from aiogram import Bot, Dispatcher, F, Router
from aiogram.filters import Command
from aiogram.fsm.context import FSMContext
from aiogram.fsm.state import State, StatesGroup
from aiogram.fsm.storage.memory import MemoryStorage
from aiogram.types import (
    CallbackQuery,
    InlineKeyboardButton,
    InlineKeyboardMarkup,
    KeyboardButton,
    Message,
    ReplyKeyboardMarkup,
)

from smotritel.config import Settings
from smotritel.core import CoreService, TargetUnavailable, parse_ip_input
from smotritel.i18n import Localization
from smotritel.platforms.formatting import (
    CONTAINER_PAGE_SIZE,
    container_at_page_index,
    container_page,
    format_container_lines,
    format_provider_result,
    format_system_status_html,
    html_code_block,
    sorted_containers,
)

log = logging.getLogger(__name__)

STATUS_BTN = '📊 Status'
DOCKER_BTN = '📦 Docker'
UNBAN_BTN = '🔓 Unban F2B'
LOGS_BTN = '📋 Logs'
SERVER_BTN = "Server"
SELECT_SERVER_BTN = "Select server"


class UnbanStates(StatesGroup):
    waiting_for_ips = State()


class TelegramPlatform:
    def __init__(self, settings: Settings, i18n: Localization, core: CoreService) -> None:
        self.settings = settings
        self.i18n = i18n
        self.core = core
        self.bot = Bot(token=settings.tg_bot_token or "")
        self.dp = Dispatcher(storage=MemoryStorage())
        self.router = Router()
        self.dp.include_router(self.router)
        self._register_handlers()

    async def start(self) -> None:
        log.info("Starting Telegram platform")
        await self.bot.delete_webhook(drop_pending_updates=True)
        await self.dp.start_polling(self.bot)

    async def close(self) -> None:
        await self.bot.session.close()

    async def send_scheduled_report(self) -> None:
        parts: list[str] = []
        for server_id in self.core.server_ids():
            try:
                status_data = await self.core.status_for_server(server_id)
                title = f"{self.i18n.get('scheduled_report_title')}: {self._status_title(status_data.host_name)}"
                parts.append(format_system_status_html(title, status_data))
            except TargetUnavailable:
                parts.append(f"<b>{server_id}</b>\n\n❌ server unavailable")
            except Exception as exc:
                log.exception("Failed to collect scheduled Telegram report for %s", server_id)
                parts.append(f"<b>{server_id}</b>\n\n❌ {exc}")
        text = "\n\n------\n\n".join(parts)
        for admin_id in self.settings.tg_admin_ids:
            try:
                await self.bot.send_message(admin_id, text, parse_mode="HTML")
            except Exception:
                log.exception("Failed to send Telegram scheduled report to %s", admin_id)


    async def send_alert(self, server_id: str, message: str) -> None:
        keyboard = InlineKeyboardMarkup(
            inline_keyboard=[
                [InlineKeyboardButton(text="Seen", callback_data=f"alert:ack:{server_id}")],
                [InlineKeyboardButton(text="Disable panic", callback_data="panic:disable")],
            ]
        )
        for admin_id in self.settings.tg_admin_ids:
            try:
                await self.bot.send_message(admin_id, message, reply_markup=keyboard)
            except Exception:
                log.exception("Failed to send Telegram alert to %s", admin_id)
    def _status_title(self, host_name: str) -> str:
        return host_name.strip() or self.i18n.get("server_fallback")

    def _is_admin(self, message_or_query: Message | CallbackQuery) -> bool:
        user = message_or_query.from_user
        return bool(user and user.id in self.settings.tg_admin_ids)

    def _user_key(self, message_or_query: Message | CallbackQuery) -> str:
        user = message_or_query.from_user
        return f"telegram:{user.id if user else 0}"

    async def _current_server_id(self, message_or_query: Message | CallbackQuery) -> str:
        return await self.core.get_selected_server(self._user_key(message_or_query))

    async def _main_keyboard(self, message_or_query: Message | CallbackQuery | None = None) -> ReplyKeyboardMarkup:
        keyboard = [[KeyboardButton(text=STATUS_BTN), KeyboardButton(text=DOCKER_BTN)], [KeyboardButton(text=UNBAN_BTN), KeyboardButton(text=LOGS_BTN)]]
        if self.core.server_count > 1:
            label = SELECT_SERVER_BTN
            if message_or_query is not None:
                label = f"{SERVER_BTN}: {await self._current_server_id(message_or_query)}"
            keyboard.append([KeyboardButton(text=label), KeyboardButton(text=SELECT_SERVER_BTN)])
        return ReplyKeyboardMarkup(keyboard=keyboard, resize_keyboard=True)

    def _server_keyboard(self) -> InlineKeyboardMarkup:
        return InlineKeyboardMarkup(
            inline_keyboard=[
                [InlineKeyboardButton(text=server_id, callback_data=f"server:set:{server_id}")]
                for server_id in self.core.server_ids()
            ]
        )

    def _container_list_keyboard(self, containers, page: int, mode: str) -> InlineKeyboardMarkup:
        page_items, current_page, total_pages = container_page(containers, page, CONTAINER_PAGE_SIZE)
        buttons = [
            [
                InlineKeyboardButton(
                    text=f"{container.name} ({container.status})",
                    callback_data=f"docker:select:{mode}:{current_page}:{index}",
                )
            ]
            for index, container in enumerate(page_items)
        ]
        if total_pages > 1:
            prev_page = max(0, current_page - 1)
            next_page = min(total_pages - 1, current_page + 1)
            buttons.append(
                [
                    InlineKeyboardButton(text="<", callback_data=f"docker:page:{mode}:{prev_page}"),
                    InlineKeyboardButton(text=f"{current_page + 1}/{total_pages}", callback_data="docker:noop"),
                    InlineKeyboardButton(text=">", callback_data=f"docker:page:{mode}:{next_page}"),
                ]
            )
        return InlineKeyboardMarkup(inline_keyboard=buttons)

    def _container_actions_keyboard(self, page: int, index: int) -> InlineKeyboardMarkup:
        return InlineKeyboardMarkup(
            inline_keyboard=[
                [
                    InlineKeyboardButton(text="Logs", callback_data=f"docker:logs_at:{page}:{index}"),
                    InlineKeyboardButton(text="Restart", callback_data=f"docker:restart_at:{page}:{index}"),
                ],
                [InlineKeyboardButton(text="Back", callback_data=f"docker:page:manage:{page}")],
            ]
        )

    async def _load_containers(self, msg: Message, user_key: str):
        try:
            containers = await self.core.containers(user_key)
        except TargetUnavailable:
            await msg.edit_text("❌ server unavailable")
            return None
        except Exception as exc:
            log.exception("Docker status failed")
            await msg.edit_text(f"{self.i18n.get('docker_error')}: {exc}")
            return None
        if not containers:
            await msg.edit_text(self.i18n.get("docker_empty"))
            return None
        return sorted_containers(containers)

    def _register_handlers(self) -> None:
        @self.router.callback_query(F.data.startswith("alert:ack:"))
        async def alert_ack(query: CallbackQuery) -> None:
            if not self._is_admin(query):
                return
            server_id = query.data.split(":", 2)[2]
            self.core.acknowledge_alert(server_id)
            await query.answer("Alert acknowledged")
            if query.message is not None:
                await query.message.answer(f"Alert acknowledged: {server_id}")

        @self.router.callback_query(F.data == "panic:disable")
        async def panic_disable(query: CallbackQuery) -> None:
            if not self._is_admin(query):
                return
            self.core.set_panic_enabled(False)
            await query.answer("Panic disabled")
            if query.message is not None:
                await query.message.answer("Panic mode disabled")

        @self.router.message(Command("panic"))
        async def panic_command(message: Message) -> None:
            if not self._is_admin(message):
                return
            text = (message.text or "").lower()
            if "off" in text or "disable" in text:
                self.core.set_panic_enabled(False)
                await message.answer("Panic mode disabled")
            elif "on" in text or "enable" in text:
                self.core.set_panic_enabled(True)
                await message.answer("Panic mode enabled")
            else:
                state = "enabled" if self.core.panic_enabled else "disabled"
                await message.answer(f"Panic mode is {state}")
        @self.router.message(Command("start"))
        async def cmd_start(message: Message) -> None:
            if not self._is_admin(message):
                return
            await message.answer(self.i18n.get("app_ready"), reply_markup=await self._main_keyboard(message))

        @self.router.message(Command("servers"))
        async def servers_command(message: Message) -> None:
            if not self._is_admin(message):
                return
            lines = []
            for state in self.core.node_health_all():
                marker = "✅" if state.online else "❌"
                latency = f"{state.latency_ms:.0f} ms" if state.latency_ms is not None else "—"
                error = f" — {state.error}" if state.error and not state.online else ""
                lines.append(f"{marker} <b>{state.server_id}</b>: {latency}{error}")
            await message.answer("\n".join(lines) or "No servers", parse_mode="HTML")

        @self.router.message(F.text.in_({SELECT_SERVER_BTN}) | F.text.startswith(f"{SERVER_BTN}:"))
        async def choose_server(message: Message) -> None:
            if not self._is_admin(message) or self.core.server_count <= 1:
                return
            await message.answer("Select server", reply_markup=self._server_keyboard())

        @self.router.callback_query(F.data.startswith("server:set:"))
        async def set_server(query: CallbackQuery) -> None:
            if not self._is_admin(query):
                return
            server_id = query.data.split(":", 2)[2]
            selected = await self.core.set_server(self._user_key(query), server_id)
            if query.message is not None:
                await query.message.answer(f"Server: {selected}", reply_markup=await self._main_keyboard(query))
            await query.answer()

        @self.router.message(F.text == STATUS_BTN)
        async def status(message: Message) -> None:
            if not self._is_admin(message):
                return
            msg = await message.answer(self.i18n.get("status_loading"))
            try:
                status_data = await self.core.get_status(self._user_key(message))
            except TargetUnavailable:
                await msg.edit_text("❌ server unavailable")
                return
            await msg.edit_text(format_system_status_html(self._status_title(status_data.host_name), status_data), parse_mode="HTML")

        @self.router.message(F.text.in_({DOCKER_BTN, LOGS_BTN}))
        async def docker_menu(message: Message) -> None:
            if not self._is_admin(message):
                return
            msg = await message.answer(self.i18n.get("docker_loading"))
            containers = await self._load_containers(msg, self._user_key(message))
            if containers is None:
                return
            mode = "logs" if message.text == LOGS_BTN else "manage"
            await msg.edit_text(format_container_lines(containers), reply_markup=self._container_list_keyboard(containers, 0, mode))

        @self.router.callback_query(F.data.startswith("docker:page:"))
        async def docker_page(query: CallbackQuery) -> None:
            if not self._is_admin(query) or query.message is None:
                await query.answer()
                return
            _, _, mode, page_text = query.data.split(":", 3)
            containers = await self._load_containers(query.message, self._user_key(query))
            if containers is None:
                await query.answer()
                return
            await query.message.edit_text(format_container_lines(containers), reply_markup=self._container_list_keyboard(containers, int(page_text), mode))
            await query.answer()

        @self.router.callback_query(F.data.startswith("docker:select:"))
        async def docker_select(query: CallbackQuery) -> None:
            if not self._is_admin(query) or query.message is None:
                await query.answer()
                return
            _, _, mode, page_text, index_text = query.data.split(":", 4)
            page = int(page_text)
            containers = await self._load_containers(query.message, self._user_key(query))
            if containers is None:
                await query.answer()
                return
            container = container_at_page_index(containers, page, int(index_text), CONTAINER_PAGE_SIZE)
            if container is None:
                await query.answer(self.i18n.get("docker_empty"))
                return
            if mode == "logs":
                try:
                    logs = await self.core.container_logs(self._user_key(query), container.name)
                    await query.message.answer(html_code_block(logs or self.i18n.get("logs_empty")), parse_mode="HTML")
                except Exception as exc:
                    log.exception("Docker logs failed")
                    await query.message.answer(f"{self.i18n.get('docker_error')}: {exc}")
                await query.answer()
                return
            await query.message.edit_text(f"{container.name} | {container.status} | {container.uptime}", reply_markup=self._container_actions_keyboard(page, int(index_text)))
            await query.answer()

        @self.router.callback_query(F.data == "docker:noop")
        async def docker_noop(query: CallbackQuery) -> None:
            await query.answer()

        @self.router.callback_query(F.data.startswith("docker:logs_at:"))
        async def docker_logs_at(query: CallbackQuery) -> None:
            if not self._is_admin(query) or query.message is None:
                await query.answer()
                return
            _, _, page_text, index_text = query.data.split(":", 3)
            containers = await self._load_containers(query.message, self._user_key(query))
            if containers is None:
                await query.answer()
                return
            container = container_at_page_index(containers, int(page_text), int(index_text), CONTAINER_PAGE_SIZE)
            if container is None:
                await query.answer(self.i18n.get("docker_empty"))
                return
            try:
                logs = await self.core.container_logs(self._user_key(query), container.name)
                await query.message.answer(html_code_block(logs or self.i18n.get("logs_empty")), parse_mode="HTML")
            except Exception as exc:
                log.exception("Docker logs failed")
                await query.message.answer(f"{self.i18n.get('docker_error')}: {exc}")
            await query.answer()

        @self.router.callback_query(F.data.startswith("docker:restart_at:"))
        async def docker_restart_at(query: CallbackQuery) -> None:
            if not self._is_admin(query) or query.message is None:
                await query.answer()
                return
            _, _, page_text, index_text = query.data.split(":", 3)
            containers = await self._load_containers(query.message, self._user_key(query))
            if containers is None:
                await query.answer()
                return
            container = container_at_page_index(containers, int(page_text), int(index_text), CONTAINER_PAGE_SIZE)
            if container is None:
                await query.answer(self.i18n.get("docker_empty"))
                return
            result = await self.core.restart_container(self._user_key(query), container.name)
            await query.message.answer(format_provider_result(result))
            await query.answer()

        @self.router.message(F.text == UNBAN_BTN)
        async def unban_menu(message: Message) -> None:
            if not self._is_admin(message):
                return
            keyboard = InlineKeyboardMarkup(
                inline_keyboard=[
                    [InlineKeyboardButton(text=self.i18n.get("unban_all"), callback_data="f2b:unban:all")],
                    [InlineKeyboardButton(text=self.i18n.get("unban_ips"), callback_data="f2b:unban:ips")],
                ]
            )
            await message.answer(self.i18n.get("unban_choose"), reply_markup=keyboard)

        @self.router.callback_query(F.data == "f2b:unban:all")
        async def unban_all(query: CallbackQuery) -> None:
            if not self._is_admin(query):
                return
            result = await self.core.unban_all(self._user_key(query))
            await query.message.answer(format_provider_result(result))
            await query.answer()

        @self.router.callback_query(F.data == "f2b:unban:ips")
        async def unban_ips_start(query: CallbackQuery, state: FSMContext) -> None:
            if not self._is_admin(query):
                return
            await state.set_state(UnbanStates.waiting_for_ips)
            await query.message.answer(self.i18n.get("unban_wait_ips"))
            await query.answer()

        @self.router.message(UnbanStates.waiting_for_ips)
        async def unban_ips_finish(message: Message, state: FSMContext) -> None:
            if not self._is_admin(message):
                return
            ips = parse_ip_input(message.text or "")
            if not ips:
                await message.answer(self.i18n.get("unban_no_valid_ips"))
                return
            result = await self.core.unban_ips(self._user_key(message), ips)
            await state.clear()
            await message.answer(format_provider_result(result))
