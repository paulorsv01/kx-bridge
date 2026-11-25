"""
bridge_plugin_loader.py - plugin discovery + registry with fault-isolated dispatch.

PluginRegistry holds every loaded ServicePlugin/ProtocolShimPlugin instance
and is the single place that calls into plugin code from the bridge. Every
hook call is individually guarded: a plugin raising must never crash the
poll loop, an MQTT callback, or the app's route registration.

discover() scans one or more directories for `<id>/plugin.json` + `__init__.py`
plugin packages and imports them under a synthetic `kx_plugins` namespace
package, so two plugins can each have a same-named module without colliding
in sys.modules. Every stage (manifest read, validation, api_version check,
import, instantiation) is individually try/except'd: a broken third-party
plugin must never prevent the bridge from booting - it just shows up with
state="error" and a message, for the Settings -> Plugins page to display.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import importlib
import json
import logging
import re
import sys
import types
from dataclasses import dataclass, field
from pathlib import Path

from bridge_plugin_api import BridgeContext
from bridge_plugin_config import PluginConfig
from bridge_plugin_schema import validate_manifest_settings
from bridge_plugins import ProtocolShimPlugin, ServicePlugin

log = logging.getLogger("bridge")

# Bumped only when the ServicePlugin/ProtocolShimPlugin contract changes in a
# way that could break an existing plugin. discover() rejects any plugin.json
# declaring a different api_version without ever importing its code.
#
# v2 (this version): settings_fields() became a classmethod; __init__(args, ...)
# became __init__(cfg, ...) where cfg is a bridge_plugin_config.PluginConfig,
# not the old argparse Namespace; config_sections()/apply_settings() were
# removed (PluginConfig owns persistence); a new on_settings_changed(bridge)
# hook replaced apply_settings()'s "mirror onto the live instance" use case.
PLUGIN_API_VERSION = 2

# A plugin whose hook raises this many times in a row is taken out of
# dispatch rotation - without this, a broken plugin spams the log once per
# poll interval forever instead of failing once and going quiet.
_MAX_CONSECUTIVE_HOOK_FAILURES = 10

_ID_RE = re.compile(r"^[a-z0-9_]{2,32}$")
_ENTRY_RE = re.compile(r"^([A-Za-z_][A-Za-z0-9_.]*):([A-Za-z_][A-Za-z0-9_]*)$")

# The namespace package every discovered plugin module is imported under
# (kx_plugins.<id>.<module>), so plugin.py in two different plugin dirs never
# collide as the same sys.modules key.
_NAMESPACE_PKG = "kx_plugins"


@dataclass
class LoadedPlugin:
    id: str
    instance: object | None
    kind: str                     # "service" | "shim"
    enabled: bool = True
    source: str = "builtin"       # "builtin" | "bundled" | "user"
    state: str = "ok"             # "ok" | "disabled" | "error" | "incompatible"
    error: str | None = None
    manifest: dict = field(default_factory=dict)
    path: str = ""
    consecutive_failures: dict = field(default_factory=dict)  # {hook_name: count}
    widget_assets: dict = field(default_factory=dict)  # {widget_id: {"title","html","js","error"}}
    settings_errors: list = field(default_factory=list)  # validate_manifest_settings() output;
    # non-empty -> plugin stays state="ok" (lifecycle hooks still run), but
    # its settings card is suppressed in favor of a visible error banner -
    # a schema mistake is a developer-facing bug, not a reason to disable
    # the plugin's actual function.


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

    @classmethod
    def discover(cls, roots: list[tuple[str, Path]], disabled_ids: set[str],
                 cfg_path: Path, printer_id: str = "1",
                 printer_dict: dict | None = None) -> "PluginRegistry":
        """Scans each (source_label, directory) root for `<id>/plugin.json` +
        `__init__.py` plugin packages. Later roots win on id collision (so
        passing the user root after the bundled root lets a user override a
        shipped plugin). Every failure is isolated per plugin - one broken
        directory never stops discovery of the rest, and never prevents the
        bridge from finishing __init__.

        `cfg_path` is the config.ini every plugin's PluginConfig reads/writes
        (shared across plugins - each gets its own [plugin:<id>] section).
        `printer_dict` is this printer's [printer_N] section (or None in
        single-printer mode); a key in it matching one of a plugin's
        settings_fields() keys becomes a per-printer override for that field."""
        found: dict[str, LoadedPlugin] = {}
        _ensure_namespace_package()

        for source, root in roots:
            if not root.is_dir():
                continue
            for entry in sorted(root.iterdir()):
                if not entry.is_dir():
                    continue
                lp = _load_plugin_dir(entry, source, disabled_ids, cfg_path,
                                       printer_id, printer_dict or {})
                if lp is not None:
                    found[lp.id] = lp  # later root overwrites earlier same-id entry

        return cls(list(found.values()))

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

    def dispatch(self, hook: str, bridge, *args, **kwargs) -> None:
        """Call `hook` on every active service plugin, isolating failures so
        one broken plugin can't take down the poll loop / an MQTT callback.
        Each plugin receives its own BridgeContext (never `bridge` itself)
        as the first argument, ahead of whatever's in *args."""
        for lp in self._plugins.values():
            if lp.kind != "service" or lp.state != "ok" or lp.instance is None:
                continue
            try:
                ctx = BridgeContext(bridge, lp.id)
                getattr(lp.instance, hook)(ctx, *args, **kwargs)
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

    def dispatch_first(self, hook: str, bridge, *args, **kwargs):
        """Like dispatch(), but calls `hook` on active plugins in order and
        returns the first non-None result - used for hooks where exactly one
        plugin is expected to "own" the answer (e.g. on_database_item, which
        formalizes what used to be Obico's hand-wired special case in
        bridge_endpoints.handle_moonraker_database)."""
        for lp in self._plugins.values():
            if lp.kind not in ("service", "shim") or lp.state != "ok" or lp.instance is None:
                continue
            method = getattr(lp.instance, hook, None)
            if method is None:
                continue
            try:
                ctx = BridgeContext(bridge, lp.id)
                result = method(ctx, *args, **kwargs)
                if result is not None:
                    return result
            except Exception as e:
                log.warning("Plugin %s.%s failed: %s", lp.id, hook, e)
        return None

    def register_all_routes(self, router, bridge) -> None:
        """register_routes() runs once at app-build time, outside the normal
        dispatch() path (different signature, and a failure here must not
        abort building the rest of the app's routes).

        Every plugin - bundled or third-party - is restricted to
        /kx/plugin/<id>/* via _NamespacedRouter, so a plugin can never shadow
        a core route like /printer/objects/query. Bundled plugins that had a
        pre-v2 URL (Spoolman's /kx/spoolman/*, KXGauge's /api/kxgauge/test)
        keep answering there too, via legacy_routes in their plugin.json -
        see PLUGIN_DEVELOPMENT.md's deprecation policy for how long."""
        for lp in self._plugins.values():
            if lp.state != "ok" or lp.instance is None:
                continue
            legacy = lp.manifest.get("legacy_routes") or {}
            target = _NamespacedRouter(router, lp.id, legacy_aliases=legacy)
            try:
                lp.instance.register_routes(target, BridgeContext(bridge, lp.id))
            except Exception as e:
                lp.state = "error"
                lp.error = f"register_routes: {e}"
                log.error("Plugin %s failed to register routes: %s", lp.id, e)


