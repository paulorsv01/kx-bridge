"""lane_data in the format OrcaSlicer 2.5 actually parses (Happy-Hare
`push_lane_data`): one key per lane, each value a FLAT object carrying a
string field `lane`. The former BBL-AMS structure (`ams[].tray[]`) was
discarded by Orca ("No lanes found") and only the `mmu` fallback worked.

`filament_id` is only sent in stock-OrcaSlicer mode and only for system
presets: OrcaSlicer takes it unconditionally as preset id and then skips the
KX name matcher, so a stale or user-only id is worse than none.
"""
import argparse
import tempfile
from unittest.mock import MagicMock

import config_loader
from kobrax_moonraker_bridge import KobraXBridge

PROFILES = [
    {"id": "OFDSrzZ8", "name": "Generic PLA",  "vendor": "Generic", "type": "PLA",  "color": ""},
    {"id": "OFYPdQJh", "name": "Generic PETG", "vendor": "Generic", "type": "PETG", "color": ""},
    {"id": "OF2GCW1l", "name": "SUNLU PETG",   "vendor": "SUNLU",   "type": "PETG", "color": ""},
    {"id": "PC2F341D", "name": "My PETG",      "vendor": "Custom",  "type": "PETG", "color": "", "is_user": True},
]


def _bridge(slots, profiles=None, stock_compat=False):
    c = MagicMock(); c.callbacks = {}; c.connected = False
    args = argparse.Namespace(
        printer_ip="", mqtt_port=9883, username="", password="",
        mode_id="20030", device_id="", host="127.0.0.1", port=7125,
        data_dir=tempfile.mkdtemp(prefix="kxlane-"),
    )
    b = KobraXBridge(c, args=args)
    b._orca_filaments_cache = PROFILES
    b._filament_profiles = profiles or {}
    b._stock_orca_compat = stock_compat
    b._ams_slots = slots
    return b


SLOTS = [
    {"global_index": 0, "status": 5, "type": "PETG", "color": [255, 127, 50]},
    {"global_index": 1, "status": 4, "type": "",     "color": [0, 0, 0]},
    {"global_index": 2, "status": 5, "type": "PLA",  "color": [239, 240, 241]},
]


def test_every_lane_is_a_flat_object_with_string_lane_field():
    lanes = _bridge(SLOTS)._build_lane_data()
    assert list(lanes) == ["lane0", "lane1", "lane2"]
    for idx, (key, lane) in enumerate(lanes.items()):
        assert isinstance(lane, dict)
        assert lane["lane"] == str(idx)
        # nothing nested - Orca skips non-object values, nested ones are useless
        assert not any(isinstance(v, (dict, list)) for v in lane.values())


def test_occupied_lane_fields():
    lane = _bridge(SLOTS)._build_lane_data()["lane0"]
    assert lane["material"] == "PETG"
    assert lane["color"] == "FF7F32"
    assert lane["name"] == "Generic PETG"
    assert lane["vendor_name"] == "Generic"
    assert lane["nozzle_temp"] == 230
    assert lane["bed_temp"] == 70


def test_empty_slot_keeps_position_with_null_fields():
    lane = _bridge(SLOTS)._build_lane_data()["lane1"]
    assert lane["lane"] == "1"
    assert lane["material"] is None and lane["name"] is None and lane["color"] is None


def test_no_filament_id_by_default():
    b = _bridge(SLOTS, profiles={0: {"vendor": "SUNLU", "name": "SUNLU PETG", "id": "OGFSNL08"}})
    lanes = b._build_lane_data()
    assert lanes["lane0"]["name"] == "SUNLU PETG"
    assert lanes["lane0"]["vendor_name"] == "SUNLU"
    assert all("filament_id" not in lane for lane in lanes.values())


def test_stock_compat_sends_current_system_id_not_stored_one():
    # The id stored in config.ini (pre-2.5 "OGFSNL08") must not be sent; the
    # id is looked up live from the bundled Orca 2.5 library.
    b = _bridge(SLOTS, profiles={0: {"vendor": "SUNLU", "name": "SUNLU PETG", "id": "OGFSNL08"}},
                stock_compat=True)
    lanes = b._build_lane_data()
    assert lanes["lane0"]["filament_id"] == "OF2GCW1l"
    assert lanes["lane2"]["filament_id"] == "OFDSrzZ8"   # Generic PLA default
    assert "filament_id" not in lanes["lane1"]            # empty slot


