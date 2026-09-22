"""bridge_plugin_schema.py: declarative settings-field coercion/validation.

Covers the per-type coercion table (coerce()) that bridge_plugin_config.
PluginConfig uses to resolve/persist plugin settings, plus
validate_manifest_settings() used to advise (not block) a plugin with a
malformed schema. The old schema_to_payload()/apply_schema() functions this
file used to also cover were removed - PluginConfig.as_dict()/.apply()
replaced them; see tests/test_plugin_config.py for their coverage."""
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


def test_bool_field_recognizes_falsy_string_spellings():
    """Regression: config.ini values are always strings, so a stored "0"
    must not become truthy just because bool("0") is True in plain Python -
    PluginConfig reads this exact shape on every boot, not just from a
    JSON POST body where 0/false already arrive as real bools."""
    f = {"type": "bool", "default": 1}
    assert schema.coerce(f, "0") == 0
    assert schema.coerce(f, "false") == 0
    assert schema.coerce(f, "False") == 0
    assert schema.coerce(f, "no") == 0
    assert schema.coerce(f, "off") == 0
    assert schema.coerce(f, "1") == 1
    assert schema.coerce(f, "true") == 1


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

