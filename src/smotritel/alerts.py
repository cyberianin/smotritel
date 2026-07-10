from __future__ import annotations

import asyncio
import logging
import time
from dataclasses import dataclass, field
from typing import Protocol

from smotritel.config import AlertSettings
from smotritel.core.service import CoreService

log = logging.getLogger(__name__)


class AlertPlatform(Protocol):
    async def send_alert(self, server_id: str, message: str) -> None: ...


@dataclass
class AlertState:
    failures: int = 0
    next_alert_at: float = 0.0
    down: bool = False


@dataclass
class AlertManager:
    core: CoreService
    settings: AlertSettings
    platforms: list[AlertPlatform]
    _states: dict[str, AlertState] = field(default_factory=dict)
    _stop_event: asyncio.Event = field(default_factory=asyncio.Event)

    async def run(self) -> None:
        if not self.settings.enabled:
            return
        while not self._stop_event.is_set():
            await self.check_once()
            try:
                await asyncio.wait_for(self._stop_event.wait(), timeout=self.settings.check_interval_seconds)
            except asyncio.TimeoutError:
                pass

    def stop(self) -> None:
        self._stop_event.set()

    async def check_once(self) -> None:
        for server_id in self.core.server_ids():
            try:
                await self.core.status_for_server(server_id)
            except Exception:
                await self._mark_down(server_id)
            else:
                self._mark_up(server_id)

    async def _mark_down(self, server_id: str) -> None:
        state = self._states.setdefault(server_id, AlertState())
        state.failures += 1
        state.down = True
        if not self.core.panic_enabled or self.core.is_alert_acknowledged(server_id):
            return
        now = time.monotonic()
        if now < state.next_alert_at:
            return
        await self._send(server_id, f"❌ {server_id} недоступен")
        interval = self.settings.fast_interval_seconds if state.failures <= self.settings.fast_attempts else self.settings.slow_interval_seconds
        state.next_alert_at = now + interval

    def _mark_up(self, server_id: str) -> None:
        state = self._states.setdefault(server_id, AlertState())
        if state.down:
            self.core.clear_alert_acknowledgement(server_id)
        state.failures = 0
        state.next_alert_at = 0.0
        state.down = False

    async def _send(self, server_id: str, message: str) -> None:
        await asyncio.gather(*(platform.send_alert(server_id, message) for platform in self.platforms), return_exceptions=True)