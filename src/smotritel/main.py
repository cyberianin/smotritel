from __future__ import annotations

import asyncio
import logging
import signal
from contextlib import suppress

from aiohttp import web
from apscheduler.schedulers.asyncio import AsyncIOScheduler

from .agent import create_agent_app
from .alerts import AlertManager
from .config import Settings, ServerConfig
from .core import CoreService, DockerProvider, Fail2BanProvider, LocalTarget, RemoteTarget, SQLiteStore, SystemMonitor
from .i18n import Localization

logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s")
log = logging.getLogger(__name__)


async def amain() -> None:
    settings = Settings.from_env()
    i18n = Localization(settings.app_lang)
    if settings.mode == "agent":
        await run_agent(settings)
        return
    await run_hub(settings, i18n)


async def run_agent(settings: Settings) -> None:
    if not settings.api_token:
        raise RuntimeError("MODE=agent requires API_TOKEN")
    target = build_local_target(settings)
    app = create_agent_app(target, settings.api_token)
    runner = web.AppRunner(app)
    await runner.setup()
    site = web.TCPSite(runner, "0.0.0.0", settings.port)
    await site.start()
    log.info("Smotritel agent %s listening on port %s", settings.server_id, settings.port)
    stop_event = _install_stop_event()
    try:
        await stop_event.wait()
    finally:
        await runner.cleanup()
        await target.close()


async def run_hub(settings: Settings, i18n: Localization) -> None:
    if settings.servers:
        target_summary = ", ".join(f"{server.id} ({server.name})" for server in settings.servers)
    else:
        target_summary = f"{settings.server_id} ({settings.server_name})"
    log.info("Hub targets: %s", target_summary)
    core = CoreService(build_targets(settings), SQLiteStore(settings.db_path))
    scheduler = AsyncIOScheduler()
    stop_event = _install_stop_event()
    platforms = []

    if settings.tg_bot_token:
        from .telegram_ui import TelegramPlatform

        platforms.append(TelegramPlatform(settings, i18n, core))
    else:
        log.info("Telegram token is empty; Telegram platform skipped")

    if settings.discord_bot_token:
        from .platforms.discord import DiscordPlatform

        platforms.append(DiscordPlatform(settings, i18n, core))
    else:
        log.info("Discord token is empty; Discord platform skipped")

    if not platforms:
        await core.close()
        raise RuntimeError("MODE=hub requires BOT_TOKEN/TG_BOT_TOKEN or DISCORD_BOT_TOKEN")

    async def scheduled_report() -> None:
        await asyncio.gather(
            *(platform.send_scheduled_report() for platform in platforms if hasattr(platform, "send_scheduled_report")),
            return_exceptions=True,
        )

    alert_manager = AlertManager(core, settings.alerts, platforms)
    tasks = [asyncio.create_task(platform.start()) for platform in platforms]
    if settings.alerts.enabled:
        tasks.append(asyncio.create_task(alert_manager.run()))
    scheduler_started = False
    try:
        scheduler.add_job(scheduled_report, "interval", hours=settings.monitor_interval_hours)
        scheduler.start()
        scheduler_started = True
        await stop_event.wait()
    finally:
        alert_manager.stop()
        if scheduler_started:
            scheduler.shutdown(wait=False)
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        await asyncio.gather(*(platform.close() for platform in platforms), return_exceptions=True)
        await core.close()


def build_targets(settings: Settings):
    if not settings.servers:
        target = build_local_target(settings)
        return {settings.server_id: target}
    targets = {}
    for server in settings.servers:
        if not server.url:
            log.warning("Server %s has no URL; using local target", server.id)
            targets[server.id] = build_local_target_for_server(settings, server)
            continue
        if not server.token:
            raise RuntimeError(f"Server {server.id} requires token")
        targets[server.id] = RemoteTarget(server.id, server.name, server.url, server.token)
    return targets


def build_local_target(settings: Settings) -> LocalTarget:
    return build_local_target_for_server(settings, ServerConfig(settings.server_id, settings.server_name))


def build_local_target_for_server(settings: Settings, server: ServerConfig) -> LocalTarget:
    return LocalTarget(
        server.id,
        server.name,
        SystemMonitor(),
        DockerProvider(settings.self_container_name),
        Fail2BanProvider(settings.f2b_sock_path),
    )


def _install_stop_event() -> asyncio.Event:
    stop_event = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        with suppress(NotImplementedError):
            loop.add_signal_handler(sig, stop_event.set)
    return stop_event


def run() -> None:
    asyncio.run(amain())
