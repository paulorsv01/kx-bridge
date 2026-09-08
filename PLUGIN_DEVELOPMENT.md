# KX-Bridge Plugin-Schnittstelle

Dieses Dokument beschreibt, wie ein Plugin für KX-Bridge aufgebaut ist:
Backend (Python) und Frontend (JS im Browser/OrcaSlicer-Webview). Es
richtet sich an alle, die eine neue Integration (wie Spoolman, KXGauge,
Obico) hinzufügen wollen, ohne den Bridge-Kern anzufassen.

**Sicherheitsmodell:** Plugins laufen mit vollem Vertrauen — sowohl der
Python-Code als auch das ausgelieferte JavaScript. Es gibt **kein
Sandboxing** (kein iframe, kein Web-Worker). Begründung: Ein Plugin kommt
ausschließlich aus dem lokalen Dateisystem (`plugins/<id>/`), es gibt
keinen Upload-Pfad übers Web. Wer eine Datei dort ablegen kann, hat
ohnehin volle Kontrolle über die Bridge — Fremd-JS zu vertrauen ist dann
kein zusätzliches Risiko gegenüber dem bereits vertrauten Python-Code.

---

## 1. Verzeichnisstruktur eines Plugins

```
plugins/<plugin-id>/
├── plugin.json              # Manifest (Pflicht)
├── plugin.py                # Backend-Klasse (Pflicht)
├── lang/                    # Plugin-eigene Übersetzungen (optional)
│   ├── en.json
│   └── de.json
└── widgets/                 # Frontend-Widgets (optional)
    └── <widget-id>/
        ├── widget.json       # Widget-Metadaten (Pflicht pro Widget)
        ├── template.html     # HTML-Fragment (optional, region-slots)
        └── script.js         # Plugin-JS (Pflicht bei type:"custom")
```

Ein vollständiges Referenz-Beispiel liegt unter
[`plugins/_example_widget/`](plugins/_example_widget/) — es demonstriert
alle drei Widget-Arten (Fragment-Slot, Region-Slot, reiner
Lifecycle-Handler ohne UI) und ist zum Nachschlagen gedacht, nicht als
echte Integration.

---

## 2. `plugin.json` (Manifest)

```json
{
  "id": "spoolman",
  "api_version": 1,
  "name": "Spoolman",
  "version": "1.0.0",
  "author": "KX-Bridge contributors",
  "description": "Spool tracking via Spoolman",
  "icon": "🧵",
  "kind": "service",
  "entry": "plugin:SpoolmanPlugin",
  "bundled": true
}
```

| Feld | Bedeutung |
|---|---|
| `id` | Eindeutige ID, entspricht dem Ordnernamen |
| `api_version` | Aktuell immer `1` |
| `kind` | `"service"` (`ServicePlugin`) oder `"shim"` (`ProtocolShimPlugin`) |
| `entry` | `"<modul>:<Klassenname>"`, Modul relativ zum Plugin-Ordner (`plugin.py` → `plugin`) |
| `bundled` | `true` für mit der Bridge ausgelieferte Plugins, `false`/weglassen für User-Plugins |

Discovery (`bridge_plugin_loader.py`) lädt jedes Plugin unter einem
synthetischen `kx_plugins`-Namespace-Paket, mit voller Fehlerisolation je
Stufe (Manifest lesen → validieren → API-Version prüfen → importieren →
instanziieren). Ein defektes Plugin blockiert die anderen nicht — es
erscheint in `GET /kx/plugins` mit `state: "error"` und einer
Fehlermeldung.

---

## 3. Backend: `plugin.py`

### 3.1 Basisklassen

**`ServicePlugin`** — für Plugins mit eigenem Lebenszyklus (Polling,
Hintergrundaufgaben), z. B. Spoolman, KXGauge:

```python
from bridge_plugins import ServicePlugin

class SpoolmanPlugin(ServicePlugin):
    name = "spoolman"

    def on_boot(self, bridge) -> None:
        ...  # beim Bridge-Start

    def on_poll_tick(self, bridge, box_data: dict | None, activity_map: dict) -> None:
        ...  # bei jedem Status-Poll (AMS-Box-Daten, Druckaktivität)

    def on_mqtt_event(self, bridge, topic: str, payload: dict) -> None:
        ...  # bei jeder eingehenden MQTT-Nachricht vom Drucker

    def config_sections(self) -> list[str]:
        return ["spoolman"]  # config.ini-Sektion(en), die dieses Plugin besitzt
```

**`ProtocolShimPlugin`** — für Plugins, die nur eigene HTTP-Routen
registrieren, ohne eigenen Poll-/MQTT-Lebenszyklus (z. B. das
Beispiel-Plugin):

```python
from bridge_plugins import ProtocolShimPlugin

class ExampleWidgetPlugin(ProtocolShimPlugin):
    name = "_example_widget"

    def register_routes(self, router, bridge) -> None:
        pass  # optional: router.add_get(...) für eigene Endpunkte
```

Beide Basisklassen erben von `RouteRegistrar` (`register_routes`) und
bieten `settings_fields()` / `settings_widgets()` / `settings_schema()`.

### 3.2 Einstellungen deklarieren: `settings_fields()`

Statt `settings_schema()`/`apply_settings()` selbst zu schreiben,
deklariert ein Plugin seine Felder deklarativ — serverseitige
Validierung/Coercion übernimmt `bridge_plugin_schema.py`:

```python
def settings_fields(self) -> list[dict]:
    return [
        {"key": "spoolman_server", "option": "server", "type": "url",
         "label_key": "lbl_spoolman_url", "default": ""},
        {"key": "spoolman_sync_rate", "option": "sync_rate", "type": "int",
         "label_key": "lbl_spoolman_sync_rate", "default": 30,
         "min": 0, "max": 3600},
        {"key": "spoolman_purge_to_new_slot", "option": "purge_to_new_slot",
         "type": "bool", "label_key": "settings_spoolman_purge_to_new_slot",
         "default": 0},
    ]
```

Feld-Schlüssel (siehe `bridge_plugin_schema.py`):

| Schlüssel | Bedeutung |
|---|---|
| `key` | flacher Key im `/api/settings`-JSON |
| `option` | Name in `config.ini` innerhalb `section` |
| `section` | `config.ini`-Sektion (Default: erste aus `config_sections()`) |
| `type` | `string`, `url`, `password`, `int`, `float`, `bool`, `enum`, `mapping` |
| `label` | Inline-Label (String oder `{"de":..., "en":...}`) — Alternative zu `label_key` |
| `label_key` | i18n-Key, aufgelöst über die **Plugin-eigene** Übersetzung (siehe Abschnitt 5), Fallback: Core-Übersetzung, dann der rohe Key |
| `default`, `min`, `max`, `options` (enum), `keys`/`value_options` (mapping) | typspezifisch |

**Wichtig:** `label_key` wird zuerst gegen `plugins/<id>/lang/<sprache>.json`
aufgelöst. Legt ein Plugin eigene `label_key`-Werte an, **müssen** die
zugehörigen Strings in `plugins/<id>/lang/en.json` (mindestens Englisch)
liegen — sonst erscheint der rohe Key als Anzeigetext. Das war genau der
Bug, der gerade behoben wurde: Ein Plugin hatte `label_key`s deklariert,
ohne sie in seiner eigenen `lang/`-Datei zu pflegen.

### 3.3 UI-Widgets deklarieren: `settings_widgets()`

```python
def settings_widgets(self) -> list[dict]:
    return [
        {"type": "custom", "id": "settings_slots"},
        {"type": "custom", "id": "ams_slot"},
        {"type": "custom", "id": "print_dialog"},
        {"type": "custom", "id": "header_status"},
    ]
```

Jeder Eintrag verweist auf einen Ordner unter `widgets/<id>/`. Die Bridge
lädt HTML/JS von dort und reichert die Liste beim Discovery-Lauf mit
`title`, `html`, `js`, `slot`, `dashboard`, `order` an (siehe
`_resolve_widgets()` in `bridge_plugin_endpoints.py`) — der Client bekommt
alles in einer `GET /kx/plugins`-Antwort, ohne Zusatzrequest pro Widget.

