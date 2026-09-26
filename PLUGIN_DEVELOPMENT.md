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

> ### ⚠️ ES5 — keine Ausnahme
>
> Jedes Plugin-JavaScript (`widgets/<id>/script.js`) läuft **unverändert**
> auch im in OrcaSlicer eingebetteten Webview (ein altes, eingefrorenes
> Chromium ohne moderne Syntax-Unterstützung). Verboten, ohne Ausnahme:
>
> - Arrow Functions (`() => {}`)
> - `const` / `let` (nur `var`)
> - Template-Literals (`` `${x}` ``)
> - `class`, Destructuring, Spread/Rest, `async`/`await`, optional
>   chaining (`?.`), nullish coalescing (`??`)
>
> Ein Syntaxfehler hier bricht nicht nur die Konsole — er kann die
> gesamte OrcaSlicer-Geräteseite lahmlegen, weil `new Function(...)` beim
> Parsen wirft, bevor `try/catch` überhaupt greifen kann. Vor jedem Commit
> prüfen: `grep -rn "=>\|const \|let \|\`" plugins/*/widgets/**/*.js`
> (nichts davon darf zurückkommen).

---

## 1. Verzeichnisstruktur eines Plugins

```
plugins/<plugin-id>/
├── plugin.json              # Manifest (Pflicht)
├── plugin.py                # Backend-Klasse (Pflicht)
├── lang/                    # Plugin-eigene Übersetzungen (empfohlen)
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
Lifecycle-Handler ohne UI), ein Feld je unterstütztem Settings-Typ, und
eigene `lang/{de,en}.json`. Zum Nachschlagen gedacht, nicht als echte
Integration — sicher zu löschen.

---

## 2. `plugin.json` (Manifest)

```json
{
  "id": "spoolman",
  "api_version": 2,
  "name": "Spoolman",
  "version": "1.0.0",
  "author": "KX-Bridge contributors",
  "description": "Spool tracking via Spoolman",
  "icon": "🧵",
  "kind": "service",
  "entry": "plugin:SpoolmanPlugin",
  "bundled": true,
  "homepage": "https://gitea.it-drui.de/viewit/KX-Bridge-Release",
  "license": "GPL-3.0",
  "legacy_routes": {
    "/kx/plugin/spoolman/status": "/kx/spoolman/status"
  }
}
```

| Feld | Pflicht | Bedeutung |
|---|---|---|
| `id` | ja | Eindeutige ID, **muss** dem Ordnernamen entsprechen |
| `api_version` | ja | Muss `2` sein — ein Plugin mit abweichendem Wert lädt gar nicht erst (`state: "incompatible"`), es gibt keinen v1-Kompatibilitätsmodus |
| `name`, `version`, `kind`, `entry` | ja | siehe unten |
| `kind` | ja | `"service"` (`ServicePlugin`) oder `"shim"` (`ProtocolShimPlugin`) |
| `entry` | ja | `"<modul>:<Klassenname>"`, Modul relativ zum Plugin-Ordner (`plugin.py` → `plugin`) |
| `author`, `description`, `icon` | nein | reine Anzeige-Metadaten auf der Plugins-Seite |
| `homepage`, `license` | nein | reine Anzeige-Metadaten, z. B. `"GPL-3.0"`, `"MIT"` |
| `bundled` | nein | `true` für mit der Bridge ausgelieferte Plugins, weglassen für User-Plugins |
| `legacy_routes` | nein | `{"<neuer Pfad>": "<alter Pfad>"}` — registriert den alten Pfad zusätzlich als Alias (siehe Abschnitt 3.4) |

Discovery (`bridge_plugin_loader.py`) lädt jedes Plugin unter einem
synthetischen `kx_plugins`-Namespace-Paket, mit voller Fehlerisolation je
Stufe: Manifest lesen → strukturell validieren → `api_version` prüfen →
importieren → instanziieren → `settings_fields()` gegen das Schema
validieren. Jede Stufe kann fehlschlagen, ohne andere Plugins oder den
Bridge-Start zu beeinträchtigen:

| Ursache | `state` | Auswirkung |
|---|---|---|
| kaputtes JSON, fehlendes Pflichtfeld, `id` ≠ Ordnername | `error` | Plugin lädt gar nicht |
| `api_version` ≠ 2 | `incompatible` | Plugin lädt gar nicht |
| Import/Instanziierung wirft | `error` | Plugin lädt gar nicht |
| `settings_fields()`-Schema fehlerhaft (z. B. `enum` ohne `options`) | `ok` | Plugin läuft normal (Hooks, Widgets), nur die Settings-Karte zeigt ein rotes Fehlerband statt der Felder — siehe `settings_errors` unten |
| in `config.ini` deaktiviert | `disabled` | Plugin lädt nicht, erscheint aber in `GET /kx/plugins` |

`GET /kx/plugins` liefert für jedes Plugin `state`, `error` und
`settings_errors` (Liste von Strings, leer im Erfolgsfall) — die
Settings→Plugins-Seite zeigt beides sichtbar an, nie nur im Server-Log.

---

## 3. Backend: `plugin.py`

### 3.1 Basisklassen

**`ServicePlugin`** — für Plugins mit eigenem Lebenszyklus (Polling,
Hintergrundaufgaben, eigene Settings), z. B. Spoolman, KXGauge:

```python
from bridge_plugins import ServicePlugin

