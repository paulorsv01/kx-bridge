"""GET /kx/plugins/{id}/lang/{code}.json - plugin-owned translations.

Plugins ship their own strings under plugins/<id>/lang/<code>.json instead
of relying on the core translation files, which don't know about
plugin-specific keys. Missing file/plugin/malformed code must never 404 -
the frontend falls back to English, then the raw key, so a translation gap
is only ever cosmetic, never fatal.
"""
import pytest


@pytest.mark.asyncio
async def test_spoolman_english_lang_file_is_served(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/spoolman/lang/en.json")
    data = await resp.json()

    assert resp.status == 200
    assert data["lbl_spoolman_slot_save"] == "Save assignment"


@pytest.mark.asyncio
async def test_spoolman_german_lang_file_is_served(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/spoolman/lang/de.json")
    data = await resp.json()

    assert resp.status == 200
    assert data["lbl_spoolman_slot_save"] == "Zuordnung speichern"


@pytest.mark.asyncio
async def test_missing_language_returns_empty_object_not_404(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/spoolman/lang/fr.json")
    data = await resp.json()

    assert resp.status == 200
    assert data == {}


@pytest.mark.asyncio
async def test_unknown_plugin_returns_empty_object_not_404(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/does_not_exist/lang/en.json")
    data = await resp.json()

    assert resp.status == 200
    assert data == {}


@pytest.mark.asyncio
async def test_malformed_language_code_returns_empty_object(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/spoolman/lang/..%2F..%2Fetc%2Fpasswd.json")

    # Either rejected by the route regex/normalization or by our own code
    # validation - either way, never a filesystem read outside the plugin dir.
    assert resp.status in (200, 404)
    if resp.status == 200:
        data = await resp.json()
        assert data == {}


@pytest.mark.asyncio
async def test_plugin_without_lang_dir_returns_empty_object(client):
    c, bridge = client

    resp = await c.get("/kx/plugins/mqtt_debug/lang/en.json")
    data = await resp.json()

    assert resp.status == 200
    assert data == {}