class _NamespacedRouter:
    """Restricts a plugin's register_routes() to /kx/plugin/<id>/* so it
    can't register a path that shadows a core Moonraker/kx route. Every
    plugin goes through this now, bundled or third-party - the special case
    that used to let "builtin"/"bundled" sources register directly on the
    real router is gone, so a fresh /kx/spoolman/status call and a fresh
    /kx/plugin/spoolman/status call are handled identically, not by one
    plugin being trusted more than another.

    `legacy_aliases` (from plugin.json's "legacy_routes": {"old/path":
    "new/path"}) additionally registers the SAME handler under a plugin's
    old, pre-v2 URL for one release's worth of backward compatibility - see
    PLUGIN_DEVELOPMENT.md's deprecation policy. New plugins simply omit
    "legacy_routes" and only ever get the namespaced path."""

    def __init__(self, router, plugin_id: str, legacy_aliases: dict[str, str] | None = None):
        self._router = router
        self._prefix = f"/kx/plugin/{plugin_id}/"
        # {new_path: old_path}, both already fully-qualified (leading "/").
        self._aliases = dict(legacy_aliases or {})

    def _check(self, path: str) -> str:
        if not path.startswith(self._prefix):
            raise ValueError(
                f"plugin route {path!r} must start with {self._prefix!r}"
            )
        return path

    def _alias_for(self, path: str) -> str | None:
        return self._aliases.get(path)

    def add_get(self, path, handler, **kw):
        result = self._router.add_get(self._check(path), handler, **kw)
        alias = self._alias_for(path)
        if alias:
            self._router.add_get(alias, handler, **kw)
        return result

    def add_post(self, path, handler, **kw):
        result = self._router.add_post(self._check(path), handler, **kw)
        alias = self._alias_for(path)
        if alias:
            self._router.add_post(alias, handler, **kw)
        return result

    def add_delete(self, path, handler, **kw):
        result = self._router.add_delete(self._check(path), handler, **kw)
        alias = self._alias_for(path)
        if alias:
            self._router.add_delete(alias, handler, **kw)
        return result

    def add_route(self, method, path, handler, **kw):
        result = self._router.add_route(method, self._check(path), handler, **kw)
        alias = self._alias_for(path)
        if alias:
            self._router.add_route(method, alias, handler, **kw)
        return result


