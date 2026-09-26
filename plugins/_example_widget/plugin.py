"""
plugin.py - ExampleWidgetPlugin, a reference plugin demonstrating a
plugin-provided custom widget (see widgets/temp_display/).

This is a documentation/verification artifact, not a real integration -
safe to delete. It shows the minimum a third-party plugin needs to ship
its own HTML/JS widget instead of relying on a bridge-known widget type.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

from bridge_plugins import ProtocolShimPlugin


class ExampleWidgetPlugin(ProtocolShimPlugin):
    name = "_example_widget"

    def register_routes(self, router, ctx) -> None:
        pass

    @classmethod
    def settings_fields(cls) -> list[dict]:
        # One field per type FIELD_TYPES supports (bridge_plugin_schema.py) -
        # a copy-paste reference for a real plugin's settings_fields(), not
        # anything this example plugin actually reads. label_key resolves
        # against this plugin's own lang/en.json (see PLUGIN_DEVELOPMENT.md
        # section 8) - never the core translation files.
        return [
            {"key": "example_string", "option": "string_field", "type": "string",
             "label_key": "settings_example_string", "default": ""},
            {"key": "example_url", "option": "url_field", "type": "url",
             "label_key": "settings_example_url", "default": ""},
            {"key": "example_password", "option": "password_field", "type": "password",
             "label_key": "settings_example_password", "default": ""},
            {"key": "example_int", "option": "int_field", "type": "int",
             "label_key": "settings_example_int", "default": 30, "min": 0, "max": 3600},
            {"key": "example_float", "option": "float_field", "type": "float",
             "label_key": "settings_example_float", "default": 1.0, "min": 0, "max": 10},
            {"key": "example_bool", "option": "bool_field", "type": "bool",
             "label_key": "settings_example_bool", "default": 0},
            {"key": "example_enum", "option": "enum_field", "type": "enum",
             "label_key": "settings_example_enum", "default": "a", "options": ["a", "b", "c"]},
            {"key": "example_mapping", "option": "mapping_field", "type": "mapping",
             "label_key": "settings_example_mapping", "keys": ["x", "y"],
             "value_options": ["low", "high"], "default": {"x": "low", "y": "low"}},
        ]

    def settings_widgets(self) -> list[dict]:
        return [
            {"type": "custom", "id": "temp_display"},
            {"type": "custom", "id": "slot_badge"},
            {"type": "custom", "id": "print_guard"},
        ]
