"""Regression: settings POSTs must land in the plugin's own [plugin:<id>]
config.ini section (bridge_plugin_config.PluginConfig), the section every
plugin - bundled or third-party - now shares uniformly. Bundled plugins'
pre-v2 [spoolman]/[kxgauge] sections stay in place as a read fallback (see
PluginConfig's legacy_section - test_plugin_config.py covers that migration
in isolation) but are never written to again."""
import pathlib
import tempfile

import pytest


@pytest.mark.asyncio
async def test_settings_post_writes_plugin_namespaced_sections(client):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        resp = await c.post("/api/settings", json={
            "printer_ip": "192.168.1.50", "mqtt_port": 9883,
            "spoolman_server": "http://spoolman.local:7912",
            "spoolman_sync_rate": 45,
            "spoolman_purge_to_new_slot": 1,
            "kxgauge_url": "http://kxgauge.local",
            "kxgauge_enabled": 1,
            "kxgauge_heat_peak": 220,
            "kxgauge_mapping": {"printing": "happy", "error": "furious"},
        })
        assert resp.status == 200

        content = config_path.read_text(encoding="utf-8")

    # Spoolman: [plugin:spoolman], not the old [spoolman].
    assert "[plugin:spoolman]" in content
    assert "server = http://spoolman.local:7912" in content
    assert "sync_rate = 45" in content
    assert "purge_to_new_slot = 1" in content

    # KXGauge: [plugin:kxgauge], not the old [kxgauge]/[kxgauge_mapping] split -
    # the mapping now lives as map_<state> options in the same section.
    assert "[plugin:kxgauge]" in content
    assert "url = http://kxgauge.local" in content
    assert "enabled = 1" in content
    assert "heat_peak = 220.0" in content
    assert "map_printing = happy" in content
    assert "map_error = furious" in content


@pytest.mark.asyncio
async def test_settings_get_returns_all_legacy_flat_keys(client):
    c, bridge = client

    data = await (await c.get("/api/settings")).json()

    for key in ("spoolman_server", "spoolman_sync_rate", "spoolman_purge_to_new_slot",
                "kxgauge_url", "kxgauge_enabled", "kxgauge_heat_peak", "kxgauge_mapping"):
        assert key in data, f"missing legacy key: {key}"


@pytest.mark.asyncio
async def test_settings_post_partial_body_does_not_touch_absent_fields(client):
    """A POST that only sets printer_ip must not reset spoolman_sync_rate
    back to a default - matches the pre-refactor 'if key in data' guards."""
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        config_path.write_text(
            "[spoolman]\nserver = http://existing:7912\nsync_rate = 99\n",
            encoding="utf-8",
        )
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        await c.post("/api/settings", json={"printer_ip": "10.0.0.5", "mqtt_port": 9883})

        content = config_path.read_text(encoding="utf-8")

    assert "server = http://existing:7912" in content
    assert "sync_rate = 99" in content
