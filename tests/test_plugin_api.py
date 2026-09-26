"""BridgeContext (bridge_plugin_api.py): the stable view every plugin hook
receives instead of the raw KobraXBridge. Tested against a minimal fake
bridge exposing only the attributes each view actually reads - proves the
context's own logic (attribute mapping, MQTT subscribe chaining, KV
namespacing) without needing a real bridge/printer connection.

The mqtt.subscribe() chaining test in particular covers a real bugfix
from plugin API v2 phase 2: before BridgeContext existed, two plugins
each assigning client.callbacks["*"] directly would have the second
silently clobber the first (mqtt_debug used to work around this by
hand) - subscribe() must compose instead.
"""
import pytest

from bridge_plugin_api import BridgeContext


class _FakeClient:
    def __init__(self):
        self.callbacks = {}
        self.published = []
        self.published_web = []

    def publish(self, msg_type, action, data=None, timeout=5.0):
        self.published.append((msg_type, action, data, timeout))
        return "published"

    def publish_web(self, msg_type, action, data=None):
        self.published_web.append((msg_type, action, data))


class _FakeStore:
    def __init__(self, files=None):
        self._files = files or {}

    def get_file_by_name(self, filename):
        return self._files.get(filename)


class _FakeBridge:
    def __init__(self):
        self._state = {
            "print_state": "printing",
            "kobra_state": "printing",
            "filename": "test.gcode",
            "supplies_usage": 12.5,
            "extra_key": "extra_value",
        }
        self._current_job_id = "job-42"
        self._store = _FakeStore({"test.gcode": {"id": "f1"}})
        self._ams_loaded_slot = 2
        self.client = _FakeClient()
        self._moonraker_kv_store = {}
        self._json_cors_calls = []

    def _json_cors(self, data, status=200):
        self._json_cors_calls.append((data, status))
        return {"data": data, "status": status}

    def _find_config_path(self):
        return "/fake/config.ini"


def _ctx(bridge, plugin_id="testplug"):
    return BridgeContext(bridge, plugin_id)


def test_id_and_log_are_set():
    bridge = _FakeBridge()
    ctx = _ctx(bridge, "myplug")

    assert ctx.id == "myplug"
    assert ctx.log.name == "bridge.plugin.myplug"


def test_state_view_properties():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.state.print_state == "printing"
    assert ctx.state.kobra_state == "printing"
    assert ctx.state.filename == "test.gcode"
    assert ctx.state.supplies_usage == 12.5
    assert ctx.state.get("extra_key") == "extra_value"
    assert ctx.state.get("missing_key", "fallback") == "fallback"
    assert ctx.state["extra_key"] == "extra_value"


def test_state_view_snapshot_is_a_copy():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    snap = ctx.state.snapshot()
    snap["filename"] = "mutated.gcode"

    assert bridge._state["filename"] == "test.gcode"


def test_job_view():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.job.current_id == "job-42"


def test_files_view():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.files.by_name("test.gcode") == {"id": "f1"}
    assert ctx.files.by_name("missing.gcode") is None


def test_ams_view():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.ams.loaded_slot == 2


def test_json_and_error_delegate_to_bridge_json_cors():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    result = ctx.json({"ok": True})
    assert result == {"data": {"ok": True}, "status": 200}

    result = ctx.error("bad request", status=400)
    assert result == {"data": {"error": "bad request"}, "status": 400}


def test_config_path_delegates_to_bridge():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.config_path == "/fake/config.ini"


def test_bridge_escape_hatch_returns_the_raw_instance():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    assert ctx.bridge is bridge


def test_kv_defaults_to_own_plugin_namespace():
    bridge = _FakeBridge()
    ctx = _ctx(bridge, "spoolman")

    ctx.kv().set("last_sync", "2026-09-26")

    assert bridge._moonraker_kv_store["spoolman"]["last_sync"] == "2026-09-26"
    assert ctx.kv().get("last_sync") == "2026-09-26"
    assert ctx.kv().get("missing", "default") == "default"
    assert ctx.kv().all() == {"last_sync": "2026-09-26"}


def test_kv_explicit_namespace_reads_a_different_plugins_branch():
    bridge = _FakeBridge()
    bridge._moonraker_kv_store["obico"] = {"webcam_flip": True}
    ctx = _ctx(bridge, "spoolman")

    assert ctx.kv("obico").get("webcam_flip") is True
    # writing this plugin's own default namespace never touches "obico"
    ctx.kv().set("x", 1)
    assert "x" not in bridge._moonraker_kv_store["obico"]


def test_mqtt_publish_and_publish_web_delegate_to_client():
    bridge = _FakeBridge()
    ctx = _ctx(bridge)

    ctx.mqtt.publish("print", "start", {"file": "a.gcode"}, timeout=2.0)
    ctx.mqtt.publish_web("printer", "light", {"on": True})

    assert bridge.client.published == [("print", "start", {"file": "a.gcode"}, 2.0)]
    assert bridge.client.published_web == [("printer", "light", {"on": True})]


def test_mqtt_subscribe_single_plugin_receives_events():
    bridge = _FakeBridge()
    ctx = _ctx(bridge, "plugin_a")
    received = []

    ctx.mqtt.subscribe(lambda topic, payload: received.append((topic, payload)))
    bridge.client.callbacks["*"]("some/topic", {"k": "v"})

    assert received == [("some/topic", {"k": "v"})]


def test_mqtt_subscribe_chains_two_plugins_instead_of_clobbering():
    """The bug this replaced: two plugins each doing
    client.callbacks['*'] = my_callback would have the second silently
    replace the first. subscribe() must compose both."""
    bridge = _FakeBridge()
    ctx_a = _ctx(bridge, "plugin_a")
    ctx_b = _ctx(bridge, "plugin_b")
    seen_a, seen_b = [], []

    ctx_a.mqtt.subscribe(lambda topic, payload: seen_a.append((topic, payload)))
    ctx_b.mqtt.subscribe(lambda topic, payload: seen_b.append((topic, payload)))

    bridge.client.callbacks["*"]("shared/topic", {"n": 1})

    assert seen_a == [("shared/topic", {"n": 1})]
    assert seen_b == [("shared/topic", {"n": 1})]


def test_mqtt_subscribe_isolates_a_raising_subscriber_from_the_next_one():
    bridge = _FakeBridge()
    ctx_a = _ctx(bridge, "plugin_a")
    ctx_b = _ctx(bridge, "plugin_b")
    seen_b = []

    def _raiser(topic, payload):
        raise RuntimeError("plugin_a blew up")

    ctx_a.mqtt.subscribe(_raiser)
    ctx_b.mqtt.subscribe(lambda topic, payload: seen_b.append((topic, payload)))

    # Must not raise, and plugin_b (subscribed after the raiser) must still
    # fire despite plugin_a's callback throwing.
    bridge.client.callbacks["*"]("shared/topic", {"n": 1})

    assert seen_b == [("shared/topic", {"n": 1})]