def _ensure_namespace_package() -> types.ModuleType:
    """Creates (once) the synthetic `kx_plugins` namespace package that every
    discovered plugin is imported under, so plugin.py in two different
    plugin directories never collide as the same sys.modules key."""
    pkg = sys.modules.get(_NAMESPACE_PKG)
    if pkg is None:
        pkg = types.ModuleType(_NAMESPACE_PKG)
        pkg.__path__ = []  # extended per-plugin via submodule_search_locations
        sys.modules[_NAMESPACE_PKG] = pkg
    return pkg


def _load_plugin_dir(entry: Path, source: str, disabled_ids: set[str],
                      cfg_path: Path, printer_id: str, printer_dict: dict) -> LoadedPlugin | None:
    """Runs one plugin directory through the full discovery pipeline. Every
    stage is isolated: a failure produces a LoadedPlugin with state="error"/
    "incompatible" rather than raising, except a missing/unreadable
    plugin.json, which is silently skipped (not every subdirectory of a
    plugins root need be a plugin - e.g. stray files, __pycache__)."""
    manifest_path = entry / "plugin.json"
    if not manifest_path.is_file():
        return None

    pid = entry.name
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except Exception as e:
        return LoadedPlugin(id=pid, instance=None, kind="service", source=source,
                             state="error", path=str(entry),
                             error=f"invalid plugin.json: {e}")

    err = _validate_manifest(manifest, pid)
    if err:
        return LoadedPlugin(id=pid, instance=None, kind=manifest.get("kind", "service"),
                             source=source, state="error", manifest=manifest,
                             path=str(entry), error=err)

    if manifest.get("api_version") != PLUGIN_API_VERSION:
        return LoadedPlugin(id=pid, instance=None, kind=manifest["kind"], source=source,
                             state="incompatible", manifest=manifest, path=str(entry),
                             error=(f"plugin api_version {manifest.get('api_version')!r} "
                                    f"!= bridge api_version {PLUGIN_API_VERSION}"))

    if pid in disabled_ids:
        return LoadedPlugin(id=pid, instance=None, kind=manifest["kind"], source=source,
                             state="disabled", manifest=manifest, path=str(entry))

    widget_assets = _load_widget_assets(entry)

    try:
        instance = _import_and_instantiate(entry, manifest, cfg_path, printer_id, printer_dict)
    except Exception as e:
        log.error("Plugin %s failed to load: %s", pid, e)
        return LoadedPlugin(id=pid, instance=None, kind=manifest["kind"], source=source,
                             state="error", manifest=manifest, path=str(entry), error=str(e),
                             widget_assets=widget_assets)

    settings_errors = []
    try:
        settings_errors = validate_manifest_settings(instance.settings_fields())
        if settings_errors:
            log.error("Plugin %s: settings schema errors: %s", pid, "; ".join(settings_errors))
    except Exception as e:
        settings_errors = [f"settings_fields() raised: {e}"]
        log.error("Plugin %s: settings_fields() raised: %s", pid, e)

    return LoadedPlugin(id=pid, instance=instance, kind=manifest["kind"], source=source,
                         state="ok", manifest=manifest, path=str(entry),
                         widget_assets=widget_assets, settings_errors=settings_errors)


def _load_widget_assets(entry: Path) -> dict:
    """Reads plugins/<id>/widgets/<widget_id>/{widget.json,template.html,script.js}
    for every widget subdirectory found. A missing widgets/ directory is not
    an error (custom widgets are optional). A malformed individual widget
    (bad JSON, missing referenced file) is isolated to that one widget entry
    (result[widget_id]["error"] set, html/js left empty) rather than failing
    the whole plugin - the plugin's declarative fields/lifecycle hooks must
    keep working even if one widget definition is broken."""
    widgets_dir = entry / "widgets"
    if not widgets_dir.is_dir():
        return {}
    assets = {}
    for wdir in sorted(widgets_dir.iterdir()):
        if not wdir.is_dir():
            continue
        wid = wdir.name
        manifest_path = wdir / "widget.json"
        if not manifest_path.is_file():
            continue
        try:
            wmanifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            if not isinstance(wmanifest, dict):
                raise ValueError("widget.json must contain a JSON object")
            html_file = wmanifest.get("html", "template.html")
            js_file = wmanifest.get("js", "script.js")
            html = (wdir / html_file).read_text(encoding="utf-8") if (wdir / html_file).is_file() else ""
            js = (wdir / js_file).read_text(encoding="utf-8") if (wdir / js_file).is_file() else ""
            assets[wid] = {
                "id": wid,
                "title": wmanifest.get("title", wid),
                "html": html,
                "js": js,
                # Which named UI slot this widget targets ("settings",
                # "dashboard", "ams-slot", "print-dialog", "header"). None =
                # legacy widget: rendered only on the settings card, with its
                # JS executed per render, as before slots existed.
                "slot": wmanifest.get("slot"),
                # Optional GridStack sizing for slot="dashboard".
                "dashboard": wmanifest.get("dashboard"),
                "order": wmanifest.get("order", 0),
                "error": None,
            }
        except Exception as e:
            log.warning("Plugin widget %s/%s failed to load: %s", entry.name, wid, e)
            assets[wid] = {"id": wid, "title": wid, "html": "", "js": "",
                           "slot": None, "dashboard": None, "order": 0, "error": str(e)}
    return assets


