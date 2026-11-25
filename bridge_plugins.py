"""
bridge_plugins.py - internal plugin base interfaces for KX-Bridge integrations.

Two categories:
  - ServicePlugin: owns a client, a config.ini section, settings-UI fields,
    and lifecycle hooks into the bridge (poll loop, MQTT events, state
    transitions). Spoolman and KXGauge implement this.
  - ProtocolShimPlugin: no client, no config, no state - just registers
    routes/behavior that make the bridge compatible with a third-party
    consumer. Obico implements this.

Plugins are discovered and loaded dynamically by bridge_plugin_loader.py, both
bundled ones (shipped under plugins/) and third-party ones (dropped into a
user plugin directory) - both go through the identical loading and dispatch
path. A ServicePlugin's settings_fields() must be callable before the plugin
is instantiated (the loader builds its PluginConfig from that list and passes
it to the constructor as `cfg`), hence it is a classmethod.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

from abc import ABC, abstractmethod


class RouteRegistrar(ABC):
    """Something that wants to add HTTP routes to the aiohttp app."""

    @abstractmethod
    def register_routes(self, router, ctx) -> None:
        """`ctx` is a bridge_plugin_api.BridgeContext, not the raw bridge -
        route handlers registered here typically close over it, e.g.
        `router.add_get(path, lambda req: self.handle_x(ctx, req))`."""
        ...


class ProtocolShimPlugin(RouteRegistrar):
    """No client, no config section, no lifecycle - just compatibility
    routes/behavior for a specific external consumer. May still contribute
    a settings card (e.g. a static info widget explaining how the external
    consumer is configured, like Obico's), via the same
    settings_fields()/settings_widgets() shape as ServicePlugin, so the
    generic renderer can treat both plugin categories uniformly. A shim with
    an empty settings_fields() (the default) gets no PluginConfig at all -
    only a shim that actually declares fields needs one."""
    name: str = "shim"

    def is_configured(self) -> bool:
        return True

    def health_check(self) -> bool:
        return True

    @classmethod
    def settings_fields(cls) -> list[dict]:
        return []

    def settings_widgets(self) -> list[dict]:
        return []

    def settings_schema(self) -> dict:
        cfg = getattr(self, "cfg", None)
        return cfg.as_dict() if cfg is not None else {}

    def on_database_item(self, ctx, namespace: str, key: str):
        """See ServicePlugin.on_database_item - a shim (Obico) is exactly
        the kind of plugin that needs this, having no other lifecycle hooks
        at all. Return None to decline (not your namespace)."""
        return None


class ServicePlugin(RouteRegistrar):
    """Has an HTTP client, config.ini section(s), lifecycle hooks, and a
    settings-UI contribution.

    The hook methods below are intentionally non-abstract (default no-op):
    Spoolman needs on_poll_tick/on_mqtt_event but not on_state_change;
    KXGauge needs on_state_change/on_mqtt_event but not on_poll_tick. Forcing
    every plugin to override every hook would just add boilerplate.
    """
    name: str = "service"

    def on_boot(self, ctx) -> None:
        """Called once from KobraXBridge.__init__ after all plugins are built.
        `ctx` is a bridge_plugin_api.BridgeContext (every hook below receives
        the same kind of object, never the raw bridge)."""

    def on_shutdown(self, ctx) -> None:
        """Called when the bridge is going offline/shutting down."""

    def on_poll_tick(self, ctx, box_data: dict | None, activity_map: dict) -> None:
        """Called once per successful poll-loop iteration."""

    def on_state_change(self, ctx, kobra_state: str) -> None:
        """Called whenever kobra_state changes outside of an MQTT print/report
        event (e.g. offline/reconnect transitions in the poll loop)."""

    def on_mqtt_event(self, ctx, topic: str, payload: dict) -> None:
        """Called from the MQTT callback dispatch after the bridge's own
        handler for that topic has already updated bridge state."""

    def on_settings_changed(self, ctx) -> None:
        """Called once, right after a /api/settings POST has written this
        plugin's fields to config.ini and self.cfg.reload() has already run -
        self.cfg reflects the new values by the time this fires. Optional:
        only needed by a plugin that caches a settings value on the instance
        (e.g. KXGauge's live state->emotion mapping) rather than reading
        self.cfg fresh every time it's needed."""

    def on_database_item(self, ctx, namespace: str, key: str):
        """Optional: handles GET /server/database/item?namespace=...[&key=...].
        Check `namespace` first and return None immediately if it's not
        yours - dispatch_first() calls every active plugin in turn and uses
        the first non-None result, so an unfiltered handler would shadow
        whichever plugin was meant to own a namespace it doesn't recognize.
        Formalizes what used to be Obico's hand-wired special case in
        bridge_endpoints.handle_moonraker_database. Most plugins never need
        this; ctx.kv() is the simpler way to read/write a namespace from
        elsewhere in the plugin."""
        return None

    def health_check(self) -> bool:
        return False

    def is_configured(self) -> bool:
        return False

    @classmethod
    def settings_fields(cls) -> list[dict]:
        """Declarative settings fields (see bridge_plugin_schema.py for the
        exact dict shape and field types). A classmethod because the loader
        needs this list BEFORE constructing the plugin - it builds this
        plugin's PluginConfig from it and passes that to __init__ as `cfg`.
        A plugin with fields the declarative schema can't express (e.g.
        KXGauge's mapping) still declares them here for PluginConfig to
        resolve/persist; only settings_schema() needs a small override for
        shaping the /api/settings payload beyond a flat dict."""
        return []

    def settings_schema(self) -> dict:
        """Flat {key: value} entries to merge into the /api/settings GET
        response. Default: self.cfg.as_dict() (see PluginConfig)."""
        cfg = getattr(self, "cfg", None)
        return cfg.as_dict() if cfg is not None else {}

    def settings_widgets(self) -> list[dict]:
        """Declares custom, bridge-shipped UI widgets this plugin's settings
        card needs beyond plain settings_fields() - e.g. Spoolman's AMS
        slot->spool assignment (driven by live data from the Spoolman
        server, not a static config value) or KXGauge's state->emotion
        mapping table. Each entry is {"type": "<known-widget-id>", ...}; the
        frontend's PLUGIN_WIDGETS dispatch table (app.js) renders it. An
        unknown widget id renders a small "unsupported" note rather than
        breaking the card - this only ever lists bridge-shipped widgets by
        name, never third-party JS/HTML."""
        return []
