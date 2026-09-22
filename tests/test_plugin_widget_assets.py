"""PluginRegistry.discover(): loading plugin-provided widget HTML/JS assets
from plugins/<id>/widgets/<widget_id>/{widget.json,template.html,script.js}.

A plugin's own widget/custom UI is optional and isolated per-widget: a
missing widgets/ directory is not an error, and a malformed individual
widget definition must not break the plugin's declarative fields or
lifecycle hooks - only that one widget's html/js stay empty with an error
message attached.
"""
import json
from pathlib import Path

from bridge_plugin_loader import PluginRegistry, PLUGIN_API_VERSION


def _cfg_path(tmp_path):
    return tmp_path / "__cfg__.ini"


_SHIM_MANIFEST = {
    "id": "shimplug", "api_version": PLUGIN_API_VERSION, "name": "Shim Plugin",
    "version": "1.0.0", "kind": "shim", "entry": "plugin:MyShim",
}

_SHIM_BODY = """
from bridge_plugins import ProtocolShimPlugin

class MyShim(ProtocolShimPlugin):
    def register_routes(self, router, bridge):
        pass
"""


def _write_plugin(root: Path, plugin_id: str, manifest: dict, body: str):
    d = root / plugin_id
    d.mkdir(parents=True, exist_ok=True)
    (d / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (d / "__init__.py").write_text("", encoding="utf-8")
    (d / "plugin.py").write_text(body, encoding="utf-8")
    return d


def _write_widget(plugin_dir: Path, widget_id: str, manifest: dict | None = None,
                   html: str | None = None, js: str | None = None):
    wdir = plugin_dir / "widgets" / widget_id
    wdir.mkdir(parents=True, exist_ok=True)
    if manifest is not None:
        (wdir / "widget.json").write_text(json.dumps(manifest), encoding="utf-8")
    if html is not None:
        (wdir / "template.html").write_text(html, encoding="utf-8")
    if js is not None:
        (wdir / "script.js").write_text(js, encoding="utf-8")
    return wdir


def test_plugin_without_widgets_dir_has_empty_widget_assets(tmp_path):
    _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "ok"
    assert lp.widget_assets == {}


def test_widget_html_and_js_are_loaded(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    _write_widget(d, "temp_display",
                  manifest={"title": "Temperature"},
                  html="<div id='t'></div>", js="console.log('hi');")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "ok"
    widget = lp.widget_assets["temp_display"]
    assert widget["title"] == "Temperature"
    assert widget["html"] == "<div id='t'></div>"
    assert widget["js"] == "console.log('hi');"
    assert widget["error"] is None


def test_widget_defaults_title_to_id_when_missing(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    _write_widget(d, "temp_display", manifest={}, html="<div></div>", js="")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    widget = reg.get("shimplug").widget_assets["temp_display"]
    assert widget["title"] == "temp_display"


def test_malformed_widget_json_isolated_to_that_widget(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    wdir = d / "widgets" / "broken"
    wdir.mkdir(parents=True)
    (wdir / "widget.json").write_text("{not valid json", encoding="utf-8")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    # The plugin itself must still load fine - only the widget is broken.
    assert lp.state == "ok"
    assert lp.widget_assets["broken"]["error"] is not None
    assert lp.widget_assets["broken"]["html"] == ""


def test_one_broken_widget_does_not_affect_other_widgets(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    _write_widget(d, "good", manifest={"title": "Good"}, html="<p>ok</p>", js="")
    wdir = d / "widgets" / "bad"
    wdir.mkdir(parents=True)
    (wdir / "widget.json").write_text("not json at all {{{", encoding="utf-8")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.widget_assets["good"]["error"] is None
    assert lp.widget_assets["good"]["html"] == "<p>ok</p>"
    assert lp.widget_assets["bad"]["error"] is not None


def test_missing_referenced_files_result_in_empty_strings_not_error(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    wdir = d / "widgets" / "sparse"
    wdir.mkdir(parents=True)
    (wdir / "widget.json").write_text(json.dumps({"title": "Sparse"}), encoding="utf-8")
    # No template.html / script.js written at all.

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    widget = reg.get("shimplug").widget_assets["sparse"]
    assert widget["html"] == ""
    assert widget["js"] == ""
    assert widget["error"] is None


def test_custom_html_js_filenames_via_manifest(tmp_path):
    d = _write_plugin(tmp_path, "shimplug", _SHIM_MANIFEST, _SHIM_BODY)
    wdir = d / "widgets" / "custom_names"
    wdir.mkdir(parents=True)
    (wdir / "widget.json").write_text(
        json.dumps({"title": "Custom", "html": "index.html", "js": "main.js"}),
        encoding="utf-8",
    )
    (wdir / "index.html").write_text("<span>custom</span>", encoding="utf-8")
    (wdir / "main.js").write_text("var x=1;", encoding="utf-8")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    widget = reg.get("shimplug").widget_assets["custom_names"]
    assert widget["html"] == "<span>custom</span>"
    assert widget["js"] == "var x=1;"


def test_broken_widget_does_not_prevent_plugin_instantiation_error_state_too(tmp_path):
    """Widget loading happens even when the plugin's own Python import fails -
    isolation must hold in both directions (widget assets are file-only,
    independent of whether the Python class could be instantiated)."""
    manifest = dict(_SHIM_MANIFEST)
    body = "raise RuntimeError('boom')"
    d = _write_plugin(tmp_path, "shimplug", manifest, body)
    _write_widget(d, "good", manifest={"title": "Good"}, html="<p>ok</p>", js="")

    reg = PluginRegistry.discover([("user", tmp_path)], disabled_ids=set(), cfg_path=_cfg_path(tmp_path))

    lp = reg.get("shimplug")
    assert lp.state == "error"
    assert lp.widget_assets["good"]["html"] == "<p>ok</p>"
