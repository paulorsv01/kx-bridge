"""Spoolman: purge material attribution during AMS toolchanges.

_spoolman_attribute_tick() skips the supplies_usage delta while the loaded
slot is "loading" or "unloading", by default, to avoid charging the wrong
spool for purge material. With spoolman_purge_to_new_slot enabled, a
"loading" delta is credited to the newly-loading slot instead of discarded,
since that's when the new color is being fed in and purged - "unloading"
stays skipped, since that's the old spool retracting, not extruding."""


def _configure(bridge, slot_spools, loaded_slot, purge_to_new_slot=0):
    bridge._spoolman = object()  # truthy stand-in; _attribute_tick only checks it's set
    bridge._spoolman_slot_spools = dict(slot_spools)
    bridge._spoolman_slot_usage = {}
    bridge._ams_loaded_slot = loaded_slot
    bridge._spoolman_last_usage = 0.0
    bridge._state["print_state"] = "printing"
    bridge._args.spoolman_purge_to_new_slot = purge_to_new_slot


async def test_default_discards_usage_during_loading(client):
    _, bridge = client
    _configure(bridge, {0: 11, 1: 15}, loaded_slot=1, purge_to_new_slot=0)
    bridge._state["supplies_usage"] = 100

    bridge._spoolman_attribute_tick({1: "loading"})

    assert bridge._spoolman_slot_usage == {}


async def test_default_discards_usage_during_unloading(client):
    _, bridge = client
    _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=0)
    bridge._state["supplies_usage"] = 100

    bridge._spoolman_attribute_tick({0: "unloading"})

    assert bridge._spoolman_slot_usage == {}


async def test_enabled_credits_new_slot_during_loading(client):
    _, bridge = client
    _configure(bridge, {0: 11, 1: 15}, loaded_slot=1, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    bridge._spoolman_attribute_tick({1: "loading"})

    assert bridge._spoolman_slot_usage == {1: 100.0}


async def test_enabled_still_discards_usage_during_unloading(client):
    _, bridge = client
    _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    bridge._spoolman_attribute_tick({0: "unloading"})

    assert bridge._spoolman_slot_usage == {}


async def test_enabled_attributes_normally_outside_transitions(client):
    _, bridge = client
    _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    bridge._spoolman_attribute_tick({})

    assert bridge._spoolman_slot_usage == {0: 100.0}
