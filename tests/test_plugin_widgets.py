"""Spoolman/Obico declare settings_widgets() for the UI pieces a
declarative field can't express (Spoolman's live AMS slot->spool dropdown
and Obico's static info text). GET /kx/plugins must surface both fields and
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
async def test_example_plugin_declares_widgets_and_a_mapping_field(client):
    """The generic 'mapping' field type (a table of key -> choice, rendered by
    the frontend without plugin-specific code) is exercised through the
    reference plugin, which declares one field of every type."""
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    example = next(p for p in data["plugins"] if p["id"] == "_example_widget")
    assert {w["id"] for w in example["widgets"] if w["type"] == "custom"} >= {"temp_display", "slot_badge"}

    mapping_fields = [f for f in example["fields"] if f["type"] == "mapping"]
    assert len(mapping_fields) == 1
    assert mapping_fields[0]["key"] == "example_mapping"
    assert mapping_fields[0]["keys"] == ["x", "y"]
    assert mapping_fields[0]["value_options"] == ["low", "high"]


@pytest.mark.asyncio
async def test_obico_declares_info_widget_and_no_fields(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    obico = next(p for p in data["plugins"] if p["id"] == "obico")
    assert obico["fields"] == []
    widget_types = [w["type"] for w in obico["widgets"]]
    assert widget_types == ["obico_info"]


@pytest.mark.asyncio
async def test_mapping_field_value_reflects_current_mapping(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    example = next(p for p in data["plugins"] if p["id"] == "_example_widget")
    assert example["values"]["example_mapping"] == {"x": "low", "y": "low"}


async def _post_mapping(c, bridge, mapping):
    import pathlib, tempfile
    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None
        resp = await c.post("/api/settings", json={
            "printer_ip": "192.168.1.50", "mqtt_port": 9883,
            "example_mapping": mapping,
        })
        assert resp.status == 200
        return config_path.read_text(encoding="utf-8")


@pytest.mark.asyncio
async def test_settings_post_via_generic_mapping_field_is_written(client):
    """A 'mapping' field goes through the generic coercion path
    (bridge_plugin_schema.apply_schema), not a hand-written branch."""
    c, bridge = client

    content = await _post_mapping(c, bridge, {"x": "high", "y": "low"})

    assert "[plugin:_example_widget]" in content
    assert "mapping_field_x = high" in content
    assert "mapping_field_y = low" in content


@pytest.mark.asyncio
async def test_settings_post_rejects_value_outside_the_allowed_choices(client):
    c, bridge = client

    content = await _post_mapping(c, bridge, {"x": "not_a_real_choice"})

    assert "not_a_real_choice" not in content
