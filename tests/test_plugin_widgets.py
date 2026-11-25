"""Spoolman/KXGauge/Obico declare settings_widgets() for the UI pieces a
declarative field can't express (Spoolman's live AMS slot->spool dropdown,
KXGauge's state->emotion mapping table renders via the generic 'mapping'
field type but still needs its "test connection" button as a widget, and
Obico's static info text). GET /kx/plugins must surface both fields and
widgets so the frontend can render a plugin's card without any
plugin-specific knowledge baked into app.js.
"""
import pytest


@pytest.mark.asyncio
async def test_spoolman_declares_slots_widget(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    spoolman = next(p for p in data["plugins"] if p["id"] == "spoolman")
    widget_ids = [w["id"] for w in spoolman["widgets"]]
    # Spoolman's slot-assignment UI is now the "settings_slots" custom
    # widget rendered on the "settings" slot, not the old built-in
    # "spoolman_slots" widget type.
    assert "settings_slots" in widget_ids
    settings_widget = next(w for w in spoolman["widgets"] if w["id"] == "settings_slots")
    assert settings_widget["type"] == "custom"
    assert settings_widget.get("slot", "settings") == "settings"


@pytest.mark.asyncio
async def test_kxgauge_declares_test_widget_and_mapping_field(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    kxgauge = next(p for p in data["plugins"] if p["id"] == "kxgauge")
    widget_types = [w["type"] for w in kxgauge["widgets"]]
    assert "kxgauge_test" in widget_types

    mapping_fields = [f for f in kxgauge["fields"] if f["type"] == "mapping"]
    assert len(mapping_fields) == 1
    assert mapping_fields[0]["key"] == "kxgauge_mapping"
    assert "printing" in mapping_fields[0]["keys"]
    assert "happy" in mapping_fields[0]["value_options"]


@pytest.mark.asyncio
async def test_obico_declares_info_widget_and_no_fields(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    obico = next(p for p in data["plugins"] if p["id"] == "obico")
    assert obico["fields"] == []
    widget_types = [w["type"] for w in obico["widgets"]]
    assert widget_types == ["obico_info"]


@pytest.mark.asyncio
async def test_kxgauge_mapping_field_value_reflects_current_mapping(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    kxgauge = next(p for p in data["plugins"] if p["id"] == "kxgauge")
    assert kxgauge["values"]["kxgauge_mapping"]["free"] == "neutral"


@pytest.mark.asyncio
async def test_settings_post_via_generic_mapping_field_updates_plugin_state(client):
    """apply_settings for kxgauge_mapping goes through the generic 'mapping'
    coercion path now (bridge_plugin_schema.apply_schema), not a hand-written
    branch - confirm it still updates the live plugin instance."""
    c, bridge = client
    import pathlib, tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        resp = await c.post("/api/settings", json={
            "printer_ip": "192.168.1.50", "mqtt_port": 9883,
            "kxgauge_mapping": {"printing": "love", "error": "furious"},
        })
        assert resp.status == 200

    assert bridge._kxgauge_plugin.mapping["printing"] == "love"
    assert bridge._kxgauge_plugin.mapping["error"] == "furious"


@pytest.mark.asyncio
async def test_settings_post_rejects_invalid_emotion_via_generic_mapping(client):
    c, bridge = client
    import pathlib, tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None
        before = dict(bridge._kxgauge_plugin.mapping)

        resp = await c.post("/api/settings", json={
            "printer_ip": "192.168.1.50", "mqtt_port": 9883,
            "kxgauge_mapping": {"printing": "not_a_real_emotion"},
        })
        assert resp.status == 200

    assert bridge._kxgauge_plugin.mapping["printing"] == before["printing"]
