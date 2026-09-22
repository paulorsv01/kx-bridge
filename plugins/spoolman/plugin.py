"""
bridge_spoolman.py - SpoolmanPlugin for KobraXBridge.

Filament-usage attribution + reporting to a Spoolman server, and the
/kx/spoolman/* endpoints. Owns its own state (client, slot maps, usage
counters) - constructed by KobraXBridge.__init__ and driven via the
ServicePlugin hooks (on_poll_tick, on_mqtt_event) from the poll loop /
MQTT callbacks.

────────────────────────────────────────────────────────────────────────────
Copyright (C) 2026 viewit (KX-Bridge contributors)

Licensed under GPLv3 — see LICENSE in the project root. See NOTICE.md.
"""

import asyncio
import logging
import threading
import time

from bridge_plugins import ServicePlugin
from spoolman_client import SpoolmanClient

log = logging.getLogger("bridge")


class SpoolmanPlugin(ServicePlugin):
    name = "spoolman"

    def __init__(self, cfg, printer_id: str = "1"):
        self.cfg = cfg
        self._printer_id = printer_id

        sm_url = (cfg.spoolman_server or "").strip()
        self.client: SpoolmanClient | None = (
            SpoolmanClient(sm_url, cfg.spoolman_sync_rate)
            if sm_url else None
        )

        try:
            import config_loader as _cl
            self.slot_spools: dict[int, int] = _cl.list_spool_map(printer_id)
        except Exception as _e:
            log.warning("Spoolman: failed to load slot map: %s", _e)
            self.slot_spools = {}  # {ams_slot_idx: spoolman_spool_id}

        self.slot_usage: dict[int, float] = {}      # per-slot accumulated mm this print
        self.slot_reported: dict[int, float] = {}   # per-slot mm already sent to Spoolman
        self.last_usage: float = 0.0                # supplies_usage at last attribution tick
        self.last_sync: float = 0.0

        self.reachable: bool = False
        self.last_health_check: float = 0.0

    def is_configured(self) -> bool:
        return bool(self.client)

    def health_check(self) -> bool:
        return self.reachable

    # ── lifecycle ────────────────────────────────────────────────────────────

    def on_boot(self, bridge) -> None:
        if not self.client:
            return
        def _check():
            ok = self.client.health_check()
            self.reachable = ok
            self.last_health_check = time.time()
            log.info(f"Spoolman: {'OK' if ok else 'unreachable'} at {self.client.server_url}")
        threading.Thread(target=_check, daemon=True, name="spoolman-health").start()

    def on_poll_tick(self, bridge, box_data, activity_map: dict) -> None:
        if not self.client:
            return
        # Mid-print sync
        if (self.client.sync_rate > 0 and self.slot_spools
                and bridge._state.get("print_state") == "printing"):
            now = time.time()
            if now - self.last_sync >= self.client.sync_rate:
                self.sync_midprint(bridge)
                self.last_sync = now
        # Attribution tick (activity_map is {} when there was no multiColorBox
        # data this poll cycle - no transitions to skip, attribute normally).
        self.attribute_tick(bridge, activity_map)
        # Recheck reachability periodically so the UI status dot reflects the
        # current state, not just the boot-time result.
        if time.time() - self.last_health_check >= 30.0:
            self.reachable = self.client.health_check()
            self.last_health_check = time.time()

    def on_mqtt_event(self, bridge, topic: str, payload: dict) -> None:
        if topic != "print/report":
            return
        kobra_state = payload.get("state", "")

        if kobra_state == "printing" and not bridge._current_job_id:
            self.slot_usage = {}
            self.slot_reported = {}
            self.last_usage = 0.0
            # Must be "now", not 0.0/epoch: sync_midprint() checks
            # time.time() - last_sync >= sync_rate in on_poll_tick, and runs
            # BEFORE attribute_tick() in the same call. With last_sync=0.0
            # that condition is true on the very first tick after print
            # start, before any per-slot usage has been attributed yet -
            # unreported() then falls back to splitting the printer's full
            # (possibly already nonzero/carried-over) supplies_usage equally
            # across every mapped spool, silently deducting filament from
            # spools not even used in this print.
            self.last_sync = time.time()

        if kobra_state in ("finished", "stoped", "canceled") and bridge._current_job_id:
            # Only while _current_job_id is still set (i.e. once per job end) -
            # bridge._on_print clears it right after, same as the old inline
            # call site guarded on `and self._current_job_id`.
            self.notify_end(bridge)

    # ── attribution ──────────────────────────────────────────────────────────

    def filament_mm(self, bridge) -> float:
        """Total filament_used_mm for the current print file from the GCode DB."""
        filename = bridge._state.get("filename", "")
        if not filename:
            return 0.0
        try:
            gf = bridge._store.get_file_by_name(filename)
            return float(gf.get("filament_used_mm") or 0.0) if gf else 0.0
        except Exception:
            return 0.0

    def attribute_tick(self, bridge, activity_map: dict) -> None:
        """Attribute the supplies_usage delta since last tick to the active slot.

        By default, skips attribution during loading/unloading transitions
        (tool changes + purges) to avoid charging the wrong spool for purge
        material. With spoolman_purge_to_new_slot enabled, usage during a
        "loading" transition is charged to the newly-loading slot instead of
        discarded, since purge material is pushed through while the new
        color is being fed in - "unloading" is still always skipped, as
        that's the old spool retracting, not extruding."""
        if not self.client or not self.slot_spools:
            return
        if bridge._state.get("print_state") != "printing":
            return
        current = bridge._state.get("supplies_usage", 0)
        delta = current - self.last_usage
        self.last_usage = current
        if delta <= 0:
            return
        loaded = bridge._ams_loaded_slot
        if loaded < 0:
            return
        activity = activity_map.get(loaded)
        if activity:
            purge_to_new = bool(self.cfg.spoolman_purge_to_new_slot)
            if not purge_to_new or activity != "loading":
                return
        self.slot_usage[loaded] = self.slot_usage.get(loaded, 0.0) + delta

    def unreported(self, bridge) -> dict[int, float]:
        """Return {slot_idx: mm} of usage not yet reported to Spoolman.

        Falls back to crediting the single mapped slot with the full
        supplies_usage when per-slot attribution data is absent (single-
        extruder setup with no AMS - there's only ever one spool it could be).
        With more than one mapped slot, splitting unattributed usage equally
        across all of them would silently deduct filament from spools not
        even used in the current print - safer to report nothing for those
        slots and wait for real attribution data than to guess wrong."""
        total_used = bridge._state.get("supplies_usage", 0)
        if self.slot_usage:
            return {
                slot: self.slot_usage.get(slot, 0.0) - self.slot_reported.get(slot, 0.0)
                for slot in self.slot_spools
            }
        if len(self.slot_spools) == 1:
            slot = next(iter(self.slot_spools))
            already = self.slot_reported.get(slot, 0.0)
            return {slot: total_used - already}
        return {}

    def report(self, unreported: dict[int, float], min_mm: float = 0.1) -> None:
        """Fire-and-forget report of unreported mm to each mapped spool."""
        client = self.client
        for slot_idx, mm in unreported.items():
            if mm < min_mm:
                continue
            spool_id = self.slot_spools.get(slot_idx)
            if not spool_id:
                continue
            self.slot_reported[slot_idx] = self.slot_reported.get(slot_idx, 0.0) + mm
            def _send(sid=spool_id, length=mm):
                try:
                    client.use_filament(sid, length)
                    log.info(f"Spoolman: {length:.1f} mm → spool {sid}")
                except Exception as e:
                    log.warning(f"Spoolman: report failed (spool {sid}): {e}")
            threading.Thread(target=_send, daemon=True, name="spoolman-report").start()

    def notify_end(self, bridge):
        """Report remaining filament on print end."""
        if not self.client or not self.slot_spools:
            return
        self.report(self.unreported(bridge))

    def sync_midprint(self, bridge):
        """Report incremental filament usage during a print (sync_rate interval)."""
        if not self.client or not self.slot_spools:
            return
        self.report(self.unreported(bridge), min_mm=10.0)

    # ── settings integration ─────────────────────────────────────────────────

    @classmethod
    def settings_fields(cls) -> list[dict]:
        # legacy_section/legacy_option let PluginConfig keep reading an
        # existing installation's [spoolman] section (and, through it,
        # SPOOLMAN_SERVER/etc. env/CLI values already migrated there by
        # config_loader) until the one-time migration copies it into
        # [plugin:spoolman] - see bridge_plugin_config.py.
        return [
            {"key": "spoolman_server", "option": "server", "type": "url",
             "legacy_section": "spoolman", "legacy_option": "server",
             "label_key": "lbl_spoolman_url", "default": ""},
            {"key": "spoolman_sync_rate", "option": "sync_rate", "type": "int",
             "legacy_section": "spoolman", "legacy_option": "sync_rate",
             "label_key": "lbl_spoolman_sync_rate", "default": 30, "min": 0, "max": 3600},
            {"key": "spoolman_purge_to_new_slot", "option": "purge_to_new_slot", "type": "bool",
             "legacy_section": "spoolman", "legacy_option": "purge_to_new_slot",
             "label_key": "settings_spoolman_purge_to_new_slot", "default": 0},
        ]

    def settings_widgets(self) -> list[dict]:
        # All UI lives in plugins/spoolman/widgets/ now, dispatched by the
        # generic KX runtime slot system instead of a bridge-known widget
        # type. "runtime" carries no template - it only registers the
        # shared state/timer/lifecycle-event code the other four read.
        return [
            {"type": "custom", "id": "runtime"},
            {"type": "custom", "id": "settings_slots"},
            {"type": "custom", "id": "ams_slot"},
            {"type": "custom", "id": "print_dialog"},
            {"type": "custom", "id": "header_status"},
        ]

    # ── routes ───────────────────────────────────────────────────────────────

    def register_routes(self, router, bridge) -> None:
        router.add_get("/kx/spoolman/status", lambda req: self.handle_status(bridge, req))
        router.add_get("/kx/spoolman/spools", lambda req: self.handle_spools(bridge, req))
        router.add_post("/kx/spoolman/active-spool", lambda req: self.handle_set_active(bridge, req))
        router.add_post("/kx/spoolman/test-connection", lambda req: self.handle_test_connection(bridge, req))

    async def handle_status(self, bridge, request):
        """GET /kx/spoolman/status"""
        return bridge._json_cors({
            "configured":   bool(self.client),
            "reachable":    self.reachable if self.client else False,
            "server":       self.client.server_url if self.client else "",
            "sync_rate":    self.client.sync_rate if self.client else 0,
            "slot_spools":  {str(k): v for k, v in self.slot_spools.items()},
        })

    async def handle_spools(self, bridge, request):
        """GET /kx/spoolman/spools — proxied from Spoolman."""
        if not self.client:
            return bridge._json_cors({"error": "Spoolman not configured"}, status=503)
        try:
            spools = await asyncio.get_event_loop().run_in_executor(
                None, self.client.list_spools
            )
            return bridge._json_cors({"spools": spools})
        except Exception as e:
            log.warning(f"Spoolman: list_spools failed: {e}")
            return bridge._json_cors({"error": str(e)}, status=502)

    async def handle_test_connection(self, bridge, request):
        """POST /kx/spoolman/test-connection — {"server": "http://host:port"}

        Ad-hoc health check against a URL from the (unsaved) settings form,
        not the currently configured self.client - so the "Test connection"
        button works before the user hits "Save & Restart"."""
        try:
            body = await request.json()
        except Exception:
            body = {}
        server_url = (body.get("server") or "").strip()
        if not server_url:
            return bridge._json_cors({"ok": False, "error": "empty_url"}, status=400)
        client = SpoolmanClient(server_url)
        try:
            ok = await asyncio.get_event_loop().run_in_executor(None, client.health_check)
        except Exception as e:
            log.warning(f"Spoolman: test-connection failed for {server_url}: {e}")
            return bridge._json_cors({"ok": False, "error": str(e)})
        return bridge._json_cors({"ok": ok})

    async def handle_set_active(self, bridge, request):
        """POST /kx/spoolman/active-spool
        Body: {"slot_map": {"0": 42, "2": 17}}  — AMS slot index → Spoolman spool ID."""
        try:
            data = await request.json()
        except Exception:
            return bridge._json_cors({"error": "invalid JSON"}, status=400)
        slot_map = data.get("slot_map") or data.get("slot_spools") or {}
        self.slot_spools = {
            int(k): int(v) for k, v in slot_map.items()
            if str(v).isdigit() and int(v) > 0
        }
        # Persist per printer (own [spoolman_<id>] section) so the
        # assignment survives bridge restarts and two AMS units don't overwrite each other.
        try:
            import config_loader as _cl
            _cl.save_spool_map(self.slot_spools, self._printer_id)
        except Exception as _e:
            log.warning("Spoolman: failed to save slot map: %s", _e)
        self.slot_usage = {}
        self.slot_reported = {}
        self.last_usage = 0.0
        return bridge._json_cors({"slot_spools": {str(k): v for k, v in self.slot_spools.items()}})
