"""bridge_plugin_schema.py: declarative settings-field coercion/validation.

Covers the per-type coercion table used by ServicePlugin's default
settings_schema()/apply_settings(), plus validate_manifest_settings() used
to advise (not block) a plugin with a malformed schema.
"""
import configparser

import bridge_plugin_schema as schema


def test_string_field_strips_whitespace():
    f = {"type": "string", "default": ""}
    assert schema.coerce(f, "  hello  ") == "hello"


def test_string_field_falls_back_on_none():
    f = {"type": "string", "default": "fallback"}
    assert schema.coerce(f, None) == "fallback"


def test_int_field_clamps_to_min_max():
    f = {"type": "int", "min": 0, "max": 100, "default": 30}
    assert schema.coerce(f, 500) == 100
    assert schema.coerce(f, -5) == 0
    assert schema.coerce(f, 42) == 42


def test_int_field_falls_back_on_invalid_input():
    f = {"type": "int", "min": 0, "max": 100, "default": 30}
    assert schema.coerce(f, "not a number") == 30
    assert schema.coerce(f, "not a number", current=77) == 77


def test_float_field_clamps():
    f = {"type": "float", "min": 0, "max": 400, "default": 250.0}
    assert schema.coerce(f, 999.0) == 400
    assert schema.coerce(f, -1.0) == 0


def test_bool_field_coerces_truthy_values():
    f = {"type": "bool", "default": 0}
    assert schema.coerce(f, True) == 1
    assert schema.coerce(f, 1) == 1
    assert schema.coerce(f, "yes") == 1  # non-empty string is truthy
    assert schema.coerce(f, 0) == 0
    assert schema.coerce(f, "") == 0
    assert schema.coerce(f, None) == 0


def test_enum_field_accepts_valid_option():
    f = {"type": "enum", "options": ["happy", "neutral", "scared"], "default": "neutral"}
    assert schema.coerce(f, "happy") == "happy"


def test_enum_field_rejects_invalid_and_falls_back():
    f = {"type": "enum", "options": ["happy", "neutral", "scared"], "default": "neutral"}
    assert schema.coerce(f, "not_a_real_emotion") == "neutral"
    assert schema.coerce(f, "not_a_real_emotion", current="scared") == "scared"


def test_mapping_field_drops_invalid_values_keeps_prior():
    f = {"type": "mapping", "keys": ["printing", "error"], "value_options": ["happy", "furious"]}
    current = {"printing": "happy", "error": "furious"}
    raw = {"printing": "not_a_real_emotion", "error": "furious"}

    result = schema.coerce(f, raw, current=current)

    assert result["printing"] == "happy"  # invalid -> kept prior value
    assert result["error"] == "furious"   # valid -> updated


def test_mapping_field_ignores_unknown_keys():
    f = {"type": "mapping", "keys": ["printing"], "value_options": ["happy"]}
    raw = {"printing": "happy", "unknown_state": "happy"}

    result = schema.coerce(f, raw, current={})

    assert "unknown_state" not in result
    assert result["printing"] == "happy"


def test_validate_manifest_settings_accepts_valid_fields():
    fields = [
        {"key": "a", "type": "string"},
        {"key": "b", "type": "enum", "options": ["x", "y"]},
    ]
    assert schema.validate_manifest_settings(fields) == []


def test_validate_manifest_settings_flags_missing_key():
    fields = [{"type": "string"}]
    errors = schema.validate_manifest_settings(fields)
    assert any("key" in e for e in errors)


def test_validate_manifest_settings_flags_duplicate_key():
    fields = [{"key": "a", "type": "string"}, {"key": "a", "type": "int"}]
    errors = schema.validate_manifest_settings(fields)
    assert any("duplicate" in e for e in errors)


def test_validate_manifest_settings_flags_invalid_type():
    fields = [{"key": "a", "type": "not_a_real_type"}]
    errors = schema.validate_manifest_settings(fields)
    assert any("invalid type" in e for e in errors)


def test_validate_manifest_settings_flags_enum_without_options():
    fields = [{"key": "a", "type": "enum"}]
    errors = schema.validate_manifest_settings(fields)
    assert any("enum" in e for e in errors)


def test_validate_manifest_settings_flags_mapping_without_keys():
    fields = [{"key": "a", "type": "mapping"}]
    errors = schema.validate_manifest_settings(fields)
    assert any("mapping" in e for e in errors)


# ── schema_to_payload / apply_schema against a minimal fake plugin ─────────

class _FakePlugin:
    def __init__(self, fields, args, sections=None):
        self._fields = fields
        self._args = args
        self._sections = sections or []

    def settings_fields(self):
        return self._fields

    def config_sections(self):
        return self._sections

    def settings_schema(self):
        return schema.schema_to_payload(self, self._args)


class _Args:
    def __init__(self, **kw):
        for k, v in kw.items():
            setattr(self, k, v)


def test_schema_to_payload_reads_values_off_args():
    fields = [
        {"key": "foo_url", "type": "string", "default": ""},
        {"key": "foo_rate", "type": "int", "default": 30},
    ]
    args = _Args(foo_url="http://x", foo_rate=60)
    plugin = _FakePlugin(fields, args)

    payload = schema.schema_to_payload(plugin, args)

    assert payload == {"foo_url": "http://x", "foo_rate": 60}


def test_schema_to_payload_uses_default_when_arg_missing():
    fields = [{"key": "foo_url", "type": "string", "default": "fallback"}]
    args = _Args()
    plugin = _FakePlugin(fields, args)

    payload = schema.schema_to_payload(plugin, args)

    assert payload == {"foo_url": "fallback"}


def test_apply_schema_writes_present_keys_only():
    fields = [
        {"key": "foo_url", "option": "url", "type": "string", "default": ""},
        {"key": "foo_rate", "option": "rate", "type": "int", "default": 30},
    ]
    args = _Args(foo_url="", foo_rate=30)
    plugin = _FakePlugin(fields, args, sections=["foo"])
    cfg = configparser.ConfigParser()
    cfg.add_section("foo")

    schema.apply_schema(plugin, {"foo_url": "http://new"}, cfg)

    assert cfg.get("foo", "url") == "http://new"
    assert not cfg.has_option("foo", "rate")  # absent from data -> untouched


def test_apply_schema_uses_explicit_section_over_default():
    fields = [{"key": "foo_x", "option": "x", "type": "string", "default": "", "section": "other"}]
    args = _Args(foo_x="")
    plugin = _FakePlugin(fields, args, sections=["foo"])
    cfg = configparser.ConfigParser()
    cfg.add_section("foo")
    cfg.add_section("other")

    schema.apply_schema(plugin, {"foo_x": "value"}, cfg)

    assert cfg.get("other", "x") == "value"