class SpoolmanPlugin(ServicePlugin):
    name = "spoolman"

    def __init__(self, cfg, printer_id):
        self.cfg = cfg              # bridge_plugin_config.PluginConfig
        self.printer_id = printer_id

    def on_boot(self, ctx) -> None:
        ...  # beim Bridge-Start; ctx: BridgeContext, s. Abschnitt 3.5

    def on_poll_tick(self, ctx, box_data: dict | None, activity_map: dict) -> None:
        ...  # bei jedem Status-Poll (AMS-Box-Daten, Druckaktivität)

    def on_mqtt_event(self, ctx, topic: str, payload: dict) -> None:
        ...  # bei jeder eingehenden MQTT-Nachricht vom Drucker
```

**`ProtocolShimPlugin`** — für Plugins, die nur eigene HTTP-Routen
registrieren, ohne eigenen Poll-/MQTT-Lebenszyklus (z. B. Obico, das
Beispiel-Plugin):

```python
from bridge_plugins import ProtocolShimPlugin

class ExampleWidgetPlugin(ProtocolShimPlugin):
    name = "_example_widget"

    def register_routes(self, router, ctx) -> None:
        pass  # optional: router.add_get(...) für eigene Endpunkte
```

Beide Basisklassen erben von `RouteRegistrar` (`register_routes`) und
bieten `settings_fields()` / `settings_widgets()` / `settings_schema()`.
Ein `ServicePlugin.__init__` wird immer mit `(cfg, printer_id)`
aufgerufen — `cfg` ist bereits die fertige `PluginConfig`-Instanz für
dieses Plugin (siehe Abschnitt 3.2), keine rohen `config.ini`-Werte.

### 3.2 Einstellungen deklarieren: `settings_fields()`

Statt `settings_schema()`/`apply_settings()` selbst zu schreiben,
deklariert ein Plugin seine Felder deklarativ. Auflösung, Validierung,
Persistenz und Legacy-Migration übernimmt `bridge_plugin_config.PluginConfig`
komplett — jedes Plugin bekommt automatisch eine eigene `config.ini`-Sektion
`[plugin:<id>]`, ganz ohne Core-Änderung:

```python
@classmethod
def settings_fields(cls) -> list[dict]:
    return [
        {"key": "spoolman_server", "option": "server", "type": "url",
         "legacy_section": "spoolman", "legacy_option": "server",
         "label_key": "lbl_spoolman_url", "default": ""},
        {"key": "spoolman_sync_rate", "option": "sync_rate", "type": "int",
         "label_key": "lbl_spoolman_sync_rate", "default": 30,
         "min": 0, "max": 3600},
        {"key": "spoolman_purge_to_new_slot", "option": "purge_to_new_slot",
         "type": "bool", "label_key": "settings_spoolman_purge_to_new_slot",
         "default": 0},
    ]
