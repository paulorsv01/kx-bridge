"""
bridge_plugin_endpoints.py - PluginEndpointsMixin for KobraXBridge.

The Settings -> Plugins management page: list every discovered plugin
(bundled + user, enabled + disabled + errored) and let the user toggle a
plugin on/off. Enable/disable writes config.ini and restarts the bridge -
the same model settings changes already use - rather than trying to hot-
load/unload a plugin, which aiohttp and Python's module system don't
support cleanly.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import asyncio
import configparser
import json
import logging
import re
from pathlib import Path

from aiohttp import web

log = logging.getLogger("bridge")

# Only "de", "en", "zh-cn" etc. - same shape the core web/translations/*.json
# files use. Guards against path traversal via the {code} route param.
_PLUGIN_LANG_CODE_RE = re.compile(r"^[a-z]{2}(-[a-z]{2})?$")


class PluginEndpointsMixin:
    def _plugin_summary(self, lp) -> dict:
        manifest = lp.manifest or {}
        instance = lp.instance
        summary = {
            "id": lp.id,
            "name": manifest.get("name", lp.id),
            "version": manifest.get("version", ""),
            "author": manifest.get("author", ""),
            "description": manifest.get("description", ""),
            "icon": manifest.get("icon", "🧩"),
            "homepage": manifest.get("homepage", ""),
            "license": manifest.get("license", ""),
            "kind": lp.kind,
            "source": lp.source,
            "state": lp.state,
            "error": lp.error,
            "settings_errors": lp.settings_errors,
            "configured": bool(instance and instance.is_configured()) if instance else False,
            "healthy": bool(instance and instance.health_check()) if instance else False,
            "fields": [],
            "widgets": [],
            "values": {},
        }
        if instance is not None and lp.state == "ok":
            try:
                # A schema error suppresses the settings card (fields/values
                # stay empty - see settings_errors) but never the plugin's
                # widgets or lifecycle hooks; a manifest mistake is a
                # developer-facing bug, not a reason to disable the plugin.
                if not lp.settings_errors:
                    summary["fields"] = instance.settings_fields()
                    summary["values"] = instance.settings_schema()
                summary["widgets"] = self._resolve_widgets(lp, instance.settings_widgets())
            except Exception as e:
                log.warning("Plugin %s: failed to read settings schema: %s", lp.id, e)
        return summary

    def _resolve_widgets(self, lp, widgets: list) -> list:
        """Enriches {"type": "custom", "id": <widget_id>} entries with the
        plugin-provided html/js loaded by the discovery pipeline
        (lp.widget_assets), so the frontend gets everything it needs to
        render the widget in a single /kx/plugins response - no separate
        asset request. Built-in widget types (spoolman_slots, kxgauge_test,
        obico_info) pass through unchanged; they're rendered by fixed,
        bridge-shipped JS, not plugin-provided code."""
        resolved = []
        for w in widgets:
            if not isinstance(w, dict) or w.get("type") != "custom":
                resolved.append(w)
                continue
            wid = w.get("id", "")
            asset = lp.widget_assets.get(wid)
            if asset is None:
                resolved.append({**w, "error": f"unknown widget id {wid!r}"})
                continue
            resolved.append({**w, "title": asset["title"], "html": asset["html"],
                              "js": asset["js"], "error": asset["error"],
                              "slot": asset.get("slot") or w.get("slot") or "settings",
                              "dashboard": asset.get("dashboard"),
                              "order": asset.get("order", 0)})
        return resolved

    async def handle_kx_plugins_list(self, request):
        """GET /kx/plugins"""
        plugins = [self._plugin_summary(lp) for lp in self._plugins.all()]
        plugins.sort(key=lambda p: (p["source"] != "bundled", p["name"].lower()))
        return self._json_cors({
            "plugins": plugins,
        })

    async def _handle_kx_plugins_set_enabled(self, request, enabled: bool):
        plugin_id = request.match_info.get("id", "")
        lp = self._plugins.get(plugin_id)
        if lp is None:
            return self._json_cors({"error": f"unknown plugin {plugin_id!r}"}, status=404)

        config_path = self._find_config_path()
        config_path.parent.mkdir(parents=True, exist_ok=True)
        cfg = configparser.ConfigParser(interpolation=None)
        if config_path.is_file():
            cfg.read(config_path, encoding="utf-8")
        if not cfg.has_section("plugins"):
            cfg.add_section("plugins")
        cfg.set("plugins", plugin_id, "1" if enabled else "0")
        with open(config_path, "w", encoding="utf-8") as f:
            cfg.write(f)

        log.info("Plugin %s %s - restarting bridge", plugin_id, "enabled" if enabled else "disabled")
        asyncio.get_event_loop().call_later(0.3, self._restart_bridge)
        return self._json_cors({"ok": True, "restart_required": True})

    async def handle_kx_plugins_enable(self, request):
        """POST /kx/plugins/{id}/enable"""
        return await self._handle_kx_plugins_set_enabled(request, True)

    async def handle_kx_plugins_disable(self, request):
        """POST /kx/plugins/{id}/disable"""
        return await self._handle_kx_plugins_set_enabled(request, False)

    async def handle_kx_plugin_lang(self, request):
        """GET /kx/plugins/{id}/lang/{code}.json

        Plugins ship their own translations under plugins/<id>/lang/<code>.json
        (same flat {key: string} shape as web/translations/<lang>.json) -
        each widget brings its own strings instead of relying on the core
        translation files, which don't know about plugin-specific keys.
        Missing file or unknown plugin -&gt; {} (empty object), never a 404 -
        the frontend's plugin.t() falls back to English, then to the raw
        key, so a missing translation is never fatal."""
        plugin_id = request.match_info.get("id", "")
        code = request.match_info.get("code", "")
        if not _PLUGIN_LANG_CODE_RE.match(code):
            return self._json_cors({}, status=200)
        lp = self._plugins.get(plugin_id)
        if lp is None or not lp.path:
            return self._json_cors({}, status=200)
        lang_path = Path(lp.path) / "lang" / f"{code}.json"
        try:
            # Path(lp.path) is the plugin's own discovered directory, and
            # code is regex-validated above - no user-controlled path
            # segment reaches the filesystem unvalidated.
            data = json.loads(lang_path.read_text(encoding="utf-8"))
            if not isinstance(data, dict):
                data = {}
        except (OSError, ValueError):
            data = {}
        return web.json_response(data, headers={"Cache-Control": "no-store"})
