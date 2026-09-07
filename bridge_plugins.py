"""
bridge_plugins.py - internal plugin base interfaces for KX-Bridge integrations.

Two categories:
  - ServicePlugin: owns a client, a config.ini section, settings-UI fields,
    and lifecycle hooks into the bridge (poll loop, MQTT events, state
    transitions). Spoolman and KXGauge implement this.
  - ProtocolShimPlugin: no client, no config, no state - just registers
    routes/behavior that make the bridge compatible with a third-party
    consumer. Obico implements this.

This is an internal interface only - there is no dynamic loading/scanning of
third-party plugin files (yet). Plugin instances are constructed directly in
KobraXBridge.__init__ and held in bridge._service_plugins / bridge._shim_plugins.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

from abc import ABC, abstractmethod


class RouteRegistrar(ABC):
    """Something that wants to add HTTP routes to the aiohttp app."""

    @abstractmethod
    def register_routes(self, router, bridge) -> None:
        ...


class ProtocolShimPlugin(RouteRegistrar):
    """No client, no config section, no lifecycle - just compatibility
    routes/behavior for a specific external consumer. May still contribute
    a settings card (e.g. a static info widget explaining how the external
    consumer is configured, like Obico's), via the same
    settings_fields()/settings_widgets() shape as ServicePlugin, so the
    generic renderer can treat both plugin categories uniformly. Config
    persistence hooks are omitted - a shim plugin with real config.ini
    fields would need ServicePlugin's apply_settings() machinery instead."""
    name: str = "shim"

    def is_configured(self) -> bool:
        return True

    def health_check(self) -> bool:
        return True

    def settings_fields(self) -> list[dict]:
        return []

    def settings_widgets(self) -> list[dict]:
        return []

    def settings_schema(self) -> dict:
        return {}


class ServicePlugin(RouteRegistrar):
    """Has an HTTP client, config.ini section(s), lifecycle hooks, and a
    settings-UI contribution.

    The hook methods below are intentionally non-abstract (default no-op):
    Spoolman needs on_poll_tick/on_mqtt_event but not on_state_change;
    KXGauge needs on_state_change/on_mqtt_event but not on_poll_tick. Forcing
    every plugin to override every hook would just add boilerplate.
    """
    name: str = "service"

    def on_boot(self, bridge) -> None:
        """Called once from KobraXBridge.__init__ after all plugins are built."""

    def on_shutdown(self, bridge) -> None:
        """Called when the bridge is going offline/shutting down."""

    def on_poll_tick(self, bridge, box_data: dict | None, activity_map: dict) -> None:
        """Called once per successful poll-loop iteration."""

    def on_state_change(self, bridge, kobra_state: str) -> None:
        """Called whenever kobra_state changes outside of an MQTT print/report
        event (e.g. offline/reconnect transitions in the poll loop)."""

    def on_mqtt_event(self, bridge, topic: str, payload: dict) -> None:
        """Called from the MQTT callback dispatch after the bridge's own
        handler for that topic has already updated bridge state."""

    def health_check(self) -> bool:
        return False

    def is_configured(self) -> bool:
        return False

    def settings_fields(self) -> list[dict]:
        """Declarative settings fields (see bridge_plugin_schema.py for the
        exact dict shape and field types). The default settings_schema()/
        apply_settings() below derive their behavior from this list, so a
        plugin with simple flat config.ini options needs to override only
        this - not settings_schema()/apply_settings() themselves. A plugin
        with fields the declarative schema can't express (e.g. KXGauge's
        mapping lives on the instance, not on args) overrides those two
        methods directly instead, or in addition."""
        return []

    def settings_schema(self) -> dict:
        """Flat {key: value} entries to merge into the /api/settings GET
        response. Default: derived from settings_fields()."""
        import bridge_plugin_schema as _schema
        return _schema.schema_to_payload(self, getattr(self, "_args", None))

    def apply_settings(self, bridge, data: dict, cfg) -> None:
        """Apply the incoming POST body to this plugin's config.ini section(s)
        on the given (already section-ensured) ConfigParser. Must not write
        the file itself - the bridge does that once for all plugins.
        Default: derived from settings_fields()."""
        import bridge_plugin_schema as _schema
        _schema.apply_schema(self, data, cfg)

    def config_sections(self) -> list[str]:
        """Section names this plugin owns, so the bridge can pre-ensure them
        with cfg.add_section() before calling apply_settings()."""
        return []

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
