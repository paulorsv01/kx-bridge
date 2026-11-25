"""
bridge_constants.py - shared constants for the bridge modules.

Extracted so the mixin modules can import these without a circular dependency
on the kobrax_moonraker_bridge facade. Re-exported from there for callers.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

# Maps the printer's own MQTT state strings to Klipper/Moonraker print states.
KOBRA_TO_KLIPPER_STATE = {
    "free":          "standby",
    "busy":          "printing",
    "printing":      "printing",
    "preheating":    "printing",
    "auto_leveling": "printing",
    "checking":      "printing",
    "updated":       "printing",
    "init":          "printing",
    # Firmware 2.0.x reports the individual print-preparation phases as their own
    # states (older firmware lumped them into "preheating"/"auto_leveling"). They
    # all occur while a print is running, so they map to "printing" - without
    # them the info/report path falls back to "standby" and the status flickers
    # mid-print, which also stops Spoolman usage attribution.
    "nozzle_heating":             "printing",
    "nozzle_cooling":             "printing",
    "nozzle_wiping":              "printing",
    "nozzle_purging":             "printing",
    "hotbed_heating":             "printing",
    "z_offset_calibrating":       "printing",
    "frequency_sweeping":         "printing",
    "extfilbox_filament_feeding": "printing",
    "hotbed_cooling_off":         "printing",
    "pausing":       "paused",
    "paused":        "paused",
    "resuming":      "printing",
    "resumed":       "printing",
    "stopping":      "printing",
    "stoped":        "standby",
    "finished":      "complete",
    "failed":        "error",
    "canceled":      "standby",
}

# Print-preparation phases that report their own "progress" value. Passing that
# through would make display_status.progress / virtual_sdcard.progress jump
# non-monotonically once real printing starts and the value resets (Issue #102),
# so progress updates are ignored while the printer is in one of these states.
PREPARATION_STATES = (
    "preheating", "auto_leveling", "checking", "updated", "init",
    # added for firmware 2.0.x (see KOBRA_TO_KLIPPER_STATE above)
    "nozzle_heating", "nozzle_cooling", "nozzle_wiping", "nozzle_purging",
    "hotbed_heating", "z_offset_calibrating", "frequency_sweeping",
    "extfilbox_filament_feeding", "hotbed_cooling_off",
)

MOONRAKER_VERSION = "v0.9.3-1"
KLIPPER_VERSION   = "v0.12.0-1"

# Default kobra_state -> KXGauge emotion mapping (used when [kxgauge_mapping]
# is absent or incomplete in config.ini).
DEFAULT_KXGAUGE_MAPPING = {
    "free":     "neutral",
    "printing": "happy",
    "paused":   "worried",
    "pause":    "worried",
    "finished": "glee",
    "error":    "scared",
    "offline":  "tired",
}

# Valid KXGauge emotion names (see kxgauge/API.md) - used to reject garbage
# values coming in through the settings save.
KXGAUGE_VALID_EMOTIONS = {
    "neutral", "happy", "angry", "tired", "surprised", "curious", "confused",
    "sleepy", "love", "dizzy", "crying", "focused", "glee", "sad", "worried",
    "annoyed", "skeptic", "frustrated", "unimpressed", "suspicious", "squint",
    "furious", "scared", "awe",
}
