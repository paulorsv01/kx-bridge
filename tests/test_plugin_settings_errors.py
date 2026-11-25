"""PluginEndpointsMixin._plugin_summary(): settings_errors suppresses the
settings card (fields/values stay empty) without touching widgets - the
plugin keeps functioning, only its Settings page card shows an error banner
instead of its fields (see bridge_plugin_loader._load_plugin_dir, which
populates LoadedPlugin.settings_errors via validate_manifest_settings())."""

from bridge_plugin_endpoints import PluginEndpointsMixin
from bridge_plugin_loader import LoadedPlugin


class _FakeInstance:
    def is_configured(self):
        return True

    def health_check(self):
        return True

    def settings_fields(self):
        return [{"key": "mode", "option": "mode", "type": "enum", "default": "a"}]

    def settings_widgets(self):
        return [{"type": "kxgauge_test"}]

    def settings_schema(self):
        return {"mode": "a"}


class _Host(PluginEndpointsMixin):
    pass


def test_settings_errors_suppresses_fields_and_values_but_not_widgets():
    lp = LoadedPlugin(
        id="badschema", instance=_FakeInstance(), kind="service", state="ok",
        manifest={"name": "Bad Schema Plugin"},
        settings_errors=["field[0] (mode): type 'enum' requires non-empty 'options'"],
    )

    summary = _Host()._plugin_summary(lp)

    assert summary["settings_errors"] == [
        "field[0] (mode): type 'enum' requires non-empty 'options'"
    ]
    assert summary["fields"] == []
    assert summary["values"] == {}
    assert summary["widgets"] == [{"type": "kxgauge_test"}]


def test_no_settings_errors_leaves_fields_and_values_populated():
    lp = LoadedPlugin(
        id="goodplug", instance=_FakeInstance(), kind="service", state="ok",
        manifest={"name": "Good Plugin"},
    )

    summary = _Host()._plugin_summary(lp)

    assert summary["settings_errors"] == []
    assert summary["fields"] == _FakeInstance().settings_fields()
    assert summary["values"] == {"mode": "a"}
