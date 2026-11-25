"""Settings -> Plugins management endpoints: GET /kx/plugins,
POST /kx/plugins/<id>/enable, POST /kx/plugins/<id>/disable.

Enable/disable writes [plugins] <id> = 0|1 into config.ini and triggers the
same restart path settings changes already use - there's no hot-load/unload,
so the response just says a restart is required.
"""
import configparser
import pathlib
import tempfile

import pytest


@pytest.mark.asyncio
async def test_list_returns_all_bundled_plugins(client):
    c, bridge = client

    resp = await c.get("/kx/plugins")
    data = await resp.json()

    assert resp.status == 200
    ids = {p["id"] for p in data["plugins"]}
    assert {"spoolman", "obico"} <= ids
    assert "kxgauge" not in ids
    for p in data["plugins"]:
        assert p["source"] == "bundled"
        assert p["state"] == "ok"


@pytest.mark.asyncio
async def test_list_includes_kind_and_metadata(client):
    c, bridge = client

    data = await (await c.get("/kx/plugins")).json()

    spoolman = next(p for p in data["plugins"] if p["id"] == "spoolman")
    assert spoolman["kind"] == "service"
    assert spoolman["name"] == "Spoolman"
    assert spoolman["version"] == "1.0.0"

    obico = next(p for p in data["plugins"] if p["id"] == "obico")
    assert obico["kind"] == "shim"


@pytest.mark.asyncio
async def test_disable_writes_config_and_requires_restart(client):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        bridge._find_config_path = lambda: config_path
        restarted = []
        bridge._restart_bridge = lambda: restarted.append(True)

        resp = await c.post("/kx/plugins/spoolman/disable")
        data = await resp.json()

        assert resp.status == 200
        assert data["ok"] is True
        assert data["restart_required"] is True

        cfg = configparser.ConfigParser()
        cfg.read(config_path)
        assert cfg.get("plugins", "spoolman") == "0"


@pytest.mark.asyncio
async def test_enable_writes_config(client):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        config_path.write_text("[plugins]\nspoolman = 0\n", encoding="utf-8")
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        resp = await c.post("/kx/plugins/spoolman/enable")
        assert resp.status == 200

        cfg = configparser.ConfigParser()
        cfg.read(config_path)
        assert cfg.get("plugins", "spoolman") == "1"


@pytest.mark.asyncio
async def test_disable_preserves_other_config_sections(client):
    c, bridge = client

    with tempfile.TemporaryDirectory() as tmpdir:
        config_path = pathlib.Path(tmpdir) / "config.ini"
        config_path.write_text(
            "[spoolman]\nserver = http://existing:7912\n\n[connection]\nprinter_ip = old\n",
            encoding="utf-8",
        )
        bridge._find_config_path = lambda: config_path
        bridge._restart_bridge = lambda: None

        await c.post("/kx/plugins/spoolman/disable")

        content = config_path.read_text(encoding="utf-8")
        assert "server = http://existing:7912" in content
        assert "printer_ip = old" in content


@pytest.mark.asyncio
async def test_unknown_plugin_id_returns_404(client):
    c, bridge = client

    resp = await c.post("/kx/plugins/not_a_real_plugin/disable")

    assert resp.status == 404
