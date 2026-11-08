"""/server/files/directory (Moonraker get_directory).

OrcaSlicer 2.5 polls it every 30 s and treats `disk_usage.free > 0` as
"SD card present"; without it the device print dialog blocks printing with
"No SD card" (MoonrakerPrinterAgent::fetch_has_free_storage).
"""
import pytest


@pytest.mark.asyncio
async def test_directory_reports_free_storage_before_printer_reported_any(client):
    c, bridge = client
    bridge._state["storage_total_mb"] = 0
    bridge._state["storage_used_mb"] = 0
    resp = await c.get("/server/files/directory?path=gcodes")
    assert resp.status == 200
    result = (await resp.json())["result"]
    du = result["disk_usage"]
    assert du["free"] > 0
    assert du["total"] == du["used"] + du["free"]
    assert result["root_info"] == {"name": "gcodes", "permissions": "rw"}
    assert result["dirs"] == []


@pytest.mark.asyncio
async def test_directory_uses_printer_storage_in_bytes(client):
    c, bridge = client
    bridge._state["storage_total_mb"] = 7000
    bridge._state["storage_used_mb"] = 1500
    du = (await (await c.get("/server/files/directory?path=gcodes")).json())["result"]["disk_usage"]
    mb = 1024 * 1024
    assert du == {"total": 7000 * mb, "used": 1500 * mb, "free": 5500 * mb}


@pytest.mark.asyncio
async def test_directory_full_storage_reports_zero_free(client):
    c, bridge = client
    bridge._state["storage_total_mb"] = 100
    bridge._state["storage_used_mb"] = 150   # inconsistent report: clamp, never negative
    du = (await (await c.get("/server/files/directory")).json())["result"]["disk_usage"]
    assert du["free"] == 0
    assert du["used"] == du["total"]


@pytest.mark.asyncio
async def test_directory_lists_current_file_like_files_list(client):
    c, bridge = client
    bridge._state["filename"] = "benchy.gcode"
    files = (await (await c.get("/server/files/directory?path=gcodes")).json())["result"]["files"]
    assert [f["filename"] for f in files] == ["benchy.gcode"]
    assert {"modified", "size", "permissions"} <= set(files[0])
