"""GET /kx/plugins resolves {"type": "custom", "id": ...} widget entries
with the plugin-provided html/js inline, so the frontend can render a
plugin's own widget from a single response - no separate asset fetch.
"""
import json
import pathlib
import tempfile

import pytest


def _make_custom_widget_plugin(root: pathlib.Path, plugin_id="customplug"):
    from bridge_plugin_loader import PLUGIN_API_VERSION
    d = root / plugin_id
    d.mkdir(parents=True)
    (d / "plugin.json").write_text(json.dumps({
        "id": plugin_id, "api_version": PLUGIN_API_VERSION, "name": "Custom Plug",
        "version": "1.0.0", "kind": "shim", "entry": "plugin:MyShim",
    }), encoding="utf-8")
    (d / "__init__.py").write_text("", encoding="utf-8")
    (d / "plugin.py").write_text(
        "from bridge_plugins import ProtocolShimPlugin\n"
        "class MyShim(ProtocolShimPlugin):\n"
        "    def register_routes(self, router, bridge):\n"
        "        pass\n"
        "    def settings_widgets(self):\n"
        "        return [{'type': 'custom', 'id': 'temp_display'}]\n",
        encoding="utf-8",
    )
    wdir = d / "widgets" / "temp_display"
    wdir.mkdir(parents=True)
    (wdir / "widget.json").write_text(json.dumps({"title": "Temp Display"}), encoding="utf-8")
    (wdir / "template.html").write_text("<div id='t'>--</div>", encoding="utf-8")
    (wdir / "script.js").write_text("KXWidget.container.querySelector('#t').textContent='ok';",
                                     encoding="utf-8")
    return d


@pytest.mark.asyncio
async def test_kx_plugins_resolves_custom_widget_html_and_js(client, monkeypatch):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        plugins_root = pathlib.Path(tmpdir)
        _make_custom_widget_plugin(plugins_root)

        from bridge_plugin_loader import PluginRegistry
        bridge._plugins = PluginRegistry.discover(
            [("user", plugins_root)], disabled_ids=set(), cfg_path=bridge._find_config_path(), printer_id="1",
        )

        resp = await c.get("/kx/plugins")
        data = await resp.json()

    plugin = next(p for p in data["plugins"] if p["id"] == "customplug")
    assert plugin["state"] == "ok"
    widget = plugin["widgets"][0]
    assert widget["type"] == "custom"
    assert widget["id"] == "temp_display"
    assert widget["title"] == "Temp Display"
    assert "id='t'" in widget["html"]
    assert "KXWidget" in widget["js"]
    assert widget["error"] is None


@pytest.mark.asyncio
async def test_kx_plugins_marks_unknown_custom_widget_id(client):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        plugins_root = pathlib.Path(tmpdir)
        d = plugins_root / "badref"
        d.mkdir(parents=True)
        from bridge_plugin_loader import PLUGIN_API_VERSION
        (d / "plugin.json").write_text(json.dumps({
            "id": "badref", "api_version": PLUGIN_API_VERSION, "name": "Bad Ref",
            "version": "1.0.0", "kind": "shim", "entry": "plugin:MyShim",
        }), encoding="utf-8")
        (d / "__init__.py").write_text("", encoding="utf-8")
        (d / "plugin.py").write_text(
            "from bridge_plugins import ProtocolShimPlugin\n"
            "class MyShim(ProtocolShimPlugin):\n"
            "    def register_routes(self, router, bridge):\n"
            "        pass\n"
            "    def settings_widgets(self):\n"
            "        return [{'type': 'custom', 'id': 'does_not_exist'}]\n",
            encoding="utf-8",
        )
        # No widgets/ directory at all - declared widget id has no assets.

        from bridge_plugin_loader import PluginRegistry
        bridge._plugins = PluginRegistry.discover(
            [("user", plugins_root)], disabled_ids=set(), cfg_path=bridge._find_config_path(), printer_id="1",
        )

        resp = await c.get("/kx/plugins")
        data = await resp.json()

    plugin = next(p for p in data["plugins"] if p["id"] == "badref")
    widget = plugin["widgets"][0]
    assert widget["error"] is not None


@pytest.mark.asyncio
async def test_kx_plugins_passes_through_builtin_widget_types_unchanged(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    # Spoolman migrated to custom (slot-based) widgets - kxgauge_test is the
    # remaining built-in widget type with no plugin-provided html/js.
    kxgauge = next(p for p in data["plugins"] if p["id"] == "kxgauge")
    widget = next(w for w in kxgauge["widgets"] if w["type"] == "kxgauge_test")
    assert "html" not in widget  # built-in widgets are rendered by fixed bridge JS, not html/js payload
