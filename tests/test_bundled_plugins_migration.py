"""Regression: Spoolman/KXGauge/Obico now ship as plugins/<id>/ packages,
discovered through the same PluginRegistry.discover() path as any
third-party plugin (dogfooding) instead of being constructed directly in
KobraXBridge.__init__.

Covers: the three bundled plugins load from the real repo plugins/
directory, bridge._spoolman_plugin/_kxgauge_plugin/_obico_plugin are None
(not a crash) when a plugin is disabled via config.ini, and the
null-object call sites (lane_data gate_spool_id, the obico database
namespace) degrade gracefully rather than raising.
"""
import pathlib
import tempfile

import pytest

from kobrax_moonraker_bridge import KobraXBridge, _disabled_plugin_ids
from tests.conftest import make_args, make_mock_client


def test_bundled_plugins_load_from_real_plugins_directory():
    bridge = KobraXBridge(make_mock_client(), args=make_args())

    ids = {lp.id for lp in bridge._plugins.all()}
    assert {"spoolman", "kxgauge", "obico"} <= ids
    for pid in ("spoolman", "kxgauge", "obico"):
        lp = bridge._plugins.get(pid)
        assert lp.state == "ok", f"{pid}: {lp.error}"


def test_disabled_plugin_ids_reads_plugins_section(monkeypatch, tmp_path):
    cfg_path = tmp_path / "config.ini"
    cfg_path.write_text("[plugins]\nspoolman = 0\nkxgauge = 1\n", encoding="utf-8")

    import config_loader
    monkeypatch.setattr(config_loader, "find_config_path", lambda: cfg_path)

    assert _disabled_plugin_ids() == {"spoolman"}


def test_disabled_plugin_ids_empty_when_no_plugins_section(monkeypatch, tmp_path):
    cfg_path = tmp_path / "config.ini"
    cfg_path.write_text("[connection]\nprinter_ip = 1.2.3.4\n", encoding="utf-8")

    import config_loader
    monkeypatch.setattr(config_loader, "find_config_path", lambda: cfg_path)

    assert _disabled_plugin_ids() == set()


def test_spoolman_plugin_is_none_when_disabled(monkeypatch, tmp_path):
    cfg_path = tmp_path / "config.ini"
    cfg_path.write_text("[plugins]\nspoolman = 0\n", encoding="utf-8")
    import config_loader
    monkeypatch.setattr(config_loader, "find_config_path", lambda: cfg_path)

    bridge = KobraXBridge(make_mock_client(), args=make_args())

    assert bridge._spoolman_plugin is None
    assert bridge._plugins.get("spoolman").state == "disabled"
    # kxgauge/obico unaffected by spoolman being disabled
    assert bridge._kxgauge_plugin is not None
    assert bridge._obico_plugin is not None


def test_lane_data_gate_spool_id_does_not_crash_when_spoolman_disabled(monkeypatch, tmp_path):
    cfg_path = tmp_path / "config.ini"
    cfg_path.write_text("[plugins]\nspoolman = 0\n", encoding="utf-8")
    import config_loader
    monkeypatch.setattr(config_loader, "find_config_path", lambda: cfg_path)

    bridge = KobraXBridge(make_mock_client(), args=make_args())
    assert bridge._spoolman_plugin is None

    # _build_lane_data reads gate_spool_id via self._spoolman_plugin.slot_spools
    # when occupied - must not raise even though the plugin is None.
    lanes = bridge._build_lane_data()
    assert isinstance(lanes, dict)


@pytest.mark.asyncio
async def test_obico_database_namespace_returns_empty_value_when_disabled(monkeypatch, tmp_path):
    cfg_path = tmp_path / "config.ini"
    cfg_path.write_text("[plugins]\nobico = 0\n", encoding="utf-8")
    import config_loader
    monkeypatch.setattr(config_loader, "find_config_path", lambda: cfg_path)

    from aiohttp.test_utils import TestClient, TestServer
    from kobrax_moonraker_bridge import build_app

    bridge = KobraXBridge(make_mock_client(), args=make_args())
    assert bridge._obico_plugin is None
    app = build_app(bridge)

    async with TestClient(TestServer(app)) as c:
        resp = await c.get("/server/database/item", params={"namespace": "obico", "key": "settings"})
        assert resp.status == 200
        data = await resp.json()
        assert data["result"]["namespace"] == "obico"
        assert data["result"]["value"] is None
