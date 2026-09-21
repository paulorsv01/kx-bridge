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

### Offene Punkte / Risiken Variante B

1. **Ungeprüft, ob die Firmware `UNWIND_FILAMENT`/`FEED_FILAMENT` aus einer
   hochgeladenen Datei annimmt.** Beide existieren im Binary, aber evtl. nur über den
   internen/gRPC-Dispatch erreichbar.
2. **`[initial_tool]` liefert den Extruder-Index (0-basiert), nicht zwingend den
   ACE-Slot-Index.** Bei Single-Extruder-Multi-Material ist das meist identisch, muss
   aber verifiziert werden – falsch geladener Slot = falsche Farbe.
3. **`LENGTH=600` ist geraten.** Firmware-Validierung erlaubt 1–5000 mm. Der reale
   Weg von der ACE-Box zur Düse ist unbekannt; zu wenig = kein Material an der Düse,
   zu viel = Überfüllung.
4. **Der Purge lässt sich damit vermutlich trotzdem nicht vermeiden** – die Firmware
   prüft beim ersten `T[n]` erneut und purged bei Abweichung selbst.

---

## Was der Reddit-Code falsch macht (Abgleich mit dem Binary)

| Zeile im Reddit-Code | Befund |
|---|---|
| `BED_MESH_CLEAR` | existiert nicht → wirkungslos |
| `BED_MESH_PROFILE LOAD="default"` | existiert nicht → Mesh wird NICHT geladen |
| `LEVIQ2_AUTO_ZOFFSET` | nur UI-Menütext, kein Befehl → **Z-Offset wird nie ermittelt** |
| `G28 W` | existiert nicht (nur `G28`, `G28 X/Y/Z`, `G28 X Y`) |
| `OPEN_STEALTHCHOP` | existiert nicht → Achsen bleiben im Torque-Modus |
| 24 manuelle `G1`-Wischzeilen | unnötig – `LEVIQ_WIPING` macht das mit korrekter Geometrie |

Die im Reddit-Code genutzten Wisch-Koordinaten (`X46–X90, Y269/270, Z-0.8`) weichen
zudem von den Firmware-Werten ab (`[printer_macro] wipe_xy_reference: 98,258`,
`wipe_z: -1.5`; `[leviQ3] wiping_position: 274.0,-6.0,3`).

---

## Empfohlenes Vorgehen

1. **Variante A** ins Machine-Profil eintragen, `G9111`-Zeile ersetzen.
2. Testdruck mit **einer** Farbe, Slot 1. Beobachten: Wischt er? Findet er Z-Offset?
   Haftet die erste Schicht?
3. Erst danach Variante B, und dort zuerst **nur** `UNWIND_FILAMENT INDEX=-1`
   hinzufügen (ohne `FEED_FILAMENT`), um zu sehen ob der Befehl überhaupt greift.
4. Unabhängig davon: `printer_flush_multiplier` (aktuell 0.7) senken – das ist der
   risikoloseste Hebel gegen zu viel Purge.

**Sicherheit:** Läuft `LEVIQ_AUTO_ZOFFSET` nicht korrekt, drückt die Düse ins Bett.
Beim ersten Test danebenstehen und notfalls abbrechen.