Es gibt eingebaute Widget-Typen (`kxgauge_test`, `obico_info`, …), die von
fest verdrahtetem Bridge-JS gerendert werden — für neue Plugins ist
`"type": "custom"` der Regelfall.

---

## 4. `widget.json` (pro Widget)

```json
{
  "title": "Live Nozzle Temperature (Example)",
  "slot": "dashboard",
  "order": 0
}
```

| Feld | Bedeutung |
|---|---|
| `title` | Anzeigename (Settings→Plugins-Karte) |
| `slot` | Ziel-Slot, siehe Slot-Katalog unten. **Fehlt `slot`**, landet das Widget standardmäßig in `"settings"`. |
| `dashboard` | optional, `true` erlaubt dem Nutzer, das Widget zusätzlich als eigene Dashboard-Karte einzublenden (Drag&Drop-Editor) |
| `order` | Sortierhinweis innerhalb eines Slots |

`template.html` ist optional und nur für **Region-Slots** relevant (siehe
unten) — es liefert das initiale DOM, das die Bridge in einen Container
einhängt, bevor `script.js` läuft.

---

## 5. Slot-Katalog (Frontend)

Es gibt zwei Arten von Slots:

- **Region-Slot**: Die Bridge legt für jede Registrierung einen eigenen
  `<div>`-Container an und übergibt ihn per `ctx.container`. Das Plugin
  füllt ihn beliebig (DOM-Manipulation, eigenes `template.html`).
- **Fragment-Slot**: Das Plugin liefert **synchron** einen HTML-String
  zurück, den die Bridge in eine bereits laufende String-Konkatenation
  spleißt (z. B. eine AMS-Slot-Karte pro Poll). Kein DOM-Zugriff, keine
  Promises — muss günstig und rein sein.

| Slot | Art | Render-Zeitpunkt | `ctx`-Felder |
|---|---|---|---|
| `settings` | Region | beim Öffnen Einstellungen→Plugins | `values` (aktuelle Settings-Werte des Plugins) |
| `dashboard` | Region | einmalig beim Laden der Plugin-Runtime | — |
| `ams-slot` | **Fragment** | einmal **pro AMS-Slot, bei jedem Status-Poll** | `globalIndex`, `arrayIndex`, `boxId`, `empty`, `material`, `materialLabel`, `colorHex`, `active`, `loaded`, `percent`, `profile`, `slot`, `state` |
| `print-dialog` | Region | beim Öffnen des Druckstart-Dialogs | `amsSlots`, `channels`, `storeFileId`, `storeFilename`, `mode` |
| `header` | Region | beim Laden der Plugin-Runtime (danach hält sich das Plugin selbst über `status:updated` aktuell) | — |

Reservierte, noch nicht implementierte Slot-Namen (`sidebar-nav`,
`file-row`, `print-controls`) lösen aktuell nur eine Konsolen-Warnung aus.

### 5.1 Region-Slot registrieren

```js
(function(){
  plugin.registerSlot('settings', 'settings_slots', function(ctx){
    var el = ctx.container;              // eigener, leerer <div>
    el.innerHTML = '<p>Hallo ' + plugin.escHtml(ctx.pluginId) + '</p>';
  });
})();
```

### 5.2 Fragment-Slot registrieren

```js
(function(){
  // Läuft einmal pro AMS-Slot, einmal pro Poll (~1–3s Takt) - muss
  // synchron und billig sein. '' zurückgeben, wenn nichts beizutragen ist.
  plugin.registerSlot('ams-slot', 'slot_badge', function(ctx){
    if(ctx.empty) return '';
    return '<div class="my-badge">#'+plugin.escHtml(ctx.globalIndex)+'</div>';
  });
})();
```

Registrierung ist **idempotent**: Vor jedem (Re-)Lauf eines Widget-Skripts
entfernt die Bridge zuerst dessen alte Registrierungen — ein Skript kann
also gefahrlos mehrfach ausgeführt werden (passiert z. B. bei jedem
Öffnen von Einstellungen→Plugins).

