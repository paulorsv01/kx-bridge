"""
bridge_plugin_loader.py - plugin registry with fault-isolated dispatch.

PluginRegistry holds every loaded ServicePlugin/ProtocolShimPlugin instance
and is the single place that calls into plugin code from the bridge. Every
hook call is individually guarded: a plugin raising must never crash the
poll loop, an MQTT callback, or the app's route registration.

Phase 1 (this file, for now): the registry only wraps plugins that are still
constructed directly by KobraXBridge.__init__ - there is no filesystem
scanning/importlib loading yet. That comes in a later phase; this file's
LoadedPlugin/PluginRegistry shapes are designed so adding a discover()
classmethod later does not require changing any call site in the bridge.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import logging
from dataclasses import dataclass, field

log = logging.getLogger("bridge")

# Bumped only when the ServicePlugin/ProtocolShimPlugin contract changes in a
# way that could break an existing plugin. Not enforced yet (no manifests to
# check it against) - reserved for the discovery phase.
PLUGIN_API_VERSION = 1

# A plugin whose hook raises this many times in a row is taken out of
# dispatch rotation - without this, a broken plugin spams the log once per
# poll interval forever instead of failing once and going quiet.
_MAX_CONSECUTIVE_HOOK_FAILURES = 10


@dataclass
class LoadedPlugin:
    id: str
    instance: object | None
    kind: str                     # "service" | "shim"
    enabled: bool = True
    source: str = "builtin"       # "builtin" | "bundled" | "user" (later phases)
    state: str = "ok"             # "ok" | "disabled" | "error" | "incompatible"
    error: str | None = None
    consecutive_failures: dict = field(default_factory=dict)  # {hook_name: count}


class PluginRegistry:
    """Owns every LoadedPlugin and dispatches hooks to the active ones."""

    def __init__(self, plugins: list[LoadedPlugin]):
        self._plugins: dict[str, LoadedPlugin] = {p.id: p for p in plugins}

    @classmethod
    def from_instances(cls, service_plugins: dict, shim_plugins: dict) -> "PluginRegistry":
        """Wrap already-constructed plugin instances (today's built-ins).
        `service_plugins`/`shim_plugins` are {id: instance-or-None} - a None
        instance (e.g. Spoolman with no server configured) is not a load
        failure, just "not configured"; it's still registered so
        get_instance() and null-object callers keep a stable id namespace."""
        plugins = []
        for pid, inst in service_plugins.items():
            plugins.append(LoadedPlugin(id=pid, instance=inst, kind="service"))
        for pid, inst in shim_plugins.items():
            plugins.append(LoadedPlugin(id=pid, instance=inst, kind="shim"))
        return cls(plugins)

    # ── lookups ──────────────────────────────────────────────────────────────

    def get_instance(self, plugin_id: str):
        lp = self._plugins.get(plugin_id)
        return lp.instance if lp and lp.state == "ok" else None

    def get(self, plugin_id: str) -> LoadedPlugin | None:
        return self._plugins.get(plugin_id)

    def all(self) -> list[LoadedPlugin]:
        return list(self._plugins.values())

    def active_services(self) -> list:
        return [lp.instance for lp in self._plugins.values()
                if lp.kind == "service" and lp.state == "ok" and lp.instance is not None]

    def active_shims(self) -> list:
        return [lp.instance for lp in self._plugins.values()
                if lp.kind == "shim" and lp.state == "ok" and lp.instance is not None]

    # ── guarded dispatch ─────────────────────────────────────────────────────

    def dispatch(self, hook: str, *args, **kwargs) -> None:
        """Call `hook` on every active service plugin, isolating failures so
        one broken plugin can't take down the poll loop / an MQTT callback."""
        for lp in self._plugins.values():
            if lp.kind != "service" or lp.state != "ok" or lp.instance is None:
                continue
            try:
                getattr(lp.instance, hook)(*args, **kwargs)
                lp.consecutive_failures[hook] = 0
            except Exception as e:
                count = lp.consecutive_failures.get(hook, 0) + 1
                lp.consecutive_failures[hook] = count
                log.warning("Plugin %s.%s failed (%d/%d): %s",
                            lp.id, hook, count, _MAX_CONSECUTIVE_HOOK_FAILURES, e)
                if count >= _MAX_CONSECUTIVE_HOOK_FAILURES:
                    lp.state = "error"
                    lp.error = f"{hook}: {e}"
                    log.error("Plugin %s disabled after repeated %s failures", lp.id, hook)

    def register_all_routes(self, router, bridge) -> None:
        """register_routes() runs once at app-build time, outside the normal
        dispatch() path (different signature, and a failure here must not
        abort building the rest of the app's routes)."""
        for lp in self._plugins.values():
            if lp.state != "ok" or lp.instance is None:
                continue
            try:
                lp.instance.register_routes(router, bridge)
            except Exception as e:
                lp.state = "error"
                lp.error = f"register_routes: {e}"
                log.error("Plugin %s failed to register routes: %s", lp.id, e)