```

Feld-Schlüssel (siehe `bridge_plugin_schema.py` für die maßgebliche
Definition, `plugins/_example_widget/plugin.py` für ein Feld je Typ):

| Schlüssel | Bedeutung |
|---|---|
| `key` | flacher Key im `/api/settings`-JSON, unter `payload["plugins"][<id>][<key>]` (siehe Abschnitt 9) |
| `option` | Name in `config.ini` innerhalb `[plugin:<id>]` |
| `type` | `string`, `url`, `password`, `int`, `float`, `bool`, `enum`, `mapping` |
| `label` | Inline-Label (String oder `{"de":..., "en":...}`) — Alternative zu `label_key` |
| `label_key` | i18n-Key, aufgelöst über die **Plugin-eigene** Übersetzung (Abschnitt 8), Fallback: Core-Übersetzung, dann der rohe Key |
| `default` | Startwert, falls nichts konfiguriert |
| `min`, `max` | nur `int`/`float` |
| `options` | nur `enum`: erlaubte Werte (Pflicht — ein leeres `options` ist ein Schema-Fehler, siehe Abschnitt 2) |
| `keys`, `value_options` | nur `mapping`: feste linke Spalte / erlaubte Werte je Zeile (`keys` ist Pflicht) |
| `legacy_section`, `legacy_option` | optional: Name der alten (Pre-v2-)`config.ini`-Sektion/-Option, aus der beim **ersten** Boot einmalig migriert wird (Marker `[plugin:<id>] _migrated`) |

**Wichtig:** `label_key` wird zuerst gegen `plugins/<id>/lang/<sprache>.json`
aufgelöst. Legt ein Plugin eigene `label_key`-Werte an, **müssen** die
zugehörigen Strings in `plugins/<id>/lang/en.json` (mindestens Englisch)
liegen — sonst erscheint der rohe Key als Anzeigetext.

**Schema-Fehler sind sichtbar, nicht fatal:** Ein ungültiges Feld (z. B.
`type: "enum"` ohne `options`) lässt das Plugin trotzdem laden — nur die
Settings-Karte zeigt statt der Felder ein rotes Fehlerband (siehe
Abschnitt 2). So bleibt ein Tippfehler im eigenen Schema ein sichtbarer,
aber nicht bridge-weiter Fehler.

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

`"type": "custom"` ist der Regelfall für jedes neue Plugin. Es gibt
zusätzlich zwei fest verdrahtete Bridge-Widget-Typen (`kxgauge_test`,
`obico_info`) — die sind ausschließlich für die beiden bundled Plugins
reserviert, die sie nutzen, kein Muster für neue Plugins.

### 3.4 Routen: `register_routes()` und `legacy_routes`

```python
def register_routes(self, router, ctx) -> None:
    router.add_get(f"/kx/plugin/{ctx.id}/status", lambda req: ctx.json(self._status()))
