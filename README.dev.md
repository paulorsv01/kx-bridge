<p align="center"><img src="knlogo.png" alt="KX-Bridge Logo" width="180"/></p>

# KX-Bridge – Entwicklung und Release-Kanäle

> **Für den produktiven Einsatz** das stabile Release verwenden:
> [Releases](https://gitea.it-drui.de/viewit/KX-Bridge-Release/releases).
> Nightly- und Testing-Builds sind für Tester gedacht und können unfertige Funktionen enthalten.

---

## Kanäle und Versionsschema

| Kanal | Docker-Image | Versionsformat | Zweck |
|---|---|---|---|
| Stable | `:latest`, `:<version>` | `1.0.0`, Release Candidate `1.0.0-rc1` | Veröffentlichte Releases (Gitea-Release mit Binaries) |
| Nightly | `:nightly`, `:nightly-<version>` | `0.9.90-nightly1` | Laufende Entwicklung, Gitea-Vorabversion |
| Testing | `:testing`, `:testing-<git-hash>` | `testing-04a6a20` | Letzte Station vor einem Release, nur Docker |

Die Version steht in der Datei `VERSION` und wird in der Oberfläche unter Einstellungen → System angezeigt.
Reihenfolge: `0.9.29` < `1.0.0-rc1` < `1.0.0-rc2` < `1.0.0`.

---

## Update-Kanal

- **Stable:** Einstellungen → System → „Auf Updates prüfen" vergleicht mit dem neuesten stabilen Gitea-Release.
  Docker-Installationen aktualisieren mit `docker compose pull && docker compose up -d`.
- **Nightly / Testing:** Updates kommen nur über Docker (`docker compose pull && docker compose up -d`),
  die Update-Prüfung zeigt dort lediglich „nur Docker" an.

---

## Starten

### Docker (empfohlen)

```bash
git clone https://gitea.it-drui.de/viewit/KX-Bridge-Release.git
cd KX-Bridge-Release
docker compose up -d
```

### Linux-Binary

```bash
# kx-bridge-linux-amd64.zip (oder -arm64) aus dem Release herunterladen
unzip kx-bridge-linux-amd64.zip
chmod +x kx-bridge
./kx-bridge
```

`config/config.ini` und `data/` (SQLite + GCode-Store) werden **neben dem Binary**
angelegt. Beim Erststart ohne Drucker zeigt die UI auf `http://localhost:7125` den
Drucker-Tab mit "+ Drucker hinzufügen" — dort nur die IP eingeben, der Rest wird
automatisch importiert.

### Windows-EXE

```
# kx-bridge-windows.zip aus dem Release herunterladen
# kx-bridge.exe starten — config/ und data/ liegen daneben
```

Was sich je Version geändert hat, steht in [CHANGELOG.md](CHANGELOG.md).

---

## Multi-Printer-Setup

Eine Bridge-Instanz kann jetzt mehrere Drucker gleichzeitig verwalten — ein Prozess,
N MQTT-Verbindungen, N HTTP-Listener, geteilte SQLite + GCode-Verzeichnis.

### Konfiguration

In `config/config.ini` pro Drucker eine `[printer_N]`-Sektion anlegen:

```ini
[printer_1]
name       = Kobra X
printer_ip = <DRUCKER_IP_1>
mqtt_port  = 9883
username   = <MQTT_USER>
password   = <MQTT_PASSWORT>
mode_id    = 20030
device_id  = <DEVICE_ID_1>
http_port  = 7125

[printer_2]
name       = Drucker 2
printer_ip = <DRUCKER_IP_2>
mqtt_port  = 9883
username   = <MQTT_USER>
password   = <MQTT_PASSWORT>
mode_id    = 20030
device_id  = <DEVICE_ID_2>
http_port  = 7126
```

Die Credentials holt die Bridge selbst: Web-UI → *„+ Drucker hinzufügen"* mit der Drucker-IP (kein Zusatztool nötig). Für Skripte gibt es `tools/fetch_credentials.py`.

`http_port` ist optional — Default ist `7125 + (N-1)`. Wenn keine `[printer_N]`-Sektionen
existieren, läuft die Bridge im klassischen Einzel-Modus mit `[connection]` und einem Listener.

### Docker

`docker-compose.yml` exposed jetzt einen Port-Range `7125-7130`:

```yaml
ports:
  - "7125-7130:7125-7130"
```

```bash
docker compose up -d
# Drucker 1: http://localhost:7125
# Drucker 2: http://localhost:7126
```

OrcaSlicer / Mainsail richten den Klipper-Endpunkt pro Drucker auf den jeweiligen Port —
keine Slicer-Anpassungen nötig.

---

## Stabile Version

Für den produktiven Einsatz bitte die stabile Version verwenden:
[→ Zum stabilen Release](https://gitea.it-drui.de/viewit/KX-Bridge-Release/releases)
