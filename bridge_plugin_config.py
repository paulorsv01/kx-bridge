"""
bridge_plugin_config.py - per-plugin settings storage independent of argparse.

The old model required every plugin field to be wired through three places in
the core (argparse `add_argument`, a config_loader.py env-var shortcut, and a
hand-written line in `_build_per_printer_args`) before a plugin could read its
own setting. That makes a third-party plugin - one the core has never heard
of - unable to have settings at all.

PluginConfig replaces that: every field a plugin declares in settings_fields()
is read from (in this order) a per-printer override dict, the plugin's own
`[plugin:<id>]` config.ini section, an optional legacy section/option (so
existing `[spoolman]`/`[kxgauge]` sections and CLI/env values keep working
without the core knowing about them), and finally the field's own default.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import configparser
import logging
import pathlib

import bridge_plugin_schema as _schema

log = logging.getLogger("bridge")

# config.ini section holding a plugin's own settings: [plugin:<id>]
_SECTION_PREFIX = "plugin:"

# Written into [plugin:<id>] once legacy values have been copied over, so a
# later boot never re-copies (and thereby overwrites a value the user has
# since changed via the new section) - see _migrate_legacy_values().
_MIGRATED_MARKER = "_migrated"
_MIGRATED_VALUE = "2"  # bumped alongside PLUGIN_API_VERSION if the migration shape changes


def _plugin_section(plugin_id: str) -> str:
    return f"{_SECTION_PREFIX}{plugin_id}"


class PluginConfig:
    """Resolves and persists one plugin's settings_fields() values.

    Constructed once per plugin instance (by the loader, alongside the
    BridgeContext) and handed to the plugin - a plugin never touches
    configparser or file paths directly."""

    def __init__(self, plugin_id: str, fields: list[dict], cfg_path: pathlib.Path,
                 overrides: dict | None = None):
        self.plugin_id = plugin_id
        self._fields = {f["key"]: f for f in (fields or [])}
        self._cfg_path = cfg_path
        self._overrides = dict(overrides or {})
        self._section = _plugin_section(plugin_id)
        self._values: dict = {}
        self.reload()

    # ── reading ──────────────────────────────────────────────────────────────

    def reload(self) -> None:
        """Re-reads config.ini (from disk, at self._cfg_path) and recomputes
        every field's current value. Called once at construction; a plugin
        itself never needs to call this again in the normal request flow -
        see refresh_from() below for the post-settings-POST case."""
        cfg = configparser.ConfigParser(interpolation=None)
        if self._cfg_path.is_file():
            cfg.read(self._cfg_path, encoding="utf-8")

        self._migrate_legacy_values(cfg)
        self.refresh_from(cfg)

    def refresh_from(self, cfg: configparser.ConfigParser) -> None:
        """Recomputes every field's current value from an already-in-memory
        ConfigParser instead of re-reading self._cfg_path from disk. Used
        right after a settings POST: bridge_endpoints.handle_api_settings_post
        builds one `cfg`, has every plugin apply() its changes onto it, then
        calls this with that same object - avoids a re-read racing the
        write, and (unlike reload()) stays correct even if the caller wrote
        to a different path than this instance's own self._cfg_path (e.g. a
        test sandboxing self._find_config_path() after construction)."""
        values = {}
        for key, field in self._fields.items():
            values[key] = self._resolve_field(cfg, key, field)
        self._values = values

    def _resolve_field(self, cfg: configparser.ConfigParser, key: str, field: dict):
        # 1. Per-printer override (already coerced by the caller - see
        #    kobrax_moonraker_bridge._plugin_overrides_for_printer()).
        if key in self._overrides:
            return _schema.coerce(field, self._overrides[key])

        option = field.get("option", key)

        if field["type"] == "mapping":
            return self._resolve_mapping_field(cfg, key, field, option)

        # 2. This plugin's own [plugin:<id>] section.
        if cfg.has_option(self._section, option):
            return _schema.coerce(field, cfg.get(self._section, option))

        # 3. Legacy section/option (bundled plugins only - e.g. [spoolman] server).
        legacy_section = field.get("legacy_section")
        legacy_option = field.get("legacy_option", option)
        if legacy_section and cfg.has_option(legacy_section, legacy_option):
            return _schema.coerce(field, cfg.get(legacy_section, legacy_option))

        # 4. Field default.
        return _schema.coerce(field, None, current=field.get("default"))

    def _resolve_mapping_field(self, cfg, key, field, option):
        """A mapping field is stored as one option per key (<option>_<mk> in
        the plugin's own section, e.g. "map_printing"; a legacy mapping
        section instead uses the bare mapping key as the option name, e.g.
        [kxgauge_mapping] printing=...) rather than one JSON-ish blob, so a
        hand-edited config.ini stays legible. Build the dict up from
        whichever source actually has entries - the new section's per-key
        options take priority over the legacy section's, which is why this
        reads live on every reload() instead of going through the one-time
        _migrate_legacy_values() copy the scalar fields use."""
        result = dict(field.get("default") or {})
        legacy_section = field.get("legacy_section")
        if legacy_section and cfg.has_section(legacy_section):
            for mk, mv in cfg.items(legacy_section):
                result[mk] = mv
        if cfg.has_section(self._section):
            prefix = f"{option}_"
            for opt_name, value in cfg.items(self._section):
                if opt_name.startswith(prefix):
                    result[opt_name[len(prefix):]] = value
        return _schema.coerce(field, result, current=result)

    def _migrate_legacy_values(self, cfg: configparser.ConfigParser) -> None:
        """One-time copy of legacy section values into [plugin:<id>], so the
        new section becomes the source of truth going forward without
        silently dropping values from an existing installation. Runs at most
        once per plugin - the _migrated marker prevents a later boot from
        re-copying stale legacy values over a since-changed new value."""
        if cfg.has_option(self._section, _MIGRATED_MARKER):
            return
        legacy_found = {}
        for key, field in self._fields.items():
            legacy_section = field.get("legacy_section")
            if not legacy_section:
                continue
            legacy_option = field.get("legacy_option", field.get("option", key))
            if cfg.has_option(legacy_section, legacy_option):
                legacy_found[field.get("option", key)] = cfg.get(legacy_section, legacy_option)
        if not cfg.has_section(self._section):
            cfg.add_section(self._section)
        for option, value in legacy_found.items():
            if not cfg.has_option(self._section, option):
                cfg.set(self._section, option, value)
        cfg.set(self._section, _MIGRATED_MARKER, _MIGRATED_VALUE)
        self._write(cfg)

    def get(self, key: str, default=None):
        return self._values.get(key, default)

    def __getattr__(self, key: str):
        # Only reached for attributes not found normally - self._values is
        # itself a regular instance attribute, so no infinite recursion.
        try:
            values = object.__getattribute__(self, "_values")
        except AttributeError:
            raise AttributeError(key)
        if key in values:
            return values[key]
        raise AttributeError(f"PluginConfig for {self.plugin_id!r} has no field {key!r}")

    def as_dict(self) -> dict:
        return dict(self._values)

    # ── writing ──────────────────────────────────────────────────────────────

    def apply(self, cfg: configparser.ConfigParser, incoming: dict) -> None:
        """Validates the given {key: raw_value} and writes it into this
        plugin's [plugin:<id>] section on the caller-supplied ConfigParser.
        Mirrors the old apply_schema() contract exactly: the caller owns
        opening/writing the file (one write for the whole /api/settings POST,
        not one per plugin), and a key absent from `incoming` leaves its
        option untouched rather than resetting it to a default. Keys not in
        this plugin's settings_fields() are ignored - a plugin can never be
        made to write an option it never declared."""
        if not cfg.has_section(self._section):
            cfg.add_section(self._section)
        current = self.as_dict()
        for key, raw in incoming.items():
            field = self._fields.get(key)
            if field is None:
                continue
            option = field.get("option", key)
            value = _schema.coerce(field, raw, current=current.get(key))
            if field["type"] == "mapping":
                for mk, mv in value.items():
                    cfg.set(self._section, f"{option}_{mk}" if option != key else mk, mv)
            else:
                cfg.set(self._section, option, str(value))

    def _write(self, cfg: configparser.ConfigParser) -> None:
        """Only used for the one-time legacy migration at boot (reload()) -
        every other write path (apply()) is written once by the caller
        after every plugin has applied its changes to the same cfg object."""
        self._cfg_path.parent.mkdir(parents=True, exist_ok=True)
        with open(self._cfg_path, "w", encoding="utf-8") as f:
            cfg.write(f)