```

Der übergebene `router` ist kein roher aiohttp-Router, sondern ein
`_NamespacedRouter`: er verlangt den **vollen** Pfad inklusive
`/kx/plugin/<id>/`-Präfix und lehnt jeden anderen Pfad mit `ValueError`
ab, egal ob bundled oder Drittanbieter-Plugin — kein Plugin kann eine
Route außerhalb seines eigenen Namensraums registrieren oder eine
Core-/Moonraker-Route verdecken. Ein bundled Plugin, das vor der v2-Umstellung einen
anderen Pfad benutzt hat, registriert diesen zusätzlich über
`legacy_routes` im Manifest (Abschnitt 2) — beide Pfade beantworten dann
identische Requests, für eine Übergangsfrist.

### 3.5 `ctx` — der `BridgeContext`

Jeder Hook (`on_boot`, `on_poll_tick`, `register_routes`, …) bekommt
dieselbe Art Objekt: einen `bridge_plugin_api.BridgeContext`, **nie** die
rohe `KobraXBridge`-Instanz. Das ist die stabile API-Grenze — internes
Bridge-Layout kann sich ändern, ohne dass ein Plugin bricht.

| Member | Zweck |
|---|---|
| `ctx.id` | eigene Plugin-ID |
| `ctx.log` | `logging.Logger` unter `bridge.plugin.<id>` |
| `ctx.state.print_state` / `.kobra_state` / `.filename` / `.supplies_usage` | häufig gebrauchte Status-Felder direkt |
| `ctx.state.get(key, default)` / `ctx.state[key]` | beliebiger Status-Key |
| `ctx.state.snapshot()` | flache Kopie des gesamten Status-Dicts |
| `ctx.job.current_id` | ID des aktuell laufenden Druckjobs |
| `ctx.files.by_name(filename)` | Metadaten einer im GCode-Store bekannten Datei |
| `ctx.ams.loaded_slot` | Index des aktuell geladenen AMS-Slots |
| `ctx.mqtt.publish(msg_type, action, data=None, timeout=5.0)` | eigene MQTT-Nachricht an den Drucker senden |
| `ctx.mqtt.publish_web(msg_type, action, data=None)` | wie `publish`, aber über den `web/printer/...`-Kanal (state-verändernde Aktionen brauchen diesen, sonst ignoriert der Drucker sie stillschweigend) |
| `ctx.mqtt.subscribe(callback)` | `callback(topic, payload)` bei jeder eingehenden MQTT-Nachricht; verkettet sich automatisch mit anderen Plugins' Subscriptions statt sie zu überschreiben |
| `ctx.kv(namespace=None)` | dieses Plugins (oder ein anderes, per `namespace`) Branch im in-memory Moonraker-KV-Store — `.get(key, default)`, `.set(key, value)`, `.all()` |
| `ctx.json(data, status=200)` / `ctx.error(message, status=400)` | fertige JSON-Response für einen Route-Handler |
| `ctx.config_path` | Pfad zur aktiven `config.ini` |
| `ctx.bridge` | Escape-Hatch auf die rohe Bridge — **ausdrücklich instabil**, nur für Einzelfälle, kein Einstiegspunkt für neuen Code |

### 3.6 `PluginConfig` (`self.cfg`)

Die `cfg`-Instanz, die der Loader an `__init__(cfg, printer_id)` übergibt:

| Member | Zweck |
|---|---|
| `cfg.get(key, default=None)` | Wert eines Feldes, typ-coerced |
| `cfg.<key>` (z. B. `cfg.spoolman_server`) | dasselbe über `__getattr__` |
| `cfg.as_dict()` | alle Felder als flaches `{key: value}` — Standard-Body für `settings_schema()` |
| `cfg.reload()` | liest `config.ini` erneut ein (z. B. nach externem Edit) |

Auflösungsreihenfolge pro Feld: Per-Printer-Override (`[printer_N]`,
falls ein Key dort einem `settings_fields()`-Key entspricht) →
`[plugin:<id>]` → `legacy_section`/`legacy_option` (nur beim allerersten
Boot, dann per Marker `_migrated` nie wieder) → `default`.

### 3.7 `on_settings_changed(ctx)`

Optionaler Hook, läuft einmal direkt nachdem `/api/settings` dieses
Plugins Felder geschrieben hat und `self.cfg` bereits neu geladen wurde.
Nur nötig, wenn ein Plugin einen Settings-Wert zusätzlich im
Instanz-Zustand cacht (z. B. KXGauges live gehaltene
Zustand→Emotion-Zuordnung) statt ihn bei Bedarf frisch aus `self.cfg` zu
lesen.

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

Es gibt genau **einen** Ausführungspfad für jedes Widget-Skript — jeder
`"type": "custom"`-Eintrag, egal welcher Slot, läuft über
`registerSlot()`. Ein Skript kann mehrfach `registerSlot` für
verschiedene Slots aufrufen, falls es an mehreren Stellen beitragen will.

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
Öffnen von Einstellungen→Plugins, oder bei einem Sprachwechsel).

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
| `dialog:opened` | Druckstart-Dialog geöffnet | `{dialog, amsSlots, channels, storeFileId, storeFilename, mode}` | rein reaktiv — der Core kennt keine Plugin-IDs; ein Plugin, das beim Öffnen des Dialogs seinen Cache auffrischen will, hört selbst auf dieses Event, statt dass der Core es gezielt anstößt |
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

Ein relativer Pfad (kein führendes `/`) an `plugin.apiUrl`/`fetchJSON`/`post`
wird automatisch zu `/kx/plugin/<id>/<pfad>` genamespaced — ein Widget
muss seine eigene Plugin-ID in keinem Aufruf wiederholen. Ein absoluter
Pfad (führendes `/`) geht unverändert durch (z. B. ein genuiner
Core-Aufruf wie `/kx/filament/slots`).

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
`/kx/plugins` und wird per `new Function('KX','plugin', js)` inline
ausgeführt — nicht per injiziertem `<script>`-Element, damit Ladefehler
mit `try/catch` abgefangen werden können (ein `<script>`-Tag würde
stattdessen global unfangbar werfen). Das funktioniert dadurch identisch
im normalen Browser und im Slicer-Webview. Das ist der **einzige**
Ausführungspfad — es gibt keinen zweiten, `<script>`-Tag-basierten Weg
mehr (der existierte früher parallel und war Quelle mehrerer Bugs, siehe
Git-Historie „plugin API v2 phase 4“).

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
neu und feuert `lang:changed` sowie `plugins:reloaded`. Ein fehlgeschlagener
Fetch (z. B. während des Bridge-Boots) wird **nicht** dauerhaft als leeres
`{}` gecacht — der nächste Aufruf versucht es erneut.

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

Core-UI-Chrome (z. B. „Anordnen“-Button auf der Plugins-Seite) bleibt in
den Core-Übersetzungsdateien, nicht plugin-eigen — nur Text, der zu genau
einem Plugin gehört, wandert in dessen `lang/`.

---

## 9. `/api/settings` — flacher, aber kollisionsfreier Namespace

`GET`/`POST /api/settings` mischt Plugin-Settings **flach** in denselben
JSON-Payload wie die Core-Felder — es gibt (noch) kein
`payload["plugins"][<id>]`-Unterobjekt:

```json
{
  "printer_ip": "192.168.1.50",
  "spoolman_server": "http://192.168.1.60:7912",
  "spoolman_sync_rate": 30,
  "kxgauge_url": ""
}
```

`GET` merged jedes aktiven Service-Plugins `settings_schema()` (Default:
`self.cfg.as_dict()`) in dieselbe oberste Ebene. `POST` schickt den
kompletten Body ungefiltert an **jedes** Plugins `cfg.apply(cfg_parser,
data)` — jedes Plugin übernimmt daraus selbst nur die Keys, die es über
`settings_fields()` deklariert hat, und ignoriert den Rest
(`bridge_plugin_config.PluginConfig.apply`). Kollisionsschutz entsteht
dadurch, dass `key` in `settings_fields()` plugin-übergreifend eindeutig
sein muss — es gibt keine erzwungene Präfix-Konvention, aber ein
sprechender, eindeutiger `key` (z. B. `spoolman_server`, nicht `server`)
ist Konvention aller bundled Plugins und dringend empfohlen für jedes
neue Plugin.

---

## 10. Backend-Endpunkt für Plugin-Sprachdateien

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

Getestet in [`tests/test_plugin_lang.py`](tests/test_plugin_lang.py).

---

## 11. Ablauf beim Aktivieren/Deaktivieren

- Enable/Disable läuft über `POST /kx/plugins/<id>/enable` bzw.
  `.../disable` (Plural `plugins`, ein core-eigener Endpunkt — nicht zu
  verwechseln mit dem Singular `/kx/plugin/<id>/...`-Namespace für die
  Routen, die ein Plugin selbst registriert), schreibt `config.ini` und
  löst einen Bridge-Neustart aus (kein Hot-Reload).
- Meldet `GET /kx/plugins` ein Plugin nicht mehr als `state: "ok"`,
  registriert die Frontend-Runtime seine Slots/Timer/Events gar nicht
  erst neu.
- Beim erneuten Laden ruft die Bridge für jedes verschwundene/deaktivierte
  Plugin automatisch dessen `onUnload`-Callbacks auf und räumt alle
  `plugin.setInterval`-Timer auf — ein deaktiviertes Plugin hinterlässt
  keine laufenden Timer oder Zombie-Registrierungen.

---

## 12. Checkliste für ein neues Plugin

1. `plugins/<id>/plugin.json` (mit `api_version: 2`) + `plugin.py`
   anlegen (`ServicePlugin` oder `ProtocolShimPlugin`).
2. Settings über `settings_fields()` deklarieren, **inklusive**
   `plugins/<id>/lang/en.json` für jeden verwendeten `label_key`.
3. UI-Bedarf über `settings_widgets()` + `widgets/<wid>/{widget.json,script.js}`
   abdecken — passenden Slot aus dem Katalog (Abschnitt 5) wählen.
4. In jedem Widget-Skript `plugin.t(...)` statt hartkodierter Strings
   verwenden; jeden verwendeten Key in `lang/en.json` (mind. Englisch)
   pflegen.
5. `plugin.escHtml(...)` für jede aus Fremddaten gebaute HTML-Zeichenkette.
6. **Nur ES5** in jedem `script.js` — siehe Warnkasten oben.
7. Bei Bedarf `print:before-start` für Beiträge/Abbruch beim Druckstart
   nutzen — niemals einen anderen Hook dafür zweckentfremden.
8. Tests unter `tests/` ergänzen (Backend-Endpunkte, Settings-Schema).
9. `python3 -m pytest tests/ -q` — muss grün bleiben.
10. Docker-Smoke-Test im lokalen Stack (`local-stack/`) vor jedem Commit
    — inklusive einem Blick auf die Settings→Plugins-Seite (kein rotes
    Fehlerband, korrekte Übersetzung, Sprachwechsel ohne Reload).