### 5.3 Fokus-Schutz bei `ams-slot`

Die AMS-Karten werden bei jedem Poll neu gerendert. Damit ein gerade
geöffnetes `<select>` (z. B. eine Spulen-Auswahl) dabei nicht zuklappt,
überspringt die Bridge den Rerender, solange der Fokus innerhalb eines
Plugin-Slot-Containers liegt. Das ist generisch und muss von Plugin-Seite
nicht extra behandelt werden.

---

## 6. Lifecycle-Events

```js
plugin.on('status:updated', function(payload){ /* payload.state */ });
```

| Event | Wann | Payload | Besonderheit |
|---|---|---|---|
| `status:updated` | nach jedem Status-Poll | `{state}` | rein reaktiv |
| `ams:changed` | wenn sich AMS-Slot-Daten geändert haben | `{slots}` | rein reaktiv |
| `dialog:opened` | Druckstart-Dialog geöffnet | `{dialog, amsSlots, channels, storeFileId, storeFilename, mode}` | rein reaktiv |
| `dialog:closed` | Druckstart-Dialog geschlossen | `{dialog}` | rein reaktiv, guter Ort zum Aufräumen |
| `print:before-start` | direkt vor dem Druckstart-POST | `ctx` (mutierbar, siehe unten) | **einziger Hook, der eingreifen darf** |
| `plugins:reloaded` | nach jedem Neuladen der Plugin-Runtime | `{plugins}` | z. B. Settings-Seite neu rendern |
| `lang:changed` | nach Sprachwechsel, sobald Plugin-Übersetzungen nachgeladen sind | `{lang}` | UI-Text neu rendern |

### 6.1 `print:before-start` — der Eingriffs-Hook

```js
plugin.on('print:before-start', function(ctx){
  // ctx: { assignments, excludedObjects, autoLeveling, amsSlots,
  //        storeFileId, storeFilename, mode, extra, cancel(reason) }
  ctx.extra.my_plugin_marker = 'hello';
  // oder: Druck abbrechen
  // ctx.cancel('Grund für den Nutzer');
});
```

- Läuft **synchron im Druckdialog-DOM**, solange dieses noch existiert —
  ein Plugin kann also z. B. eigene `<select>`-Werte aus dem Dialog lesen.
- Ein Handler darf ein **Promise zurückgeben**; die Bridge wartet darauf,
  aber **maximal 3 Sekunden** (`Promise.race` gegen einen Timeout) — ein
  hängendes oder unerreichbares Plugin darf den Druckstart nie blockieren.
- `ctx.extra` wird in den Druck-Request-Body gemerged.
- `ctx.cancel(reason)` bricht den Druckstart ab; `reason` wird dem Nutzer
  als Fehlermeldung angezeigt.

---

## 7. Frontend-Runtime-API (`plugin`-Objekt)

`KX.plugin(id)` liefert ein **memoisiertes** Handle — wichtig, weil
Widget-Skripte bei jedem Re-Render (z. B. Öffnen von
Einstellungen→Plugins) erneut ausgeführt werden. Zustand gehört auf
`plugin.state`, nicht in lokale Closures, sonst geht er beim nächsten
Lauf verloren.

Innerhalb eines Widget-Skripts steht die Variable `plugin` (das eigene
Handle) automatisch zur Verfügung — kein manueller Aufruf von
`KX.plugin(...)` nötig.

