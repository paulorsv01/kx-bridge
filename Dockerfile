FROM python:3.11-slim-bookworm

ARG TARGETVARIANT

WORKDIR /app

# imageio-ffmpeg (requirements.txt) ships its own static ffmpeg binary for
# amd64 and arm64, so apt's ffmpeg (~700MB with its codec libs) is dead
# weight there. It has NO binary for armv7 (32-bit ARM, e.g. Odroid/RPi
# boards running an armhf OS) - imageio_ffmpeg.get_ffmpeg_exe() raises
# "No ffmpeg exe could be found" at runtime on that variant (camera never
# starts), so armv7 needs the real apt package as a fallback.
RUN apt-get update && apt-get install -y --no-install-recommends gcc python3-dev $( [ "$TARGETVARIANT" = "v7" ] && echo ffmpeg ) && rm -rf /var/lib/apt/lists/*

COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt && \
    apt-get purge -y gcc python3-dev && apt-get autoremove -y && rm -rf /var/lib/apt/lists/*

COPY kobrax_moonraker_bridge.py .
COPY bridge_*.py .
COPY web/ ./web/
COPY plugins/ ./plugins/
# Statische Daten (orca_filaments.json etc.) liegen in /app/static/, NICHT in
# /app/data/ — letzteres wird vom User als Volume gemountet (Runtime-State).
COPY data/ ./static/
COPY config_loader.py .
COPY env_loader.py .
COPY kobrax_client.py .
COPY orca_filaments.py .
COPY spoolman_client.py .
COPY kxgauge_client.py .
COPY gcode_store.py .
COPY gcode_meta.py .
COPY camera.py .
COPY credentials.py .
COPY VERSION .
COPY anycubic_slicer.crt .
COPY anycubic_slicer.key .
COPY config/config.ini.example /app/config/config.ini.example

# config/ ist ein Volume-Mountpoint – beim Start wird config.ini aus .env migriert
# falls noch keine config.ini vorhanden ist. config/plugins/ ist der optionale
# Mountpoint für zusätzliche, vom User installierte Plugins (siehe --plugins-dir).
RUN mkdir -p /app/config/plugins && mkdir -p /app/data

# Daten-Verzeichnis fest auf /app/data (sonst würde der Binary-Default <exe-dir>/data greifen)
# und Container-Erkennung für den Bridge-Restart (Supervisor startet neu statt subprocess).
ENV KX_DATA_DIR=/app/data
ENV KX_IN_DOCKER=1
# Ohne das puffert Python stdout/stderr komplett wenn kein TTY angehängt ist -
# "docker logs" bleibt dann leer bis der Prozess beendet wird.
ENV PYTHONUNBUFFERED=1

EXPOSE 7125

ENTRYPOINT ["python", "kobrax_moonraker_bridge.py"]
