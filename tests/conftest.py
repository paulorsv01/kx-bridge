"""
Shared fixtures für KX-Bridge Tests.
Startet die Bridge in-process mit einem Mock-MQTT-Client (kein Drucker nötig).
"""
import sys, types, argparse, tempfile, pytest, pytest_asyncio
from unittest.mock import MagicMock
from aiohttp.test_utils import TestClient, TestServer

# ── Pfad ──────────────────────────────────────────────────────────────────────
# Flat repo layout (no bridge/ subfolder anymore) — point at the repo root.
sys.path.insert(0, str(__import__("pathlib").Path(__file__).parent.parent))

# ── env_loader mocken (keine .env nötig) ──────────────────────────────────────
env_mod = types.ModuleType("env_loader")
env_mod.PRINTER_IP = ""
env_mod.MQTT_PORT  = 9883
env_mod.USERNAME   = ""
env_mod.PASSWORD   = ""
env_mod.MODE_ID    = "20030"
env_mod.DEVICE_ID  = ""
sys.modules["env_loader"] = env_mod

# ── Bridge + App importieren ───────────────────────────────────────────────────
from kobrax_moonraker_bridge import KobraXBridge, build_app  # noqa: E402


def make_mock_client():
    """Minimaler Mock-MQTT-Client — keine Verbindung, keine Threads."""
    c = MagicMock()
    c.callbacks = {}
    c.connected = False
    return c


def make_args(**overrides):
    args = argparse.Namespace(
        printer_ip  = "",
        mqtt_port   = 9883,
        username    = "",
        password    = "",
        mode_id     = "20030",
        device_id   = "",
        host        = "127.0.0.1",
        port        = 7125,
        data_dir    = tempfile.mkdtemp(prefix="kxtest-"),
    )
    for k, v in overrides.items():
        setattr(args, k, v)
    return args


def _sandbox_cfg_path():
    """A config.ini path under a fresh tmpdir, never the real
    config/config.ini - plugin discovery (KobraXBridge.__init__) reads
    config.ini before any test gets a chance to patch _find_config_path on
    an existing instance, so this has to go through the constructor's
    cfg_path override instead. Without this, tests picked up whatever a
    developer's own local config/config.ini happens to contain (e.g. a
    kxgauge mapping changed during manual live-testing), making test
    results depend on the machine they run on."""
    import pathlib
    return pathlib.Path(tempfile.mkdtemp(prefix="kxtest-cfg-")) / "config.ini"


@pytest_asyncio.fixture
async def client():
    """TestClient mit frischer Bridge-Instanz, ohne MQTT-Verbindung."""
    mock_client = make_mock_client()
    bridge = KobraXBridge(mock_client, args=make_args(), cfg_path=_sandbox_cfg_path())
    app = build_app(bridge)
    async with TestClient(TestServer(app)) as c:
        yield c, bridge


@pytest_asyncio.fixture
async def client_configured():
    """TestClient mit bereits konfigurierten Zugangsdaten."""
    mock_client = make_mock_client()
    args = make_args(printer_ip="192.168.1.100", device_id="abc123deadbeef")
    bridge = KobraXBridge(mock_client, args=args, cfg_path=_sandbox_cfg_path())
    app = build_app(bridge)
    async with TestClient(TestServer(app)) as c:
        yield c, bridge