| Member | Zweck |
|---|---|
| `plugin.id` | eigene Plugin-ID |
| `plugin.values` | aktuelle Settings-Werte |
| `plugin.state` | freies Objekt für eigenen Zustand über Re-Renders hinweg |
| `plugin.escHtml(s)` | HTML-Escaping — **immer** verwenden, wenn Fremddaten (Spulennamen, Herstellerangaben) in HTML landen |
| `plugin.apiUrl(path)` | baut die volle API-URL (Multi-Printer-Setup-sicher) |
| `plugin.fetchJSON(path, opts?)` | `fetch` + `.json()` in einem Schritt |
| `plugin.post(path, body)` | POST mit JSON-Body |
| `plugin.t(key, fallback)` | Plugin-eigene Übersetzung (siehe Abschnitt 8) |
| `plugin.log(...)` / `plugin.warn(...)` | Konsolen-Log mit `[KX:<id>]`-Präfix |
| `plugin.registerSlot(slot, widgetId, fn)` | Slot registrieren (Abschnitt 5) |
| `plugin.on(event, fn)` | Lifecycle-Event abonnieren, gibt Unsubscribe-Funktion zurück |
| `plugin.off(event, fn)` | Abo beenden |
| `plugin.setInterval(fn, ms)` | Timer, wird beim Deaktivieren des Plugins **automatisch** gestoppt — niemals nacktes `setInterval` verwenden |
| `plugin.onUnload(fn)` | Aufräum-Callback beim Deaktivieren/Entfernen des Plugins |
| `plugin.saveField(key, value)` | schreibt einen einzelnen Settings-Wert über `/api/settings` |

### Fehlerisolation

Jeder Aufruf einer Plugin-Funktion (Slot-Render, Event-Handler, Timer)
läuft durch eine interne `try/catch`-Hülle. Nach **10 aufeinanderfolgenden
Fehlern** desselben Aufrufs wird die Registrierung stillgelegt statt
endlos zu loggen (Circuit-Breaker, gleicher Schwellwert wie im Backend).
Ein Plugin, das beim Rendern wirft, blockiert also nie die
Poll-Render-Schleife oder den Druckstart.

### Warum `new Function` statt `<script src>`

OrcaSlicers eingebettetes Webview lädt keine externen
`<script src>`/`<link href>` — die Bridge inlined ohnehin die gesamte
Seite (`handle_index`). Plugin-JS kommt deshalb als String über
`/kx/plugins` und wird per `new Function('KX','plugin','KXWidget', js)`
inline ausgeführt — nicht per injiziertem `<script>`-Element, damit
Ladefehler mit `try/catch` abgefangen werden können (ein `<script>`-Tag
würde stattdessen global unfangbar werfen). Das funktioniert dadurch
identisch im normalen Browser und im Slicer-Webview.

---

## 8. Eigene Übersetzungen (i18n)

Der Bridge-Kern hat seine Übersetzungen unter `web/translations/<sprache>.json`
— das ist **nicht** der richtige Ort für Plugin-Texte. Jedes Plugin bringt
seine eigenen Sprachdateien mit:

```
plugins/<id>/lang/en.json
plugins/<id>/lang/de.json
```

```json
{
  "lbl_spoolman_slot_save": "Save assignment",
  "lbl_spoolman_slot_n": "Slot {n}"
}
```

Ausgeliefert über `GET /kx/plugins/<id>/lang/<code>.json` — dieser
Endpunkt liefert **niemals 404**, sondern bei fehlender Sprache oder
fehlendem Plugin ein leeres `{}` (Pfad-Traversal wird serverseitig
abgefangen). Dadurch fällt die Anzeige immer sauber durch die
Fallback-Kette statt einen Request-Fehler zu erzeugen.

### Verwendung im Widget-Skript

```js
label.textContent = plugin.t('lbl_spoolman_slot_save', 'Save assignment');
```

**Fallback-Kette von `plugin.t(key, fallback)`:**

1. aktuell eingestellte Sprache (`plugins/<id>/lang/<lang>.json`)
2. Englisch (`plugins/<id>/lang/en.json`)
3. der übergebene `fallback`-Parameter
4. der rohe `key` selbst

Übersetzungen werden **vor** der Ausführung des Widget-Skripts geladen
(`_kxEnsurePluginLangLoaded`), damit der allererste Render bereits
übersetzten Text zeigt statt für einen Tick englischen/rohen Text
anzuzeigen. Bei Sprachwechsel lädt die Bridge alle Plugin-Übersetzungen
neu und feuert `lang:changed` sowie `plugins:reloaded`.

