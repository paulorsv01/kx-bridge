"""
plugin.py - MqttDebugPlugin for KobraXBridge.

Diagnostic tool: a standalone debug console (own page, own link from
Settings → Plugins) that sends arbitrary Anycubic MQTT commands to the
printer and shows a live packet log. Built for reverse-engineering unknown
commands (e.g. verifying whether a given firmware supports
`extrudeControl`) without writing a throwaway script each time.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import asyncio
import logging
import os
import time
from collections import deque

from aiohttp import web

from bridge_plugins import ServicePlugin

log = logging.getLogger("bridge")

_LOG_MAXLEN = 200
_CONSOLE_HTML_PATH = os.path.join(os.path.dirname(__file__), "console.html")


class MqttDebugPlugin(ServicePlugin):
    name = "mqtt_debug"

    def __init__(self, cfg, printer_id: str = "1"):
        self.cfg = cfg
        self._printer_id = printer_id
        # Ring buffer of recent MQTT traffic (both directions) - survives
        # UI reloads/tab switches, unlike an in-page JS-only log.
        self._log: deque = deque(maxlen=_LOG_MAXLEN)

    def is_configured(self) -> bool:
        return True

    def health_check(self) -> bool:
        return True

    # ── lifecycle ────────────────────────────────────────────────────────────

    def on_boot(self, ctx) -> None:
        # ctx.mqtt.subscribe() chains onto any existing wildcard callback for
        # us (loader-owned, see bridge_plugin_api._MqttView) - no more manual
        # client.callbacks["*"] juggling here.
        def _on_raw(topic: str, payload: dict):
            self._log.append({
                "ts": time.time(),
                "dir": "rx",
                "topic": topic,
                "payload": payload,
            })
        ctx.mqtt.subscribe(_on_raw)

    # ── settings integration ─────────────────────────────────────────────────

    def settings_widgets(self) -> list[dict]:
        # Just a link into the standalone /kx/mqtt-debug/console page - this
        # tool doesn't belong on the main dashboard (it's a raw MQTT command
        # sender, not something to glance at during normal use).
        return [
            {"type": "custom", "id": "link"},
        ]

    # ── routes ───────────────────────────────────────────────────────────────

    def register_routes(self, router, ctx) -> None:
        router.add_get("/kx/plugin/mqtt_debug/console", self.handle_console)
        router.add_get("/kx/plugin/mqtt_debug/log", lambda req: self.handle_log(ctx, req))
        router.add_post("/kx/plugin/mqtt_debug/log/clear", lambda req: self.handle_clear_log(ctx, req))
        router.add_post("/kx/plugin/mqtt_debug/send", lambda req: self.handle_send(ctx, req))

    async def handle_console(self, request):
        """GET /kx/mqtt-debug/console — standalone debug page (own tab, not
        embedded in the dashboard). Plain HTML/JS, no plugin runtime needed
        since this isn't rendered inside the main app shell."""
        try:
            with open(_CONSOLE_HTML_PATH, encoding="utf-8") as f:
                html = f.read()
        except OSError as e:
            return web.Response(text=f"console.html missing: {e}", status=500)
        return web.Response(text=html, content_type="text/html", charset="utf-8")

    async def handle_log(self, ctx, request):
        """GET /kx/mqtt-debug/log?since=<epoch_seconds> — returns buffered
        packets newer than `since` (or all buffered packets if omitted)."""
        try:
            since = float(request.rel_url.query.get("since", "0"))
        except (TypeError, ValueError):
            since = 0.0
        entries = [e for e in self._log if e["ts"] > since]
        return ctx.json({"log": entries, "now": time.time()})

    async def handle_clear_log(self, ctx, request):
        """POST /kx/mqtt-debug/log/clear"""
        self._log.clear()
        return ctx.json({"result": "ok"})

    async def handle_send(self, ctx, request):
        """POST /kx/mqtt-debug/send
        Body: {"msg_type": "extrudeControl", "action": "getInfo",
               "data": {...} | null, "timeout": 5.0, "web": false}

        `web=true` uses the fire-and-forget web/printer topic
        (client.publish_web) instead of the default slicer/printer
        request/response topic (client.publish) - needed for state-changing
        commands the printer only accepts on web/printer (e.g. AMS setInfo;
        possibly also extrudeControl/switchChannel)."""
        try:
            body = await request.json()
        except Exception:
            return ctx.error("invalid JSON", status=400)

        msg_type = str(body.get("msg_type", "")).strip()
        action = str(body.get("action", "")).strip()
        if not msg_type or not action:
            return ctx.error("msg_type and action are required", status=400)
        data = body.get("data")
        use_web = bool(body.get("web"))

        sent_entry = {
            "ts": time.time(), "dir": "tx",
            "topic": f"{msg_type}/{action}" + (" (web)" if use_web else ""),
            "payload": {"type": msg_type, "action": action, "data": data},
        }
        self._log.append(sent_entry)

        loop = asyncio.get_event_loop()

        if use_web:
            await loop.run_in_executor(None, ctx.mqtt.publish_web, msg_type, action, data)
            return ctx.json({"result": "sent", "waited_for_reply": False})

        try:
            timeout = float(body.get("timeout", 5.0))
        except (TypeError, ValueError):
            timeout = 5.0
        timeout = max(0.5, min(30.0, timeout))

        result = await loop.run_in_executor(
            None, ctx.mqtt.publish, msg_type, action, data, timeout
        )
        return ctx.json({
            "result": result,
            "waited_for_reply": True,
            "timed_out": result is None,
        })
