"""
bridge_plugin_schema.py - declarative settings-field schema for plugins.

A ServicePlugin can declare its settings fields via settings_fields()
instead of hand-writing settings_schema()/apply_settings(). This module
provides the field-type catalogue, server-side coercion/validation, and the
generic settings_schema()/apply_settings() implementations that
bridge_plugins.ServicePlugin falls back to when a plugin doesn't override
them.

Field dict shape (see FIELD_TYPES for the type-specific keys each supports):
    {"key": "spoolman_server",      # flat /api/settings JSON key (unchanged
                                     # contract with the existing frontend)
     "option": "server",            # config.ini option name within `section`
     "section": "spoolman",         # config.ini section (defaults to the
                                     # plugin's config_sections()[0] if omitted)
     "type": "string" | "url" | "password" | "int" | "float" | "bool" | "enum" | "mapping",
     "label": "Server URL" | {"de": "...", "en": "..."},  # optional inline label
     "label_key": "spoolman_url",   # optional i18n key (core translation files)
     "default": ...,
     "min": ..., "max": ...,        # int/float
     "options": [...],              # enum: allowed values
     # mapping-specific:
     "keys": [...],                 # fixed left-hand-side keys
     "value_options": [...],        # allowed values for each row
     }

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

FIELD_TYPES = ("string", "url", "password", "int", "float", "bool", "enum", "mapping")


def validate_manifest_settings(fields: list[dict]) -> list[str]:
    """Returns a list of human-readable errors for a settings_fields() list.
    A plugin with schema errors still loads and keeps its lifecycle hooks -
    only its settings card is suppressed - so this is advisory, not fatal."""
    errors = []
    seen_keys = set()
    for i, f in enumerate(fields or []):
        prefix = f"field[{i}]"
        if not isinstance(f, dict):
            errors.append(f"{prefix}: must be an object")
            continue
        key = f.get("key")
        if not key or not isinstance(key, str):
            errors.append(f"{prefix}: missing/invalid 'key'")
        elif key in seen_keys:
            errors.append(f"{prefix}: duplicate key {key!r}")
        else:
            seen_keys.add(key)
        ftype = f.get("type")
        if ftype not in FIELD_TYPES:
            errors.append(f"{prefix} ({key}): invalid type {ftype!r} (must be one of {FIELD_TYPES})")
        if ftype == "enum" and not f.get("options"):
            errors.append(f"{prefix} ({key}): type 'enum' requires non-empty 'options'")
        if ftype == "mapping" and not f.get("keys"):
            errors.append(f"{prefix} ({key}): type 'mapping' requires non-empty 'keys'")
    return errors


def coerce(field: dict, raw, current=None):
    """Coerces/validates one incoming value per its field-type. Falls back to
    `current` (the value already on record) on invalid input rather than the
    field's static default - matches the hand-written plugins' existing
    behavior of keeping the prior value rather than silently resetting it."""
    ftype = field.get("type")
    fallback = current if current is not None else field.get("default")

    if ftype in ("string", "url", "password"):
        return str(raw).strip() if raw is not None else (fallback or "")

    if ftype == "int":
        try:
            v = int(raw)
        except (TypeError, ValueError):
            return fallback if fallback is not None else field.get("default", 0)
        lo, hi = field.get("min"), field.get("max")
        if lo is not None:
            v = max(lo, v)
        if hi is not None:
            v = min(hi, v)
        return v

    if ftype == "float":
        try:
            v = float(raw)
        except (TypeError, ValueError):
            return fallback if fallback is not None else field.get("default", 0.0)
        lo, hi = field.get("min"), field.get("max")
        if lo is not None:
            v = max(lo, v)
        if hi is not None:
            v = min(hi, v)
        return v

    if ftype == "bool":
        return int(bool(raw))

    if ftype == "enum":
        options = field.get("options") or []
        if raw in options:
            return raw
        return fallback if fallback in options else (options[0] if options else None)

    if ftype == "mapping":
        keys = field.get("keys") or []
        value_options = field.get("value_options")
        result = dict(current or field.get("default") or {})
        if isinstance(raw, dict):
            for k, v in raw.items():
                k = str(k).strip().lower()
                v = str(v).strip().lower()
                if k not in keys and keys:
                    continue
                if value_options and v not in value_options:
                    continue
                result[k] = v
        return result

    return raw


def schema_to_payload(plugin, args) -> dict:
    """Default settings_schema(): derive the flat /api/settings payload from
    the plugin's settings_fields(), reading current values off `args` by
    `key`. A plugin overrides settings_schema() instead when a field's
    current value isn't an args attribute (e.g. KXGauge's mapping, which
    lives on the plugin instance, not on args)."""
    payload = {}
    for f in plugin.settings_fields():
        key = f["key"]
        default = f.get("default")
        payload[key] = getattr(args, key, default)
    return payload


def apply_schema(plugin, data: dict, cfg) -> None:
    """Default apply_settings(): for each field present in the incoming POST
    body, coerce it and write it into its config.ini section/option. Mirrors
    the hand-written plugins' existing behavior of leaving an option
    untouched entirely when its key is absent from `data` (so a partial
    settings POST from an older/simpler client can't wipe an unrelated
    field back to a default)."""
    fields = plugin.settings_fields()
    default_section = (plugin.config_sections() or [None])[0]
    # Read current values via settings_schema() rather than plugin._args
    # directly: a plugin overriding settings_schema() (e.g. KXGauge's
    # mapping, which lives on the instance, not on args) still gets the
    # right fallback-on-invalid-input value this way.
    current_values = plugin.settings_schema()
    for f in fields:
        key = f["key"]
        if key not in data:
            continue
        section = f.get("section", default_section)
        option = f.get("option", key)
        value = coerce(f, data[key], current=current_values.get(key))
        if f["type"] == "mapping":
            for mk, mv in value.items():
                cfg.set(section, mk, mv)
        else:
            cfg.set(section, option, str(value))