def _validate_manifest(manifest: dict, dirname: str) -> str | None:
    """Returns an error message, or None if the manifest is well-formed
    enough to attempt import. Does not check api_version (separate stage, so
    an incompatible plugin gets its own "incompatible" state, not "error")."""
    if not isinstance(manifest, dict):
        return "plugin.json must contain a JSON object"
    for req in ("id", "api_version", "name", "version", "kind", "entry"):
        if req not in manifest:
            return f"plugin.json missing required key {req!r}"
    pid = manifest["id"]
    if not _ID_RE.match(pid or ""):
        return f"invalid plugin id {pid!r} (must match {_ID_RE.pattern})"
    if pid != dirname:
        return f"plugin id {pid!r} does not match directory name {dirname!r}"
    if manifest["kind"] not in ("service", "shim"):
        return f"invalid kind {manifest['kind']!r} (must be 'service' or 'shim')"
    if not _ENTRY_RE.match(manifest["entry"]):
        return f"invalid entry {manifest['entry']!r} (expected 'module:ClassName')"
    return None


def _import_and_instantiate(entry: Path, manifest: dict, cfg_path: Path,
                             printer_id: str, printer_dict: dict):
    """Imports `<module>` from the plugin dir under kx_plugins.<id>, then
    instantiates the `ClassName` named in entry. Raises on any failure - the
    caller (_load_plugin_dir) turns that into a LoadedPlugin(state="error")."""
    pid = manifest["id"]
    module_name, class_name = _ENTRY_RE.match(manifest["entry"]).groups()

    # Always (re)bind the plugin's namespace-package path to *this* entry
    # dir and drop any previously-imported module for it - otherwise a
    # rescan (or two same-id plugins loaded across test runs) would
    # silently keep serving whatever was imported first, from a directory
    # that may no longer even be the active source for this id.
    pkg_name = f"{_NAMESPACE_PKG}.{pid}"
    full_module_name = f"{pkg_name}.{module_name}"
    for stale in [k for k in sys.modules if k == pkg_name or k.startswith(pkg_name + ".")]:
        del sys.modules[stale]
    pkg = types.ModuleType(pkg_name)
    pkg.__path__ = [str(entry)]
    sys.modules[pkg_name] = pkg

    module = importlib.import_module(full_module_name)
    cls = getattr(module, class_name)

    kind = manifest["kind"]
    expected_base = ServicePlugin if kind == "service" else ProtocolShimPlugin
    if not (isinstance(cls, type) and issubclass(cls, expected_base)):
        raise TypeError(f"{manifest['entry']} is not a subclass of {expected_base.__name__}")

    # settings_fields() is a classmethod precisely so it's callable here,
    # before the plugin exists - PluginConfig needs the field list to know
    # what to read/coerce, and a ServicePlugin's __init__ needs a ready cfg.
    fields = cls.settings_fields()

    if kind != "service":
        instance = cls()
        # A shim may still declare settings_fields() (ProtocolShimPlugin's
        # own docstring says so - a static info widget or, like the example
        # plugin, a pure settings-schema reference) even though its
        # constructor takes no (cfg, printer_id) args. Attach cfg the same
        # way a ServicePlugin gets it, after construction, so
        # settings_schema()'s default (self.cfg.as_dict()) isn't silently {}
        # for a shim that actually has fields.
        if fields:
            field_keys = {f["key"] for f in fields}
            overrides = {k: v for k, v in printer_dict.items() if k in field_keys}
            instance.cfg = PluginConfig(pid, fields, cfg_path, overrides=overrides)
        return instance

    field_keys = {f["key"] for f in fields}
    overrides = {k: v for k, v in printer_dict.items() if k in field_keys}
    cfg = PluginConfig(pid, fields, cfg_path, overrides=overrides)
    instance = cls(cfg, printer_id)
    instance.cfg = cfg
    return instance
