"""End-to-end proof that a genuinely third-party plugin - not one of the 5
bundled plugins, never touching a core file - works through the exact same
discovery/dispatch/routing/i18n path as a bundled one.

tests/fixtures/plugins/acme_thirdparty/ is that plugin: its own settings
field (with legacy_section-free PluginConfig persistence), its own
auto-namespaced route, its own widget, its own translation file, and an
on_boot hook receiving a real BridgeContext - all declared purely in its
own directory. This is the actual acceptance test for the plugin API v2
project: if this fixture needs a core-repo change to work, the API isn't
actually stable for third parties yet.
"""
import configparser
import json
from pathlib import Path

import pytest

from bridge_plugin_api import BridgeContext
from bridge_plugin_loader import PluginRegistry

FIXTURES_ROOT = Path(__file__).resolve().parent / "fixtures" / "plugins"


class _FakeRouter:
    def __init__(self):
        self.routes = {}

    def add_get(self, path, handler, **kw):
        self.routes[("GET", path)] = handler

    def add_post(self, path, handler, **kw):
        self.routes[("POST", path)] = handler

    def add_delete(self, path, handler, **kw):
        self.routes[("DELETE", path)] = handler


def _discover(cfg_path):
    return PluginRegistry.discover(
        [("user", FIXTURES_ROOT)], disabled_ids=set(), cfg_path=cfg_path,
    )


def test_third_party_plugin_loads_ok(tmp_path):
    reg = _discover(tmp_path / "config.ini")

    lp = reg.get("acme_thirdparty")
    assert lp is not None
    assert lp.state == "ok"
    assert lp.error is None
    assert lp.settings_errors == []
    assert lp.instance is not None


def test_third_party_plugin_settings_field_persists_without_any_core_wiring(tmp_path):
    cfg_path = tmp_path / "config.ini"
    reg = _discover(cfg_path)
    lp = reg.get("acme_thirdparty")

    assert lp.instance.cfg.get("acme_greeting") == "hi"  # its own declared default

    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read(cfg_path, encoding="utf-8")
    lp.instance.cfg.apply(cfg, {"acme_greeting": "hello there"})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)

    lp.instance.cfg.reload()
    assert lp.instance.cfg.get("acme_greeting") == "hello there"

    # Lands in its own [plugin:acme_thirdparty] section - not a section any
    # core file had to know to create.
    raw = cfg_path.read_text(encoding="utf-8")
    assert "[plugin:acme_thirdparty]" in raw
    assert "greeting = hello there" in raw


def test_third_party_plugin_route_is_auto_namespaced(tmp_path):
    reg = _discover(tmp_path / "config.ini")
    router = _FakeRouter()

    class _FakeBridge:
        def _json_cors(self, data, status=200):
            return data

    reg.register_all_routes(router, _FakeBridge())

    assert ("GET", "/kx/plugin/acme_thirdparty/hello") in router.routes
    handler = router.routes[("GET", "/kx/plugin/acme_thirdparty/hello")]
    result = handler(None)
    assert result["hello"] == "from acme"


def test_third_party_plugin_widget_asset_is_discovered(tmp_path):
    reg = _discover(tmp_path / "config.ini")
    lp = reg.get("acme_thirdparty")

    assert "hello" in lp.widget_assets
    asset = lp.widget_assets["hello"]
    assert asset["error"] is None
    assert asset["slot"] == "settings"
    assert "registerSlot" in asset["js"]


def test_third_party_plugin_lang_file_is_readable_on_disk(tmp_path):
    reg = _discover(tmp_path / "config.ini")
    lp = reg.get("acme_thirdparty")

    lang_path = Path(lp.path) / "lang" / "en.json"
    data = json.loads(lang_path.read_text(encoding="utf-8"))
    assert data["lbl_acme_greeting"] == "Greeting"


def test_third_party_plugin_on_boot_receives_a_real_bridge_context():
    reg = PluginRegistry.discover(
        [("user", FIXTURES_ROOT)], disabled_ids=set(), cfg_path=Path("/tmp/acme_unused.ini"),
    )
    lp = reg.get("acme_thirdparty")

    class _FakeBridge:
        _state = {}
        _current_job_id = None
        _store = None
        _ams_loaded_slot = -1
        _moonraker_kv_store = {}
        client = None

        def _find_config_path(self):
            return "/tmp/acme_unused.ini"

    ctx = BridgeContext(_FakeBridge(), "acme_thirdparty")
    assert lp.instance.boot_count == 0
    lp.instance.on_boot(ctx)
    assert lp.instance.boot_count == 1
    assert ctx.id == "acme_thirdparty"


@pytest.mark.asyncio
async def test_third_party_plugin_settings_survive_a_full_api_settings_post(client):
    """The same /api/settings flat-merge path documented in
    PLUGIN_DEVELOPMENT.md #9 - proven here against a plugin the core has
    never heard of, using the bridge's real plugin registry rather than a
    synthetic one, so this exercises the exact code path a live bridge
    boot would use."""
    c, bridge = client

    import tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        reg = PluginRegistry.discover(
            [("user", FIXTURES_ROOT)], disabled_ids=set(), cfg_path=config_path,
        )
        acme = reg.get("acme_thirdparty").instance
        bridge._service_plugins.append(acme)
        bridge._settings_capable_plugins.append(acme)
        try:
            resp = await c.post("/api/settings", json={
                "printer_ip": "192.168.1.50", "mqtt_port": 9883,
                "acme_greeting": "yo",
            })
            assert resp.status == 200

            content = config_path.read_text(encoding="utf-8")
            assert "[plugin:acme_thirdparty]" in content
            assert "greeting = yo" in content
        finally:
            bridge._service_plugins.remove(acme)
            bridge._settings_capable_plugins.remove(acme)
