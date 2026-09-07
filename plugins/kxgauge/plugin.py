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

import aiohttp

from bridge_constants import DEFAULT_KXGAUGE_MAPPING, KXGAUGE_VALID_EMOTIONS
from bridge_plugins import ServicePlugin
from kxgauge_client import KXGaugeClient

log = logging.getLogger("bridge")


class KXGaugePlugin(ServicePlugin):
    name = "kxgauge"

    def __init__(self, args, printer_id: str = "1"):
        self._args = args
        self._printer_id = printer_id

        kg_url = (getattr(args, "kxgauge_url", "") or "").strip()
        kg_enabled = bool(int(getattr(args, "kxgauge_enabled", 0) or 0))
        try:
            kg_heat_peak = float(getattr(args, "kxgauge_heat_peak", 250) or 250)
        except (TypeError, ValueError):
            kg_heat_peak = 250.0
        self.client: KXGaugeClient | None = (
            KXGaugeClient(kg_url, kg_heat_peak) if (kg_enabled and kg_url) else None
        )
        self.mapping: dict[str, str] = dict(DEFAULT_KXGAUGE_MAPPING)

    def is_configured(self) -> bool:
        return bool(self.client)

    # ── lifecycle ────────────────────────────────────────────────────────────

    def on_boot(self, bridge) -> None:
        self.mapping = self.load_mapping_config(bridge)

    def load_mapping_config(self, bridge) -> dict[str, str]:
        """Reads [kxgauge_mapping] (kobra_state -> KXGauge emotion name) from
        config.ini. Falls back to DEFAULT_KXGAUGE_MAPPING for any state not
        present in the file, or entirely if the section is missing."""
        import configparser
        cfg_path = bridge._find_config_path()
        if not cfg_path.is_file():
            return dict(DEFAULT_KXGAUGE_MAPPING)
        cfg = configparser.ConfigParser(interpolation=None)
        cfg.read(cfg_path, encoding="utf-8")
        sec = "kxgauge_mapping"
        if not cfg.has_section(sec):
            return dict(DEFAULT_KXGAUGE_MAPPING)
        out = dict(DEFAULT_KXGAUGE_MAPPING)
        for key, value in cfg.items(sec):
            if value.strip():
                out[key] = value.strip().lower()
        return out

    def on_state_change(self, bridge, kobra_state: str) -> None:
        """Fires the mapped KXGauge emotion for a state set outside of
        on_mqtt_event (offline transitions in _poll_loop/run_bridge, which set
        bridge._state["kobra_state"] directly rather than through the MQTT
        print/report callback)."""
        if not self.client:
            return
        emotion = self.mapping.get(kobra_state)
        if emotion:
            self.client.set_emotion(emotion)

    def on_mqtt_event(self, bridge, topic: str, payload: dict) -> None:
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

    # ── settings integration ─────────────────────────────────────────────────

    def settings_fields(self) -> list[dict]:
        return [
            {"key": "kxgauge_url", "option": "url", "type": "url",
             "label_key": "settings_kxgauge_url", "default": ""},
            {"key": "kxgauge_enabled", "option": "enabled", "type": "bool",
             "label_key": "settings_kxgauge_enabled", "default": 0},
            {"key": "kxgauge_heat_peak", "option": "heat_peak", "type": "float",
             "label_key": "settings_kxgauge_heat_peak", "default": 250.0, "min": 0, "max": 400},
            {"key": "kxgauge_mapping", "section": "kxgauge_mapping", "type": "mapping",
             "label_key": "settings_kxgauge_mapping", "keys": list(DEFAULT_KXGAUGE_MAPPING.keys()),
             "value_options": sorted(KXGAUGE_VALID_EMOTIONS), "default": dict(DEFAULT_KXGAUGE_MAPPING)},
        ]

    def settings_widgets(self) -> list[dict]:
        return [{"type": "kxgauge_test"}]

    def settings_schema(self) -> dict:
        # kxgauge_mapping lives on the plugin instance, not on args, so this
        # field alone needs an override - the other three go through the
        # generic args-backed default via schema_to_payload.
        import bridge_plugin_schema as _schema
        payload = _schema.schema_to_payload(self, self._args)
        payload["kxgauge_enabled"] = int(bool(payload["kxgauge_enabled"]))
        payload["kxgauge_mapping"] = self.mapping
        return payload

    def config_sections(self) -> list[str]:
        return ["kxgauge", "kxgauge_mapping"]

    def apply_settings(self, bridge, data: dict, cfg) -> None:
        import bridge_plugin_schema as _schema
        _schema.apply_schema(self, data, cfg)
        if "kxgauge_mapping" in data:
            # apply_schema already wrote the coerced mapping into cfg
            # (section kxgauge_mapping); mirror it onto the instance so the
            # bridge's live state->emotion lookups reflect it immediately,
            # not only after the restart apply_settings() triggers.
            for state, emotion in cfg.items("kxgauge_mapping"):
                self.mapping[state] = emotion

    # ── routes ───────────────────────────────────────────────────────────────

    def register_routes(self, router, bridge) -> None:
        router.add_post("/api/kxgauge/test", lambda req: self.test_connection(bridge, req))

    async def test_connection(self, bridge, request):
        """Tests connectivity to the configured KXGauge display (GET /status)
        for the "Verbindung testen" button in Settings. Uses the URL from the
        request body if given (unsaved changes), else the configured one."""
        try:
            body = await request.json()
        except Exception:
            body = {}
        url = str(body.get("url", "")).strip() or (getattr(self._args, "kxgauge_url", "") or "")
        if not url:
            return bridge._json_cors({"error": "no KXGauge URL configured"}, status=400)
        try:
            async with aiohttp.ClientSession() as session:
                async with session.get(f"{url.rstrip('/')}/status", timeout=aiohttp.ClientTimeout(total=5)) as resp:
                    ok = resp.status == 200
                    data = await resp.json(content_type=None)
        except Exception as e:
            return bridge._json_cors({"error": f"KXGauge unreachable: {e}"}, status=502)
        if not ok:
            return bridge._json_cors({"error": f"KXGauge returned HTTP {resp.status}"}, status=502)
        return bridge._json_cors({"result": "ok", "emotion": (data or {}).get("emotion", "")})
