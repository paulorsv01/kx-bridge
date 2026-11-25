"""
Tests for bridge_plugin_config.PluginConfig - the settings storage every
plugin (bundled or third-party) reads through, independent of argparse.
"""
import configparser
import pathlib

import pytest

from bridge_plugin_config import PluginConfig


FIELDS = [
    {"key": "foo_url", "option": "url", "type": "url", "default": ""},
    {"key": "foo_rate", "option": "rate", "type": "int", "default": 30, "min": 0, "max": 3600},
    {"key": "foo_enabled", "option": "enabled", "type": "bool", "default": 0},
]

LEGACY_FIELDS = [
    {"key": "spoolman_server", "option": "server", "type": "url",
     "legacy_section": "spoolman", "legacy_option": "server", "default": ""},
    {"key": "spoolman_sync_rate", "option": "sync_rate", "type": "int",
     "legacy_section": "spoolman", "legacy_option": "sync_rate", "default": 30, "min": 0, "max": 3600},
]


def write_ini(path: pathlib.Path, text: str):
    path.write_text(text, encoding="utf-8")


def test_third_party_plugin_gets_defaults_without_any_core_wiring(tmp_path):
    """A plugin the core has never heard of still gets working settings -
    that is the entire point of this module."""
    cfg_path = tmp_path / "config.ini"
    pc = PluginConfig("testplug", FIELDS, cfg_path)
    assert pc.foo_url == ""
    assert pc.foo_rate == 30
    assert pc.foo_enabled == 0
    assert pc.get("foo_rate") == 30
    assert pc.get("missing_key", "fallback") == "fallback"


def test_set_and_persist_roundtrip(tmp_path):
    cfg_path = tmp_path / "config.ini"
    pc = PluginConfig("testplug", FIELDS, cfg_path)

    cfg = configparser.ConfigParser(interpolation=None)
    pc.apply(cfg, {"foo_url": "http://example:1234", "foo_rate": "99"})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)
    pc.reload()

    assert pc.foo_url == "http://example:1234"
    assert pc.foo_rate == 99
    assert pc.foo_enabled == 0  # untouched key keeps its previous/default value

    # Independent PluginConfig instance sees the persisted value too.
    pc2 = PluginConfig("testplug", FIELDS, cfg_path)
    assert pc2.foo_url == "http://example:1234"
    assert pc2.foo_rate == 99


def test_apply_ignores_unknown_keys(tmp_path):
    cfg_path = tmp_path / "config.ini"
    pc = PluginConfig("testplug", FIELDS, cfg_path)
    cfg = configparser.ConfigParser(interpolation=None)
    pc.apply(cfg, {"totally_unknown_key": "value", "foo_rate": "5"})
    assert not cfg.has_option("plugin:testplug", "totally_unknown_key")
    assert cfg.get("plugin:testplug", "rate") == "5"


def test_apply_leaves_absent_keys_untouched(tmp_path):
    """Matches the old apply_schema() contract: a partial POST body must not
    reset fields it doesn't mention back to their defaults."""
    cfg_path = tmp_path / "config.ini"
    pc = PluginConfig("testplug", FIELDS, cfg_path)
    cfg = configparser.ConfigParser(interpolation=None)
    pc.apply(cfg, {"foo_rate": "77"})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)
    pc.reload()
    assert pc.foo_rate == 77

    cfg2 = configparser.ConfigParser(interpolation=None)
    cfg2.read(cfg_path, encoding="utf-8")
    pc.apply(cfg2, {"foo_url": "http://other"})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg2.write(f)
    pc.reload()
    assert pc.foo_rate == 77  # untouched by the second, unrelated apply()
    assert pc.foo_url == "http://other"


def test_legacy_section_value_is_read_before_default(tmp_path):
    """An existing installation with [spoolman] server=... must keep working
    even though nothing has ever written [plugin:spoolman]."""
    cfg_path = tmp_path / "config.ini"
    write_ini(cfg_path, "[spoolman]\nserver = http://legacy:7912\nsync_rate = 15\n")
    pc = PluginConfig("spoolman", LEGACY_FIELDS, cfg_path)
    assert pc.spoolman_server == "http://legacy:7912"
    assert pc.spoolman_sync_rate == 15


