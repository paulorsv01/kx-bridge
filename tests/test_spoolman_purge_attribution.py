"""Spoolman: purge material attribution during AMS toolchanges.

SpoolmanPlugin.attribute_tick() skips the supplies_usage delta while the
loaded slot is "loading" or "unloading", by default, to avoid charging the
wrong spool for purge material. With spoolman_purge_to_new_slot enabled, a
"loading" delta is credited to the newly-loading slot instead of discarded,
since that's when the new color is being fed in and purged - "unloading"
stays skipped, since that's the old spool retracting, not extruding."""
from bridge_plugin_api import BridgeContext


def _configure(bridge, slot_spools, loaded_slot, purge_to_new_slot=0):
    plugin = bridge._spoolman_plugin
    plugin.client = object()  # truthy stand-in; attribute_tick only checks it's set
    plugin.slot_spools = dict(slot_spools)
    plugin.slot_usage = {}
    plugin.last_usage = 0.0
    bridge._ams_loaded_slot = loaded_slot
    bridge._state["print_state"] = "printing"
    # attribute_tick() reads self.cfg.spoolman_purge_to_new_slot (PluginConfig),
    # not an args attribute - poke the already-resolved value map directly
    # rather than going through a config.ini roundtrip for a unit test that's
    # only exercising the attribution branch logic.
    plugin.cfg._values["spoolman_purge_to_new_slot"] = purge_to_new_slot
    return plugin


async def test_default_discards_usage_during_loading(client):
    _, bridge = client
    plugin = _configure(bridge, {0: 11, 1: 15}, loaded_slot=1, purge_to_new_slot=0)
    bridge._state["supplies_usage"] = 100

    plugin.attribute_tick(BridgeContext(bridge, "spoolman"), {1: "loading"})

    assert plugin.slot_usage == {}


async def test_default_discards_usage_during_unloading(client):
    _, bridge = client
    plugin = _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=0)
    bridge._state["supplies_usage"] = 100

    plugin.attribute_tick(BridgeContext(bridge, "spoolman"), {0: "unloading"})

    assert plugin.slot_usage == {}


async def test_enabled_credits_new_slot_during_loading(client):
    _, bridge = client
    plugin = _configure(bridge, {0: 11, 1: 15}, loaded_slot=1, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    plugin.attribute_tick(BridgeContext(bridge, "spoolman"), {1: "loading"})

    assert plugin.slot_usage == {1: 100.0}


async def test_enabled_still_discards_usage_during_unloading(client):
    _, bridge = client
    plugin = _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    plugin.attribute_tick(BridgeContext(bridge, "spoolman"), {0: "unloading"})

    assert plugin.slot_usage == {}


async def test_enabled_attributes_normally_outside_transitions(client):
    _, bridge = client
    plugin = _configure(bridge, {0: 11, 1: 15}, loaded_slot=0, purge_to_new_slot=1)
    bridge._state["supplies_usage"] = 100

    plugin.attribute_tick(BridgeContext(bridge, "spoolman"), {})

    assert plugin.slot_usage == {0: 100.0}
