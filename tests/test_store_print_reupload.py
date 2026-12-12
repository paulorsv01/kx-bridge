"""Print from the bridge's GCode store must re-upload the file when the printer
no longer has it (setting "Delete file from printer after successful print"),
otherwise the printer answers with "unknown error"."""
import threading
import time

import pytest

LISTLOCAL_WITH = {"action": "listLocal", "code": 200, "state": "success",
                  "data": {"records": [{"filename": "cube.gcode", "is_dir": False}]}}
LISTLOCAL_WITHOUT = {"action": "listLocal", "code": 200, "state": "success",
                     "data": {"records": [{"filename": "other.gcode", "is_dir": False}]}}
LISTLOCAL_FAILED = {"action": "listLocal", "code": 10112, "state": "failed", "data": None}


def _deliver(bridge, payload):
    def _fire():
        time.sleep(0.05)
        bridge._on_file(payload)
    threading.Thread(target=_fire, daemon=True).start()


def _prepare(bridge, listing):
    bridge._store.save_file(file_id="md5cube", filename="cube.gcode",
                            data=b"G1 X1\n", est_time_sec=1, thumbnail_b64="",
                            gcode_filaments=None)

    def publish(domain, action, *a, **kw):
        if action == "listLocal":
            _deliver(bridge, listing)
        return {"code": 200}

    bridge.client.publish.side_effect = publish
    bridge.client.upload_gcode.reset_mock()


@pytest.mark.asyncio
async def test_missing_file_is_uploaded_again_before_print(client):
    c, bridge = client
    _prepare(bridge, LISTLOCAL_WITHOUT)
    resp = await c.post("/kx/print", json={"file_id": "md5cube"})
    assert resp.status == 200
    assert bridge.client.upload_gcode.call_count == 1
    assert bridge.client.upload_gcode.call_args[0][1] == "cube.gcode"


@pytest.mark.asyncio
async def test_file_already_on_printer_is_not_uploaded(client):
    c, bridge = client
    _prepare(bridge, LISTLOCAL_WITH)
    resp = await c.post("/kx/print", json={"file_id": "md5cube"})
    assert resp.status == 200
    bridge.client.upload_gcode.assert_not_called()


@pytest.mark.asyncio
async def test_failed_listing_does_not_trigger_upload(client):
    c, bridge = client
    _prepare(bridge, LISTLOCAL_FAILED)
    resp = await c.post("/kx/print", json={"file_id": "md5cube"})
    assert resp.status == 200
    bridge.client.upload_gcode.assert_not_called()


@pytest.mark.asyncio
async def test_failed_reupload_returns_502(client):
    c, bridge = client
    _prepare(bridge, LISTLOCAL_WITHOUT)
    bridge.client.upload_gcode.side_effect = RuntimeError("boom")
    resp = await c.post("/kx/print", json={"file_id": "md5cube"})
    assert resp.status == 502
