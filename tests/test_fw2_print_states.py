"""
Firmware 2.0.x reports each print-preparation phase as its own state instead of
lumping them into "preheating"/"auto_leveling". Without them in the mapping the
info/report path fell back to "standby", so print_state flickered between
"printing" and "standby" mid-print - which also stopped Spoolman usage
attribution (it only counts while print_state == "printing").

All states below were observed live on firmware 2.0.2.2.
"""
import pytest

from bridge_constants import KOBRA_TO_KLIPPER_STATE, PREPARATION_STATES

FW2_PREPARATION_STATES = [
    "nozzle_heating",
    "nozzle_cooling",
    "nozzle_wiping",
    "nozzle_purging",
    "hotbed_heating",
    "hotbed_cooling_off",
    "z_offset_calibrating",
    "frequency_sweeping",
    "extfilbox_filament_feeding",
]


@pytest.mark.parametrize("state", FW2_PREPARATION_STATES)
def test_fw2_state_maps_to_printing(state):
    """A preparation phase happens mid-print, so it must not read as standby."""
    assert KOBRA_TO_KLIPPER_STATE.get(state) == "printing"


@pytest.mark.parametrize("state", FW2_PREPARATION_STATES)
def test_fw2_state_suppresses_progress(state):
    """These phases report their own progress; passing it through would make
    progress jump non-monotonically once real printing starts (Issue #102)."""
    assert state in PREPARATION_STATES


def test_legacy_preparation_states_still_suppressed():
    """The pre-2.0 states must keep working."""
    for state in ("preheating", "auto_leveling", "checking", "updated", "init"):
        assert state in PREPARATION_STATES
        assert KOBRA_TO_KLIPPER_STATE[state] == "printing"


def test_terminal_states_unchanged():
    """Guard against over-eager mapping: end states must not become "printing"."""
    assert KOBRA_TO_KLIPPER_STATE["finished"] == "complete"
    assert KOBRA_TO_KLIPPER_STATE["stoped"] == "standby"
    assert KOBRA_TO_KLIPPER_STATE["canceled"] == "standby"
    assert KOBRA_TO_KLIPPER_STATE["free"] == "standby"
    assert KOBRA_TO_KLIPPER_STATE["failed"] == "error"
    assert KOBRA_TO_KLIPPER_STATE["paused"] == "paused"
    for state in ("finished", "stoped", "canceled", "free", "paused"):
        assert state not in PREPARATION_STATES
