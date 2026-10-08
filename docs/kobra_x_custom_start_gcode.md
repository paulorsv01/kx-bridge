# Kobra X — eigener Start-G-Code (Entwurf)

Alle verwendeten Befehle wurden im Firmware-Binary `avata_main` verifiziert.
**Nicht verwendet** (existieren in der Firmware NICHT, stehen aber im kursierenden
Reddit-Startcode): `BED_MESH_CLEAR`, `BED_MESH_PROFILE`, `OPEN_STEALTHCHOP`, `G28 W`,
`LEVIQ2_AUTO_ZOFFSET`, `LEVIQ3_AUTO_ZOFFSET`.

---

## Variante A — "G9111 nachgebaut" (empfohlen zum Einstieg)

Bildet exakt nach, was `G9111` laut Decompilat tut — nur explizit, damit einzelne
Schritte weggelassen/umsortiert werden können. Kein Filament-Handling (das macht die
Firmware beim ersten `T[n]` ohnehin selbst).

```gcode
; ── Kobra X custom start (Variante A: G9111 nachgebaut) ──────────────────
; Firmware-relevante Druckbereichs-Hinweise – MÜSSEN erhalten bleiben
; print_bed_min = {print_bed_min[0]},{print_bed_min[1]}
; print_bed_max = {print_bed_max[0]},{print_bed_max[1]}
; print_bed_size = {print_bed_size[0]},{print_bed_size[1]}
; first_layer_print_min = {first_layer_print_min[0]},{first_layer_print_min[1]}
; first_layer_print_max = {first_layer_print_max[0]},{first_layer_print_max[1]}
; first_layer_print_size = {first_layer_print_size[0]},{first_layer_print_size[1]}

G90                                                    ; absolute Positionierung

; 1) Vorheizen (nicht blockierend, wie in G9111 Schritt A)
M104 S[first_layer_temperature[initial_tool]]
M140 S[first_layer_bed_temperature]

; 2) Preheat-Routine der Firmware inkl. Fahrt zur Sweep-Position
LEVIQ_PREHEATING BED_TEMP=[first_layer_bed_temperature] MOVE_TO_SWEEP=1

; 3) Düsenreinigung am Silikonpad (Firmware kennt die Geometrie selbst –
;    KEINE eigenen G1-Wischbewegungen nötig, anders als im Reddit-Code)
LEVIQ_WIPING

; 4) Z-Offset per Dehnungsmessstreifen, Lüfter voll gegen Ooze
M106 S255
LEVIQ_AUTO_ZOFFSET IS_SAVE=0
M400
M106 S0

; 5) Sicherheitshub + Bed-Mesh-Plausibilitätsprüfung
G1 Z15 F4800
QUICK_SWEEP_VERIFY

; 6) Thermische Z-Kompensation (optional – in der Flowlist nicht nachgewiesen,
;    Befehl existiert aber; bei Problemen diese Zeile auskommentieren)
LEVIQ_TEMP_OFFSET IS_SAVE=0

; 7) Auf echte Drucktemperatur warten
M190 S[first_layer_bed_temperature]
M109 S[first_layer_temperature[initial_tool]]

M117 Printing...
```

**Weggelassen gegenüber G9111:** `G9112 ENDTEMP=0` (AOI-Fremdkörperscan). Das spart
Zeit; wer den Scan will, fügt ihn direkt nach `G90` ein.

---

## Variante B — experimentell, mit Filament-Vorbereitung

**Nur testen, wenn Variante A sauber läuft.** Hier wird versucht, vorab genau den
benötigten Slot zu laden, damit der erste `T[n]` kein Wechsel mehr ist.

```gcode
; ── Kobra X custom start (Variante B: mit Filament-Preload) ──────────────
; print_bed_min = {print_bed_min[0]},{print_bed_min[1]}
; print_bed_max = {print_bed_max[0]},{print_bed_max[1]}
; print_bed_size = {print_bed_size[0]},{print_bed_size[1]}
; first_layer_print_min = {first_layer_print_min[0]},{first_layer_print_min[1]}
; first_layer_print_max = {first_layer_print_max[0]},{first_layer_print_max[1]}
; first_layer_print_size = {first_layer_print_size[0]},{first_layer_print_size[1]}

G90

; 1) alles entladen, was noch im Extruder steckt
UNWIND_FILAMENT INDEX=-1
M400

; 2) Vorbereitung/Leveling wie Variante A
M104 S[first_layer_temperature[initial_tool]]
M140 S[first_layer_bed_temperature]
LEVIQ_PREHEATING BED_TEMP=[first_layer_bed_temperature] MOVE_TO_SWEEP=1
LEVIQ_WIPING
M106 S255
LEVIQ_AUTO_ZOFFSET IS_SAVE=0
M400
M106 S0
G1 Z15 F4800
QUICK_SWEEP_VERIFY

; 3) auf Temperatur, DANN den benötigten Slot laden
M190 S[first_layer_bed_temperature]
M109 S[first_layer_temperature[initial_tool]]
FEED_FILAMENT INDEX=[initial_tool] LENGTH=600
M400

M117 Printing...
```

**Sicherheit:** Läuft `LEVIQ_AUTO_ZOFFSET` nicht korrekt, drückt die Düse ins Bett.
Beim ersten Test danebenstehen und notfalls abbrechen.
