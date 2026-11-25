"""PluginRegistry.discover(): filesystem-based plugin loading.

Every stage - manifest read, validation, api_version check, import,
instantiation - is individually isolated so a single broken plugin
directory never prevents the bridge from booting or the rest of the
plugins directory from loading. These tests build synthetic plugin
directories under tmp_path rather than touching the repo's real plugins.
"""
import json
import tempfile
import textwrap
from pathlib import Path

import pytest

from bridge_plugin_loader import PluginRegistry, PLUGIN_API_VERSION


def _cfg_path(tmp_path):
    return tmp_path / "config.ini"


def _write_plugin(root: Path, plugin_id: str, manifest: dict | None = None,
                   module_body: str = "", module_name: str = "plugin",
                   write_init: bool = True):
    d = root / plugin_id
    d.mkdir(parents=True, exist_ok=True)
    if manifest is not None:
        (d / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    if write_init:
        (d / "__init__.py").write_text("", encoding="utf-8")
    if module_body:
        (d / f"{module_name}.py").write_text(textwrap.dedent(module_body), encoding="utf-8")
    return d


_SHIM_MANIFEST = lambda pid="shimplug": {
    "id": pid, "api_version": PLUGIN_API_VERSION, "name": "Shim Plugin",
    "version": "1.0.0", "kind": "shim", "entry": "plugin:MyShim",
}

_SHIM_BODY = """
    from bridge_plugins import ProtocolShimPlugin

    class MyShim(ProtocolShimPlugin):
        def register_routes(self, router, bridge):
            pass
"""

_SERVICE_MANIFEST = lambda pid="svcplug": {
    "id": pid, "api_version": PLUGIN_API_VERSION, "name": "Service Plugin",
    "version": "1.0.0", "kind": "service", "entry": "plugin:MyService",
}

_SERVICE_BODY = """
    from bridge_plugins import ServicePlugin

    class MyService(ServicePlugin):
        def __init__(self, cfg, printer_id):
            self.cfg = cfg
            self.printer_id = printer_id
        def register_routes(self, router, bridge):
            pass
"""


def test_valid_shim_plugin_loads(tmp_path):
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST(), _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp is not None
    assert lp.state == "ok"
    assert lp.instance is not None
    assert reg.active_shims() == [lp.instance]


def test_valid_service_plugin_loads_with_cfg(tmp_path):
    _write_plugin(tmp_path, "svcplug", _SERVICE_MANIFEST(), _SERVICE_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(),
                                   cfg_path=_cfg_path(tmp_path), printer_id="7")

    lp = reg.get("svcplug")
    assert lp.state == "ok"
    assert lp.instance.printer_id == "7"
    assert reg.active_services() == [lp.instance]


def test_missing_plugin_json_is_silently_skipped(tmp_path):
    d = tmp_path / "not_a_plugin"
    d.mkdir()
    (d / "readme.txt").write_text("just a stray dir")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    assert reg.get("not_a_plugin") is None


def test_malformed_json_is_isolated(tmp_path):
    d = tmp_path / "badjson"
    d.mkdir()
    (d / "plugin.json").write_text("{not valid json", encoding="utf-8")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("badjson")
    assert lp.state == "error"
    assert "plugin.json" in lp.error


def test_incompatible_api_version_never_imports_the_module(tmp_path):
    manifest = _SHIM_MANIFEST("futureplug")
    manifest["api_version"] = 999
    # If this module were imported, it would raise - proving it wasn't.
    body = "raise RuntimeError('should never be imported')"
    _write_plugin(tmp_path, "futureplug", manifest, body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("futureplug")
    assert lp.state == "incompatible"
    assert lp.instance is None


def test_plugin_raising_at_import_is_isolated_and_others_still_load(tmp_path):
    _write_plugin(tmp_path, "broken", _SHIM_MANIFEST("broken"),
                  "raise ImportError('missing dependency')")
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST(), _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    broken = reg.get("broken")
    assert broken.state == "error"
    assert "missing dependency" in broken.error
    good = reg.get("shimplug")
    assert good.state == "ok"


def test_plugin_raising_in_constructor_is_isolated(tmp_path):
    body = """
        from bridge_plugins import ServicePlugin

        class MyService(ServicePlugin):
            def __init__(self, cfg, printer_id):
                raise RuntimeError("bad config")
            def register_routes(self, router, bridge):
                pass
    """
    _write_plugin(tmp_path, "svcplug", _SERVICE_MANIFEST(), body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("svcplug")
    assert lp.state == "error"
    assert "bad config" in lp.error


def test_id_mismatch_with_directory_name_is_rejected(tmp_path):
    manifest = _SHIM_MANIFEST("declared_id")
    _write_plugin(tmp_path, "actual_dirname", manifest, _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("actual_dirname")
    assert lp.state == "error"
    assert "does not match directory" in lp.error


def test_wrong_base_class_is_rejected(tmp_path):
    # kind says "shim" but the class extends ServicePlugin.
    body = """
        from bridge_plugins import ServicePlugin

        class MyShim(ServicePlugin):
            def register_routes(self, router, bridge):
                pass
    """
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST(), body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "error"
    assert "subclass" in lp.error


def test_disabled_plugin_is_never_imported(tmp_path):
    body = "raise RuntimeError('should never be imported')"
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST(), body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids={"shimplug"}, cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "disabled"
    assert lp.instance is None


def test_user_root_overrides_bundled_root_on_same_id(tmp_path):
    bundled_root = tmp_path / "bundled"
    user_root = tmp_path / "user"

    body_bundled = _SHIM_BODY
    body_user = """
        from bridge_plugins import ProtocolShimPlugin

        class MyShim(ProtocolShimPlugin):
            marker = "user-version"
            def register_routes(self, router, bridge):
                pass
    """
    _write_plugin(bundled_root, "shimplug", _SHIM_MANIFEST(), body_bundled)
    _write_plugin(user_root, "shimplug", _SHIM_MANIFEST(), body_user)

    reg = PluginRegistry.discover(
        [("bundled", bundled_root), ("user", user_root)],
        disabled_ids=set(), cfg_path=_cfg_path(tmp_path),
    )

    lp = reg.get("shimplug")
    assert lp.source == "user"
    assert getattr(lp.instance, "marker", None) == "user-version"


def test_missing_required_manifest_key_is_rejected(tmp_path):
    manifest = _SHIM_MANIFEST()
    del manifest["entry"]
    _write_plugin(tmp_path, "shimplug", manifest, _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "error"
    assert "entry" in lp.error


def test_missing_init_py_is_isolated(tmp_path):
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST(), _SHIM_BODY, write_init=False)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    # Missing __init__.py still works with our synthetic-namespace import
    # (submodule_search_locations doesn't require it) OR fails cleanly -
    # either way it must not raise out of discover().
    assert lp.state in ("ok", "error")


def test_two_plugins_with_same_module_filename_do_not_collide(tmp_path):
    body_a = """
        from bridge_plugins import ProtocolShimPlugin
        class MyShim(ProtocolShimPlugin):
            marker = "a"
            def register_routes(self, router, bridge):
                pass
    """
    body_b = """
        from bridge_plugins import ProtocolShimPlugin
        class MyShim(ProtocolShimPlugin):
            marker = "b"
            def register_routes(self, router, bridge):
                pass
    """
    _write_plugin(tmp_path, "plugin_a", _SHIM_MANIFEST("plugin_a"), body_a)
    _write_plugin(tmp_path, "plugin_b", _SHIM_MANIFEST("plugin_b"), body_b)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    a = reg.get("plugin_a")
    b = reg.get("plugin_b")
    assert a.state == "ok" and b.state == "ok"
    assert a.instance.marker == "a"
    assert b.instance.marker == "b"


def test_settings_schema_error_stays_ok_but_flags_settings_errors(tmp_path):
    """A plugin whose settings_fields() has a schema mistake (here: an 'enum'
    field with no 'options') still loads and keeps its lifecycle hooks -
    only lp.settings_errors gets populated so the Settings->Plugins page can
    show a banner and suppress just the settings card (see
    bridge_plugin_endpoints._plugin_summary)."""
    body = """
        from bridge_plugins import ServicePlugin

        class MyService(ServicePlugin):
            def __init__(self, cfg, printer_id):
                self.cfg = cfg
                self.printer_id = printer_id
            def register_routes(self, router, bridge):
                pass
            @classmethod
            def settings_fields(cls):
                return [{"key": "mode", "option": "mode", "type": "enum", "default": "a"}]
    """
    _write_plugin(tmp_path, "badschema", _SERVICE_MANIFEST("badschema"), body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("badschema")
    assert lp.state == "ok"
    assert lp.instance is not None
    assert len(lp.settings_errors) == 1
    assert "enum" in lp.settings_errors[0]


def test_settings_schema_ok_leaves_settings_errors_empty(tmp_path):
    _write_plugin(tmp_path, "svcplug", _SERVICE_MANIFEST(), _SERVICE_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    assert reg.get("svcplug").settings_errors == []


def test_shim_plugin_with_settings_fields_gets_a_cfg_attached(tmp_path):
    """A ProtocolShimPlugin (kind="shim") may still declare settings_fields()
    - its docstring says so, and the bundled example plugin does, to double
    as a copy-paste settings reference. Regression: the loader used to call
    cls() for every non-service plugin and never look at settings_fields()
    at all, so a shim's declared fields never got a PluginConfig attached -
    settings_schema()'s default (self.cfg.as_dict() if self.cfg else {})
    silently returned {} for a shim with real fields, and /api/settings
    (bridge_endpoints.py) never saw its values either, since it only ever
    iterated the bridge's ServicePlugin list."""
    body = """
        from bridge_plugins import ProtocolShimPlugin

        class MyShim(ProtocolShimPlugin):
            def register_routes(self, router, bridge):
                pass
            @classmethod
            def settings_fields(cls):
                return [{"key": "shim_greeting", "option": "greeting",
                         "type": "string", "default": "hi"}]
    """
    _write_plugin(tmp_path, "shimwithsettings", _SHIM_MANIFEST("shimwithsettings"), body)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimwithsettings")
    assert lp.state == "ok"
    assert getattr(lp.instance, "cfg", None) is not None
    assert lp.instance.cfg.get("shim_greeting") == "hi"
    assert lp.instance.settings_schema() == {"shim_greeting": "hi"}


def test_shim_plugin_without_settings_fields_gets_no_cfg(tmp_path):
    """The common case (Obico, mqtt_debug): a shim with no settings_fields()
    at all must NOT get a PluginConfig - matches the pre-existing "only a
    shim that actually declares fields needs one" contract documented on
    ProtocolShimPlugin."""
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST("shimplug"), _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "ok"
    assert getattr(lp.instance, "cfg", None) is None
