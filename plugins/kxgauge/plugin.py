"""
bridge_kxgauge.py - KXGaugePlugin for KobraXBridge.

KXGauge is a small ESP32 round-face display (https://gitea.it-drui.de/viewit/kxgauge)
with a GET-only HTTP API and no push/websocket - the bridge has to actively
poke it on printer state/temp changes. Owns the client, the kobra_state ->
emotion mapping, and the /api/kxgauge/test connectivity endpoint.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import logging
import time

import aiohttp

from bridge_constants import DEFAULT_KXGAUGE_MAPPING, KXGAUGE_VALID_EMOTIONS
from bridge_plugins import ServicePlugin
from kxgauge_client import KXGaugeClient

log = logging.getLogger("bridge")

# Sources for the optional text label (see kxgauge_client.set_text /
# firmware's planned /text/<value> endpoint). Deliberately a small, named
# set rather than letting the user type a format string - "off" is the
# default so existing installations keep behaving exactly as before this
# field existed. Adding a new source later is one more option here plus
# one more branch in _text_for_source, never a firmware change.
KXGAUGE_TEXT_SOURCES = ("off", "clock", "remain_time", "progress")


class KXGaugePlugin(ServicePlugin):
    name = "kxgauge"

    def __init__(self, cfg, printer_id: str = "1"):
        self.cfg = cfg
        self._printer_id = printer_id

        kg_url = (cfg.kxgauge_url or "").strip()
        kg_enabled = bool(cfg.kxgauge_enabled)
        try:
            kg_heat_peak = float(cfg.kxgauge_heat_peak or 250)
        except (TypeError, ValueError):
            kg_heat_peak = 250.0
        self.client: KXGaugeClient | None = (
            KXGaugeClient(kg_url, kg_heat_peak) if (kg_enabled and kg_url) else None
        )
        # cfg.kxgauge_mapping already merges [kxgauge_mapping] (legacy) with
        # [plugin:kxgauge] map_* overrides and DEFAULT_KXGAUGE_MAPPING - see
        # PluginConfig._resolve_mapping_field(). No separate load step needed.
        self.mapping: dict[str, str] = dict(cfg.kxgauge_mapping)

    def is_configured(self) -> bool:
        return bool(self.client)

    def on_state_change(self, ctx, kobra_state: str) -> None:
        """Fires the mapped KXGauge emotion for a state set outside of
        on_mqtt_event (offline transitions in _poll_loop/run_bridge, which set
        bridge._state["kobra_state"] directly rather than through the MQTT
        print/report callback)."""
        if not self.client:
            return
        emotion = self.mapping.get(kobra_state)
        if emotion:
            self.client.set_emotion(emotion)

    def on_mqtt_event(self, ctx, topic: str, payload: dict) -> None:
        if not self.client:
            return
        if topic == "tempature/report":
            d = payload.get("data") or {}
            self.client.set_heat_celsius(float(d.get("curr_nozzle_temp", 0)))
        elif topic == "print/report":
            kobra_state = payload.get("state", "")
            if kobra_state:
                emotion = self.mapping.get(kobra_state)
                if emotion:
                    self.client.set_emotion(emotion)

    def on_poll_tick(self, ctx, box_data, activity_map) -> None:
        """The text label's data (clock, remaining time, progress) isn't
        tied to any MQTT event - the clock changes on its own, and the
        other two should stay current even between print/report messages.
        on_poll_tick (every poll_interval, default 3s) is the only hook
        that fires regardless of MQTT traffic. The client's own set_text()
        dedupes against the last string actually sent, so a 3s tick
        producing the same minute/percentage repeatedly costs nothing
        beyond this cheap formatting."""
        if not self.client:
            return
        source = self.cfg.kxgauge_text_source
        if source == "off":
            return
        text = self._text_for_source(ctx, source)
        if text is not None:
            self.client.set_text(text)

    def _text_for_source(self, ctx, source: str) -> str | None:
        if source == "clock":
            return time.strftime("%H:%M")
        if source == "remain_time":
            seconds = ctx.state.get("remain_time") or 0
            if seconds <= 0:
                return ""
            h, rem = divmod(int(seconds), 3600)
            m = rem // 60
            return f"{h}h{m:02d}m" if h else f"{m}m"
        if source == "progress":
            pct = ctx.state.get("progress") or 0
            return f"{round(pct * 100)}%" if pct else ""
        return None

    # ── settings integration ─────────────────────────────────────────────────

    @classmethod
    def settings_fields(cls) -> list[dict]:
        # legacy_section/legacy_option let PluginConfig keep reading an
        # existing installation's [kxgauge]/[kxgauge_mapping] sections until
        # the one-time migration copies the three scalar fields into
        # [plugin:kxgauge] - the mapping field is always read live from both
        # sections (see PluginConfig._resolve_mapping_field), never migrated.
        return [
            {"key": "kxgauge_url", "option": "url", "type": "url",
             "legacy_section": "kxgauge", "legacy_option": "url",
             "label_key": "settings_kxgauge_url", "default": ""},
            {"key": "kxgauge_enabled", "option": "enabled", "type": "bool",
             "legacy_section": "kxgauge", "legacy_option": "enabled",
             "label_key": "settings_kxgauge_enabled", "default": 0},
            {"key": "kxgauge_heat_peak", "option": "heat_peak", "type": "float",
             "legacy_section": "kxgauge", "legacy_option": "heat_peak",
             "label_key": "settings_kxgauge_heat_peak", "default": 250.0, "min": 0, "max": 400},
            {"key": "kxgauge_mapping", "option": "map", "type": "mapping",
             "legacy_section": "kxgauge_mapping",
             "label_key": "settings_kxgauge_mapping", "keys": list(DEFAULT_KXGAUGE_MAPPING.keys()),
             "value_options": sorted(KXGAUGE_VALID_EMOTIONS), "default": dict(DEFAULT_KXGAUGE_MAPPING)},
            {"key": "kxgauge_text_source", "option": "text_source", "type": "enum",
             "label_key": "settings_kxgauge_text_source",
             "options": list(KXGAUGE_TEXT_SOURCES), "default": "off"},
        ]

    def settings_widgets(self) -> list[dict]:
        return [{"type": "kxgauge_test"}]

    def on_settings_changed(self, ctx) -> None:
        """Mirrors the freshly-saved mapping onto the live instance, so the
        bridge's state->emotion lookups reflect it immediately rather than
        only after the restart a settings save already triggers anyway."""
        self.mapping = dict(self.cfg.kxgauge_mapping)

    # ── routes ───────────────────────────────────────────────────────────────

    def register_routes(self, router, ctx) -> None:
        router.add_post("/kx/plugin/kxgauge/test", lambda req: self.test_connection(ctx, req))

    async def test_connection(self, ctx, request):
        """Tests connectivity to the configured KXGauge display (GET /status)
        for the "Verbindung testen" button in Settings. Uses the URL from the
        request body if given (unsaved changes), else the configured one."""
        try:
            body = await request.json()
        except Exception:
            body = {}
        url = str(body.get("url", "")).strip() or (self.cfg.kxgauge_url or "")
        if not url:
            return ctx.error("no KXGauge URL configured", status=400)
        try:
            async with aiohttp.ClientSession() as session:
                async with session.get(f"{url.rstrip('/')}/status", timeout=aiohttp.ClientTimeout(total=5)) as resp:
                    ok = resp.status == 200
                    data = await resp.json(content_type=None)
        except Exception as e:
            return ctx.error(f"KXGauge unreachable: {e}", status=502)
        if not ok:
            return ctx.error(f"KXGauge returned HTTP {resp.status}", status=502)
        return ctx.json({"result": "ok", "emotion": (data or {}).get("emotion", "")})