def test_stock_compat_never_sends_user_profile_id():
    b = _bridge(SLOTS, profiles={0: {"vendor": "Custom", "name": "My PETG"}}, stock_compat=True)
    lane = b._build_lane_data()["lane0"]
    assert lane["name"] == "My PETG"
    assert "filament_id" not in lane


def test_lane_and_gate_index_use_global_index_order():
    # Slots arriving out of order (and the profile keyed by global_index)
    # must land on the same lane/gate in both Orca paths.
    slots = [
        {"global_index": 1, "status": 5, "type": "PLA",  "color": [1, 2, 3]},
        {"global_index": 0, "status": 5, "type": "PETG", "color": [4, 5, 6]},
    ]
    b = _bridge(slots, profiles={0: {"vendor": "SUNLU", "name": "SUNLU PETG"}})
    lanes = b._build_lane_data()
    mmu = b._build_mmu_object()
    assert lanes["lane0"]["name"] == "SUNLU PETG" == mmu["gate_filament_name"][0]
    assert lanes["lane1"]["name"] == "Generic PLA" == mmu["gate_filament_name"][1]


def test_mmu_object_reports_gate_vendor():
    b = _bridge(SLOTS, profiles={0: {"vendor": "SUNLU", "name": "SUNLU PETG"}})
    mmu = b._build_mmu_object()
    assert mmu["gate_vendor"] == ["SUNLU", "", "Generic"]
    assert len(mmu["gate_vendor"]) == mmu["num_gates"] == len(mmu["gate_filament_name"])


def test_mmu_active_filament_mirrors_loaded_gate():
    b = _bridge(SLOTS, profiles={0: {"vendor": "SUNLU", "name": "SUNLU PETG"}})
    b._ams_loaded_slot = 0
    mmu = b._build_mmu_object()
    assert mmu["gate"] == 0
    af = mmu["active_filament"]
    assert af["filament_name"] == mmu["gate_filament_name"][0] == "SUNLU PETG"
    assert af["vendor"] == "SUNLU"
    assert af["material"] == "PETG"
    assert af["color"] == "FF7F32"


def test_mmu_active_filament_empty_when_nothing_loaded():
    # Orca falls back to `material` as the preset NAME when filament_name is
    # empty - an empty object is the only safe answer without a loaded gate.
    b = _bridge(SLOTS)
    b._ams_loaded_slot = -1
    assert b._build_mmu_object()["active_filament"] == {}
    b._ams_loaded_slot = 1          # loaded slot is an empty gate
    assert b._build_mmu_object()["active_filament"] == {}


def test_stock_orca_compat_flag_roundtrip_survives_slot_save(tmp_path, monkeypatch):
    cfg = tmp_path / "config.ini"
    cfg.write_text("[filament_profiles]\nstock_orca_compat = true\nslot_0_vendor = SUNLU\n"
                   "slot_0_name = SUNLU PETG\n", encoding="utf-8")
    monkeypatch.setattr(config_loader, "_find_config_file", lambda: cfg)
    assert config_loader.get_stock_orca_compat() is True
    config_loader.save_filament_profiles({1: {"vendor": "Generic", "name": "Generic PLA"}})
    assert config_loader.get_stock_orca_compat() is True
    assert config_loader.list_filament_profiles() == {1: {"vendor": "Generic", "name": "Generic PLA"}}


def test_stock_orca_compat_defaults_to_false(tmp_path, monkeypatch):
    cfg = tmp_path / "config.ini"
    cfg.write_text("[filament_profiles]\nstock_orca_compat = nonsense\n", encoding="utf-8")
    monkeypatch.setattr(config_loader, "_find_config_file", lambda: cfg)
    assert config_loader.get_stock_orca_compat() is False
    monkeypatch.setattr(config_loader, "_find_config_file", lambda: None)
    assert config_loader.get_stock_orca_compat() is False
