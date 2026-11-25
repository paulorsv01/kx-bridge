#!/bin/bash
# Bridge-Manager: start | stop | restart | status | log
SCRIPT="$(dirname "$0")/kobrax_moonraker_bridge.py"
LOGFILE="/tmp/bridge.log"
# Drucker-IP per Umgebungsvariable setzen:  PRINTER_IP=192.168.x.x ./bridge.sh start
PRINTER_IP="${PRINTER_IP:-}"

case "${1:-restart}" in
  start)
    if [ -z "$PRINTER_IP" ]; then
      echo "PRINTER_IP ist nicht gesetzt – z. B.: PRINTER_IP=192.168.x.x $0 start"
      exit 1
    fi
    if ss -tlnp | grep -q 7125; then
      echo "Port 7125 belegt – beende alte Instanz..."
      fuser -k 7125/tcp 2>/dev/null || pkill -f kobrax_moonraker_bridge 2>/dev/null
      sleep 1
    fi
    nohup python3 "$SCRIPT" --printer-ip "$PRINTER_IP" > "$LOGFILE" 2>&1 &
    echo "Bridge gestartet PID=$!"
    sleep 2; tail -3 "$LOGFILE"
    ;;
  stop)
    pkill -f kobrax_moonraker_bridge && echo "Bridge beendet" || echo "Nicht aktiv"
    fuser -k 7125/tcp 2>/dev/null
    ;;
  restart)
    "$0" stop
    sleep 1
    "$0" start
    ;;
  status)
    if ss -tlnp | grep -q 7125; then
      echo "Bridge läuft (Port 7125 aktiv)"
      ps aux | grep kobrax_moonraker | grep -v grep
    else
      echo "Bridge nicht aktiv"
    fi
    ;;
  log)
    tail -${2:-20} "$LOGFILE"
    ;;
  *)
    echo "Usage: $0 {start|stop|restart|status|log [N]}"
    exit 1
    ;;
esac
