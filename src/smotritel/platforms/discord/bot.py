from __future__ import annotations

import logging
import time
from collections import defaultdict

import discord
from discord import app_commands

from smotritel.config import Settings
from smotritel.core import CoreService, TargetUnavailable
from smotritel.i18n import Localization
from smotritel.platforms.formatting import format_container_lines, format_provider_result, format_system_status_text, sorted_containers

log = logging.getLogger(__name__)


class RateLimiter:
    def __init__(self, cooldown_seconds: float = 2.0) -> None:
        self.cooldown_seconds = cooldown_seconds
        self._hits: dict[tuple[int, str], float] = defaultdict(float)

    def allow(self, user_id: int, action: str) -> bool:
        key = (user_id, action)
        now = time.monotonic()
        if now - self._hits[key] < self.cooldown_seconds:
            return False
        self._hits[key] = now
        return True


class DiscordPlatform:
    def __init__(self, settings: Settings, i18n: Localization, core: CoreService) -> None:
        intents = discord.Intents.default()
        self.client = discord.Client(intents=intents)
        self.tree = app_commands.CommandTree(self.client)
        self.settings = settings
        self.i18n = i18n
        self.core = core
        self.rate_limiter = RateLimiter()
        self._register()

    async def start(self) -> None:
        log.info("Starting Discord platform")
        await self.client.start(self.settings.discord_bot_token or "")

    async def close(self) -> None:
        await self.client.close()

    async def send_scheduled_report(self) -> None:
        parts: list[str] = []
        for server_id in self.core.server_ids():
            try:
                data = await self.core.status_for_server(server_id)
                title = f"{self.i18n.get('scheduled_report_title')}: {self._status_title(data.host_name)}"
                parts.append(format_system_status_text(title, data))
            except TargetUnavailable:
                parts.append(f"{server_id}\n\nserver unavailable")
            except Exception as exc:
                log.exception("Failed to collect Discord scheduled report for %s", server_id)
                parts.append(f"{server_id}\n\n{exc}")
        description = "\n\n------\n\n".join(parts)
        embed = discord.Embed(title=self.i18n.get("scheduled_report_title"), description=description[:4096], color=0x00FF00)
        for admin_id in self.settings.discord_admin_ids:
            try:
                user = await self.client.fetch_user(admin_id)
                await user.send(embed=embed)
            except Exception:
                log.exception("Failed to send Discord scheduled report to %s", admin_id)


    async def send_alert(self, server_id: str, message: str) -> None:
        for admin_id in self.settings.discord_admin_ids:
            try:
                user = await self.client.fetch_user(admin_id)
                await user.send(message)
            except Exception:
                log.exception("Failed to send Discord alert to %s", admin_id)
    def _is_admin(self, interaction: discord.Interaction) -> bool:
        return interaction.user.id in self.settings.discord_admin_ids

    def _status_title(self, host_name: str) -> str:
        return host_name.strip() or self.i18n.get("server_fallback")

    def _user_key(self, interaction: discord.Interaction) -> str:
        return f"discord:{interaction.user.id}"

    def _register(self) -> None:
        server_group = app_commands.Group(name="server", description="Server selection")
        docker_group = app_commands.Group(name="docker", description="Docker commands")

        @self.client.event
        async def on_ready() -> None:
            await self.tree.sync()
            log.info("Discord platform is ready as %s", self.client.user)

        @server_group.command(name="select", description="Select active server")
        async def server_select(interaction: discord.Interaction, server_id: str) -> None:
            if not await self._guard(interaction, "server_select"):
                return
            try:
                selected = await self.core.set_server(self._user_key(interaction), server_id)
            except Exception as exc:
                await interaction.response.send_message(f"Error: {exc}", ephemeral=True)
                return
            await interaction.response.send_message(f"Server: {selected}", ephemeral=True)

        @self.tree.command(name="servers", description="Show node health")
        async def servers(interaction: discord.Interaction) -> None:
            if not await self._guard(interaction, "servers"):
                return
            lines = []
            for state in self.core.node_health_all():
                marker = "✅" if state.online else "❌"
                latency = f"{state.latency_ms:.0f} ms" if state.latency_ms is not None else "—"
                error = f" — {state.error}" if state.error and not state.online else ""
                lines.append(f"{marker} **{state.server_id}**: {latency}{error}")
            await interaction.response.send_message("\n".join(lines) or "No servers", ephemeral=True)

        @self.tree.command(name="status", description="Show server status")
        async def status(interaction: discord.Interaction) -> None:
            if not await self._guard(interaction, "status"):
                return
            try:
                data = await self.core.get_status(self._user_key(interaction))
            except TargetUnavailable:
                await interaction.response.send_message("server unavailable", ephemeral=True)
                return
            color = 0xFF0000 if data.cpu_percent > 90 else 0x00FF00
            embed = discord.Embed(title=self._status_title(data.host_name), description=format_system_status_text("", data), color=color)
            await interaction.response.send_message(embed=embed, ephemeral=True)

        @docker_group.command(name="list", description="Show Docker containers")
        async def docker_list(interaction: discord.Interaction) -> None:
            if not await self._guard(interaction, "docker_list"):
                return
            try:
                containers = sorted_containers(await self.core.containers(self._user_key(interaction)))
            except TargetUnavailable:
                await interaction.response.send_message("server unavailable", ephemeral=True)
                return
            except Exception as exc:
                await interaction.response.send_message(f"{self.i18n.get('docker_error')}: {exc}", ephemeral=True)
                return
            if not containers:
                await interaction.response.send_message(self.i18n.get("docker_empty"), ephemeral=True)
                return
            color = 0x00FF00 if all(c.is_healthy for c in containers) else 0xFF0000
            embed = discord.Embed(title="Docker", description=format_container_lines(containers), color=color)
            await interaction.response.send_message(embed=embed, ephemeral=True)

        @docker_group.command(name="restart", description="Restart Docker container")
        async def docker_restart(interaction: discord.Interaction, name: str) -> None:
            if not await self._guard(interaction, f"docker_restart:{name}"):
                return
            try:
                result = await self.core.restart_container(self._user_key(interaction), name)
            except TargetUnavailable:
                await interaction.response.send_message("server unavailable", ephemeral=True)
                return
            await interaction.response.send_message(format_provider_result(result), ephemeral=True)

        @self.tree.command(name="unban_all", description="Unban all Fail2Ban IPs")
        async def unban_all_command(interaction: discord.Interaction) -> None:
            if not await self._guard(interaction, "f2b_unban_all_command"):
                return
            result = await self.core.unban_all(self._user_key(interaction))
            await interaction.response.send_message(format_provider_result(result), ephemeral=True)

        @self.tree.command(name="unban_ips", description="Unban specific Fail2Ban IPs")
        async def unban_ips_command(interaction: discord.Interaction, ips: str) -> None:
            if not await self._guard(interaction, "f2b_unban_ips_command"):
                return
            from smotritel.core import parse_ip_input

            parsed = parse_ip_input(ips)
            if not parsed:
                await interaction.response.send_message(self.i18n.get("unban_no_valid_ips"), ephemeral=True)
                return
            result = await self.core.unban_ips(self._user_key(interaction), parsed)
            await interaction.response.send_message(format_provider_result(result), ephemeral=True)


        @self.tree.command(name="panic", description="Enable or disable panic alerts")
        async def panic(interaction: discord.Interaction, enabled: bool | None = None) -> None:
            if not self._is_admin(interaction):
                await interaction.response.send_message(self.i18n.get("access_denied"), ephemeral=True)
                return
            if enabled is None:
                state = "enabled" if self.core.panic_enabled else "disabled"
                await interaction.response.send_message(f"Panic mode is {state}", ephemeral=True)
                return
            self.core.set_panic_enabled(enabled)
            state = "enabled" if enabled else "disabled"
            await interaction.response.send_message(f"Panic mode {state}", ephemeral=True)

        self.tree.add_command(server_group)
        self.tree.add_command(docker_group)

    async def _guard(self, interaction: discord.Interaction, action: str) -> bool:
        if not self._is_admin(interaction):
            await interaction.response.send_message(self.i18n.get("access_denied"), ephemeral=True)
            return False
        if not self.rate_limiter.allow(interaction.user.id, action):
            await interaction.response.send_message("Slow down a little.", ephemeral=True)
            return False
        return True