def test_legacy_migration_runs_once_and_does_not_clobber_new_value(tmp_path):
    """The core bug this guards against: if migration re-ran on every boot,
    a user-changed value in [plugin:<id>] would keep getting overwritten by
    the stale legacy value forever."""
    cfg_path = tmp_path / "config.ini"
    write_ini(cfg_path, "[spoolman]\nserver = http://legacy:7912\nsync_rate = 15\n")

    pc = PluginConfig("spoolman", LEGACY_FIELDS, cfg_path)
    assert pc.spoolman_server == "http://legacy:7912"

    # Migration should have copied the legacy value into [plugin:spoolman]
    # and marked itself done.
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read(cfg_path, encoding="utf-8")
    assert cfg.has_option("plugin:spoolman", "_migrated")
    assert cfg.get("plugin:spoolman", "server") == "http://legacy:7912"

    # User changes the value through the new section.
    cfg.set("plugin:spoolman", "server", "http://new:7912")
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)

    # A fresh PluginConfig (simulating a bridge restart) must NOT re-migrate
    # and clobber the user's new value with the still-present legacy one.
    pc2 = PluginConfig("spoolman", LEGACY_FIELDS, cfg_path)
    assert pc2.spoolman_server == "http://new:7912"


def test_per_printer_override_wins_over_everything(tmp_path):
    cfg_path = tmp_path / "config.ini"
    write_ini(cfg_path, "[plugin:testplug]\nurl = http://saved\n")
    pc = PluginConfig("testplug", FIELDS, cfg_path, overrides={"foo_url": "http://override"})
    assert pc.foo_url == "http://override"


def test_mapping_field_roundtrip(tmp_path):
    cfg_path = tmp_path / "config.ini"
    fields = [{"key": "state_map", "option": "map", "type": "mapping",
               "keys": ["printing", "paused"], "value_options": ["happy", "sad"],
               "default": {"printing": "happy", "paused": "sad"}}]
    pc = PluginConfig("testplug", fields, cfg_path)
    assert pc.state_map == {"printing": "happy", "paused": "sad"}

    cfg = configparser.ConfigParser(interpolation=None)
    pc.apply(cfg, {"state_map": {"printing": "sad"}})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)
    pc.reload()
    assert pc.state_map["printing"] == "sad"
    assert pc.state_map["paused"] == "sad"  # unchanged key from default carried over


def test_mapping_field_reads_legacy_section_like_kxgauge(tmp_path):
    """Matches KXGauge's real shape: [kxgauge_mapping] has one option per
    state, not a "<option>_<state>" prefix - the legacy path must read that
    directly, and a same-named option in the new section must win."""
    cfg_path = tmp_path / "config.ini"
    write_ini(cfg_path, "[kxgauge_mapping]\nprinting = excited\npaused = tired\n")
    fields = [{"key": "kxgauge_mapping", "option": "map", "type": "mapping",
               "legacy_section": "kxgauge_mapping",
               "keys": ["printing", "paused"], "value_options": ["excited", "tired", "happy"],
               "default": {"printing": "happy", "paused": "happy"}}]
    pc = PluginConfig("kxgauge", fields, cfg_path)
    assert pc.kxgauge_mapping == {"printing": "excited", "paused": "tired"}

    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read(cfg_path, encoding="utf-8")
    pc.apply(cfg, {"kxgauge_mapping": {"printing": "happy"}})
    with open(cfg_path, "w", encoding="utf-8") as f:
        cfg.write(f)
    pc.reload()
    assert pc.kxgauge_mapping["printing"] == "happy"   # new section wins
    assert pc.kxgauge_mapping["paused"] == "tired"      # legacy value still visible


def test_getattr_raises_for_truly_unknown_field(tmp_path):
    cfg_path = tmp_path / "config.ini"
    pc = PluginConfig("testplug", FIELDS, cfg_path)
    with pytest.raises(AttributeError):
        pc.does_not_exist
