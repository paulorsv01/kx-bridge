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

    def register_routes(self, router, bridge) -> None:
        pass

    def settings_widgets(self) -> list[dict]:
        return [
            {"type": "custom", "id": "temp_display"},
            {"type": "custom", "id": "slot_badge"},
            {"type": "custom", "id": "print_guard"},
        ]
