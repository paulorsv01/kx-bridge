"""acme_thirdparty - fixture plugin proving a genuinely third-party plugin
(no relation to KX-Bridge, imports only bridge_plugins/bridge_plugin_api,
never anything internal) works end to end through PluginRegistry.discover()
without a single core-repo change: its own settings field, its own route
(auto-namespaced under /kx/plugin/acme_thirdparty/), its own widget, its
own translation file, and a lifecycle hook receiving a real BridgeContext.
"""

from bridge_plugins import ServicePlugin


class AcmePlugin(ServicePlugin):
    name = "acme_thirdparty"

    def __init__(self, cfg, printer_id):
        self.cfg = cfg
        self.printer_id = printer_id
        self.boot_count = 0

    def on_boot(self, ctx) -> None:
        self.boot_count += 1

    def register_routes(self, router, ctx) -> None:
        router.add_get(
            f"/kx/plugin/{ctx.id}/hello",
            lambda request: ctx.json({"hello": "from acme"}),
        )

    @classmethod
    def settings_fields(cls) -> list[dict]:
        return [
            {"key": "acme_greeting", "option": "greeting", "type": "string",
             "label_key": "lbl_acme_greeting", "default": "hi"},
        ]

    def settings_widgets(self) -> list[dict]:
        return [{"type": "custom", "id": "hello"}]

    def is_configured(self) -> bool:
        return True

    def health_check(self) -> bool:
        return True
