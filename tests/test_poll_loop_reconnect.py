"""
Tests für _poll_loop's Umgang mit einer toten MQTT-Session (Issue #105).
publish()/query_info() swallow send failures internally and return None
instead of raising - the poll loop must treat that (combined with
is_connected() == False) as "connection lost" and switch to the offline
branch, instead of silently retrying forever every poll_interval.
"""
import argparse
import tempfile
import threading
import time
from unittest.mock import MagicMock

import pytest

from kobrax_moonraker_bridge import KobraXBridge


def _bridge():
    c = MagicMock()
    c.callbacks = {}
    c.connected = False
    args = argparse.Namespace(
        printer_ip="192.168.1.100", mqtt_port=9883, username="", password="",
        mode_id="20030", device_id="", host="127.0.0.1", port=7125,
        data_dir=tempfile.mkdtemp(prefix="kxpoll-"), poll_interval=0.05,
    )
    return KobraXBridge(c, args=args)


def _wait_until(cond, timeout=2.0):
    """Poll `cond` instead of sleeping a fixed time - the loop's timing
    depends on machine load, a fixed sleep made these tests flaky."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if cond():
            return True
        time.sleep(0.01)
    return cond()


def _record_transitions(b):
    seen = []
    b._notify_state_change = lambda state: seen.append(state)
    return seen


def test_poll_loop_switches_to_offline_when_query_returns_none_and_disconnected():
    b = _bridge()
    b._state["print_state"] = "standby"
    b._state["kobra_state"] = "free"
    b.client.query_info.return_value = None
    b.client.is_connected.return_value = False
    b._printer_reachable = MagicMock(return_value=True)  # TCP still fine
    # The reconnect attempt fails, so the loop stays in the offline branch
    # (otherwise the always-succeeding mock connect() flips it straight back
    # to "free" and the assertion races the next poll tick).
    b.client.connect.side_effect = ConnectionError("printer still down")

    stop_event = threading.Event()
    t = threading.Thread(target=b._poll_loop, args=(stop_event,), daemon=True)
    t.start()
    try:
        assert _wait_until(lambda: b.client.connect.called)
        assert b._state["kobra_state"] == "offline"
        b.client.disconnect.assert_called()
    finally:
        stop_event.set()
        t.join(timeout=2)


def test_poll_loop_stays_online_when_query_returns_none_but_still_connected():
    """A single missed poll tick (info momentarily falsy) must not flip the
    bridge offline if the MQTT session itself is still alive."""
    b = _bridge()
    b._state["print_state"] = "standby"
    b._state["kobra_state"] = "free"
    b.client.query_info.return_value = None
    b.client.is_connected.return_value = True  # session still up
    b.client.query_multicolor_box.return_value = None
    b._printer_reachable = MagicMock(return_value=True)

    stop_event = threading.Event()
    t = threading.Thread(target=b._poll_loop, args=(stop_event,), daemon=True)
    t.start()
    try:
        # Several poll ticks must have run without ever going offline.
        assert _wait_until(lambda: b.client.query_info.call_count >= 3)
        assert b._state["kobra_state"] != "offline"
    finally:
        stop_event.set()
        t.join(timeout=2)


def test_poll_loop_recovers_via_offline_branch_once_reachable_again():
    """Once flipped offline, the existing offline branch should re-connect
    as soon as the printer becomes reachable again (pre-existing behavior,
    unaffected by this fix)."""
    b = _bridge()
    b._state["print_state"] = "standby"
    b._state["kobra_state"] = "free"
    # First poll: dead session (no response + disconnected) -> offline.
    # After the reconnect the printer answers normally again.
    responses = iter([None])
    b.client.query_info.side_effect = lambda *a, **kw: next(responses, {"data": {"state": "free"}})
    b.client.is_connected.return_value = False
    b.client.query_multicolor_box.return_value = None
    b._printer_reachable = MagicMock(return_value=True)
    seen = _record_transitions(b)

    stop_event = threading.Event()
    t = threading.Thread(target=b._poll_loop, args=(stop_event,), daemon=True)
    t.start()
    try:
        assert _wait_until(lambda: seen[:2] == ["offline", "free"])
        b.client.disconnect.assert_called()
        b.client.connect.assert_called()
        # Stays online once the printer answers again - no further flip.
        time.sleep(0.15)
        assert seen == ["offline", "free"]
        assert b._state["kobra_state"] != "offline"
    finally:
        stop_event.set()
        t.join(timeout=2)
