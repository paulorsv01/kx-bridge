"""
bridge_obico.py - ObicoPlugin for KobraXBridge.

Obico (moonraker-obico, a separate third-party print-monitoring/AI-defect
container) talks to KX-Bridge as if it were real Moonraker. Most of that
compatibility surface is generic Moonraker-protocol emulation shared with
other clients (Mobileraker, mainsail) and stays in bridge_moonraker.py /
bridge_endpoints.py rather than being pulled in here.

This plugin owns only the one genuinely Obico-specific, cleanly isolated
piece: the "obico" namespace branch of the in-memory Moonraker KV store
(moonraker-obico persists its own plugin settings there). It has no client,
no config.ini section, and no lifecycle - a ProtocolShimPlugin.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

from aiohttp import web

from bridge_plugins import ProtocolShimPlugin


class ObicoPlugin(ProtocolShimPlugin):
    name = "obico"

    def settings_widgets(self) -> list[dict]:
        return [{"type": "obico_info"}]

    def register_routes(self, router, bridge) -> None:
        # No routes of its own - handle_database_item is invoked via dispatch
        # from bridge_endpoints.handle_moonraker_database, alongside the
        # lane_data/mainsail/AFC namespace branches, since they all share the
        # same /server/database/item endpoint.
        pass

    def handle_database_item(self, bridge, key: str):
        """GET /server/database/item?namespace=obico[&key=...] — in-memory KV
        store for moonraker-obico's own plugin settings (key=printer_id etc.)."""
        store = bridge._moonraker_kv_store.setdefault("obico", {})
        if key and key in store:
            return web.json_response({
                "result": {"namespace": "obico", "key": key, "value": store[key]}
            })
        return web.json_response({
            "result": {"namespace": "obico", "key": key, "value": store if not key else None}
        })