### Für `settings_fields()`-Labels gilt dasselbe

`label_key` in einem deklarativen Settings-Feld (Abschnitt 3.2) wird
**zuerst** über `plugin.t(label_key, field.key)` aufgelöst — also über
die gleiche `lang/`-Datei wie bei den Widgets, nicht über die
Core-Übersetzung. Nur wenn kein Plugin-Handle existiert (kann praktisch
nicht vorkommen, da `KX.plugin(id)` bei Bedarf erzeugt), fällt es auf die
Core-`tr()`-Funktion zurück.

**Merke:** Legt ein Plugin einen `label_key` an, muss der zugehörige
String in der **eigenen** `lang/en.json` (und optional weiteren Sprachen)
stehen. Fehlt er dort komplett, wird als letzter Fallback der rohe Key
angezeigt — kein stiller Absturz, aber ein sichtbarer Hinweis auf eine
fehlende Übersetzung.

---

## 9. Backend-Endpunkt für Plugin-Sprachdateien

```python
async def handle_kx_plugin_lang(self, request):
    """GET /kx/plugins/{id}/lang/{code}.json — niemals 404."""
```

Registriert in `kobrax_moonraker_bridge.py`:

```python
r.add_get("/kx/plugins/{id}/lang/{code}.json", bridge.handle_kx_plugin_lang)
```

Verhalten:

- Ungültiges Sprachformat (`code` muss `^[a-z]{2}(-[a-z]{2})?$` matchen) → `{}`
- Unbekannte Plugin-ID → `{}`
- Kein `lang/<code>.json` vorhanden → `{}`
- Kaputtes JSON → `{}`
- Erfolgsfall → das geparste JSON-Objekt, `Cache-Control: no-store`

Getestet in [`tests/test_plugin_lang.py`](tests/test_plugin_lang.py) (6
Tests: EN, DE, fehlende Sprache, unbekanntes Plugin, Path-Traversal,
Plugin ohne `lang/`-Ordner).

---

## 10. Ablauf beim Aktivieren/Deaktivieren

- Enable/Disable läuft über `POST /kx/plugins/<id>/enable`
  bzw. `.../disable`, schreibt `config.ini` und löst einen
  Bridge-Neustart aus (kein Hot-Reload).
- Meldet `GET /kx/plugins` ein Plugin nicht mehr als `state: "ok"`,
  registriert die Frontend-Runtime seine Slots/Timer/Events gar nicht
  erst neu.
- Beim erneuten Laden ruft die Bridge für jedes verschwundene/deaktivierte
  Plugin automatisch dessen `onUnload`-Callbacks auf und räumt alle
  `plugin.setInterval`-Timer auf — ein deaktiviertes Plugin hinterlässt
  keine laufenden Timer oder Zombie-Registrierungen.

---

## 11. Checkliste für ein neues Plugin

1. `plugins/<id>/plugin.json` + `plugin.py` anlegen (`ServicePlugin` oder
   `ProtocolShimPlugin`).
2. Settings über `settings_fields()` deklarieren, **inklusive**
   `plugins/<id>/lang/en.json` für jeden verwendeten `label_key`.
3. UI-Bedarf über `settings_widgets()` + `widgets/<wid>/{widget.json,script.js}`
   abdecken — passenden Slot aus dem Katalog (Abschnitt 5) wählen.
4. In jedem Widget-Skript `plugin.t(...)` statt hartkodierter Strings
   verwenden; jeden verwendeten Key in `lang/en.json` (mind. Englisch)
   pflegen.
5. `plugin.escHtml(...)` für jede aus Fremddaten gebaute HTML-Zeichenkette.
6. Bei Bedarf `print:before-start` für Beiträge/Abbruch beim Druckstart
   nutzen — niemals einen anderen Hook dafür zweckentfremden.
7. Tests unter `tests/` ergänzen (Backend-Endpunkte, Settings-Schema).
8. `python3 -m pytest tests/ -q` — muss grün bleiben.
9. Docker-Smoke-Test im lokalen Stack (`local-stack/`) vor jedem Commit.
