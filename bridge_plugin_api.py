"""
bridge_plugin_api.py - BridgeContext, the stable API plugin hooks receive
instead of the raw KobraXBridge instance.

Every ServicePlugin/ProtocolShimPlugin hook (on_boot, on_poll_tick,
register_routes, ...) is called with a BridgeContext, never `bridge` itself -
that boundary is what makes bridge._state/_json_cors/_ams_loaded_slot/etc.
internal again: a plugin (bundled or third-party) only ever sees the surface
declared here. `ctx.bridge` remains as a documented escape hatch for the rare
case a bundled plugin needs something not yet exposed - anything reached
through it is explicitly unstable, unlike everything else on this class.

One BridgeContext is built per plugin per call by
bridge_plugin_loader.PluginRegistry (dispatch()/register_all_routes()), not
cached - cheap to construct (thin wrapper, no copying) and this way it never
goes stale if bridge._state is replaced/mutated between calls.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import logging


class _StateView:
    """Read-only view of bridge._state, plus the few other printer-state
    bits plugins actually use (ams_loaded_slot lives on the bridge itself,
    not in _state)."""

    def __init__(self, bridge):
        self._bridge = bridge

    def get(self, key, default=None):
        return self._bridge._state.get(key, default)

    def __getitem__(self, key):
        return self._bridge._state[key]

    @property
    def print_state(self):
        return self._bridge._state.get("print_state")

    @property
    def kobra_state(self):
        return self._bridge._state.get("kobra_state")

    @property
    def filename(self):
        return self._bridge._state.get("filename", "")

    @property
    def supplies_usage(self):
        return self._bridge._state.get("supplies_usage", 0)

    def snapshot(self) -> dict:
        """A shallow copy of the full state dict, for a plugin that needs to
        read several keys at once without a get() call per key."""
        return dict(self._bridge._state)


class _JobView:
    def __init__(self, bridge):
        self._bridge = bridge

    @property
    def current_id(self) -> str:
        return self._bridge._current_job_id


class _FilesView:
    def __init__(self, bridge):
        self._bridge = bridge

    def by_name(self, filename: str) -> dict | None:
        return self._bridge._store.get_file_by_name(filename)


class _AmsView:
    def __init__(self, bridge):
        self._bridge = bridge

    @property
    def loaded_slot(self) -> int:
        return self._bridge._ams_loaded_slot


class _MqttView:
    """Wraps the printer MQTT client. subscribe() chains onto the existing
    wildcard callback instead of clobbering it - the loader is the only
    thing that touches client.callbacks["*"] directly, so two plugins
    calling subscribe() compose automatically instead of the second
    silently replacing the first's callback (the bug mqtt_debug used to
    work around by hand)."""

    def __init__(self, bridge):
        self._bridge = bridge

    def publish(self, msg_type: str, action: str, data=None, timeout: float = 5.0):
        return self._bridge.client.publish(msg_type, action, data, timeout)

    def publish_web(self, msg_type: str, action: str, data=None) -> None:
        self._bridge.client.publish_web(msg_type, action, data)

    def subscribe(self, callback) -> None:
        """Registers `callback(topic, payload)` to fire on every incoming
        MQTT message (the wildcard slot), chained after any already-
        registered wildcard callback rather than replacing it."""
        client = self._bridge.client
        previous = client.callbacks.get("*")

        def _chained(topic, payload):
            try:
                callback(topic, payload)
            except Exception as e:
                logging.getLogger("bridge").error(
                    "plugin MQTT subscriber failed: %s", e)
            if previous is not None:
                previous(topic, payload)

        client.callbacks["*"] = _chained


class _KvView:
    """One plugin's namespace branch of the in-memory Moonraker
    /server/database/item KV store (bridge._moonraker_kv_store)."""

    def __init__(self, bridge, namespace: str):
        self._bridge = bridge
        self._namespace = namespace

    def get(self, key: str, default=None):
        return self._bridge._moonraker_kv_store.get(self._namespace, {}).get(key, default)

    def set(self, key: str, value) -> None:
        self._bridge._moonraker_kv_store.setdefault(self._namespace, {})[key] = value

    def all(self) -> dict:
        return dict(self._bridge._moonraker_kv_store.get(self._namespace, {}))


class BridgeContext:
    """The stable API surface a plugin hook actually receives. See the
    module docstring - this is a thin, per-call wrapper around one
    KobraXBridge instance, not a copy of its state."""

    def __init__(self, bridge, plugin_id: str):
        self._bridge = bridge
        self.id = plugin_id
        self.log = logging.getLogger(f"bridge.plugin.{plugin_id}")
        self.state = _StateView(bridge)
        self.job = _JobView(bridge)
        self.files = _FilesView(bridge)
        self.ams = _AmsView(bridge)
        self.mqtt = _MqttView(bridge)

    def json(self, data, status: int = 200):
        return self._bridge._json_cors(data, status=status)

    def error(self, message: str, status: int = 400):
        return self._bridge._json_cors({"error": message}, status=status)

    def kv(self, namespace: str | None = None) -> _KvView:
        """This plugin's KV-store namespace branch, defaulting to its own
        plugin id (matches how obico's /server/database/item?namespace=obico
        branch works) - pass an explicit namespace only to read/write a
        different one."""
        return _KvView(self._bridge, namespace or self.id)

    @property
    def config_path(self):
        return self._bridge._find_config_path()

    @property
    def bridge(self):
        """Escape hatch: the raw KobraXBridge instance. Anything reached
        through this is NOT part of the stable plugin API and can change
        without notice - prefer a BridgeContext method/view above. Exists
        because a handful of bundled-plugin call sites aren't covered by a
        view yet, not as an invitation to bypass the context routinely."""
        return self._bridge
