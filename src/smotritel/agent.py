from __future__ import annotations

import logging
from typing import Awaitable, Callable

from aiohttp import web

from smotritel.core.targets import BaseTarget, dto_to_data

log = logging.getLogger(__name__)


Handler = Callable[[web.Request], Awaitable[web.StreamResponse]]


def create_agent_app(target: BaseTarget, api_token: str) -> web.Application:
    app = web.Application(middlewares=[auth_middleware(api_token)])
    app["target"] = target
    app.router.add_get("/status", status)
    app.router.add_get("/docker", docker_status)
    app.router.add_get(r"/docker/{name}/logs", docker_logs)
    app.router.add_post(r"/docker/{name}/restart", docker_restart)
    app.router.add_get("/fail2ban/banned", f2b_banned)
    app.router.add_post("/fail2ban/unban", f2b_unban)
    app.router.add_post("/fail2ban/unban-all", f2b_unban_all)
    return app


def auth_middleware(api_token: str) -> web.Middleware:
    @web.middleware
    async def middleware(request: web.Request, handler: Handler) -> web.StreamResponse:
        expected = f"Bearer {api_token}"
        if not api_token or request.headers.get("Authorization") != expected:
            return error_response("unauthorized", status=401)
        return await handler(request)

    return middleware


def success_response(data: object) -> web.Response:
    return web.json_response({"ok": True, "data": dto_to_data(data)})


def error_response(error: str, status: int = 500) -> web.Response:
    return web.json_response({"ok": False, "error": error}, status=status)


def target(request: web.Request) -> BaseTarget:
    return request.app["target"]


async def status(request: web.Request) -> web.Response:
    try:
        return success_response(await target(request).status())
    except Exception as exc:
        log.exception("Agent status failed")
        return error_response(str(exc))


async def docker_status(request: web.Request) -> web.Response:
    try:
        return success_response(await target(request).containers())
    except Exception as exc:
        log.exception("Agent Docker status failed")
        return error_response(str(exc))


async def docker_logs(request: web.Request) -> web.Response:
    try:
        logs = await target(request).container_logs(request.match_info["name"])
        return success_response({"logs": logs})
    except Exception as exc:
        log.exception("Agent Docker logs failed")
        return error_response(str(exc))


async def docker_restart(request: web.Request) -> web.Response:
    try:
        return success_response(await target(request).restart_container(request.match_info["name"]))
    except Exception as exc:
        log.exception("Agent Docker restart failed")
        return error_response(str(exc))


async def f2b_banned(request: web.Request) -> web.Response:
    try:
        return success_response(await target(request).banned())
    except Exception as exc:
        log.exception("Agent Fail2Ban banned failed")
        return error_response(str(exc))


async def f2b_unban(request: web.Request) -> web.Response:
    try:
        payload = await request.json()
        ips = payload.get("ips") if isinstance(payload, dict) else None
        if not isinstance(ips, list):
            return error_response("ips must be a list", status=400)
        return success_response(await target(request).unban_ips([str(ip) for ip in ips]))
    except Exception as exc:
        log.exception("Agent Fail2Ban unban failed")
        return error_response(str(exc))


async def f2b_unban_all(request: web.Request) -> web.Response:
    try:
        return success_response(await target(request).unban_all())
    except Exception as exc:
        log.exception("Agent Fail2Ban unban-all failed")
        return error_response(str(exc))