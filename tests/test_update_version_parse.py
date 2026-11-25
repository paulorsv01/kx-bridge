"""Version ordering for the update check, incl. release candidates.

_parse_version used to drop everything after the first '-', so 1.0.0-rc1 and
1.0.0 compared equal: a user on the release candidate was never offered the
final release. The release candidate is published as a normal (non-prerelease)
Gitea release, so the stable update check has to rank it correctly.
"""
from unittest.mock import AsyncMock, MagicMock, patch

import pytest

from kobrax_moonraker_bridge import KobraXBridge

P = KobraXBridge._parse_version


@pytest.mark.parametrize("lower, higher", [
    ("0.9.29", "1.0.0-rc1"),
    ("0.9.29", "v1.0.0-rc1"),
    ("1.0.0-rc1", "1.0.0-rc2"),
    ("1.0.0-rc2", "1.0.0-rc10"),      # numeric, not alphabetical
    ("1.0.0-rc2", "1.0.0"),
    ("1.0.0-beta3", "1.0.0-rc1"),
    ("1.0.0-alpha1", "1.0.0-beta1"),
    ("1.0.0", "1.0.1"),
    ("1.0.0-rc1", "1.0.1-rc1"),
    ("0.9.9", "0.9.10"),
    ("0.9.27", "0.9.29"),
])
def test_ordering(lower, higher):
    assert P(lower) < P(higher)
    assert not P(higher) < P(lower)


@pytest.mark.parametrize("a, b", [
    ("v1.0.0", "1.0.0"),
    ("1.0", "1.0.0"),
    ("1.0.0-RC1", "1.0.0-rc1"),
    ("v1.0.0-rc1", "1.0.0-rc1"),
    ("1.0.0rc1", "1.0.0-rc1"),        # PEP 440 spelling
    ("1.0-rc1", "1.0.0-rc1"),
    ("1.0.0-rc.1", "1.0.0-rc1"),
])
def test_equivalent_spellings(a, b):
    assert P(a) == P(b)


def test_garbage_is_lowest():
    assert P("unknown") < P("0.0.1")
    assert P("") < P("0.0.1")
    assert P(None) < P("0.0.1")


def _releases(payload):
    resp = MagicMock()
    resp.status = 200
    resp.json = AsyncMock(return_value=payload)
    ctx = MagicMock()
    ctx.__aenter__ = AsyncMock(return_value=resp)
    ctx.__aexit__ = AsyncMock(return_value=False)
    return ctx


async def _check(client, current, releases):
    c, bridge = client
    bridge._read_version = lambda: current
    with patch("aiohttp.ClientSession.get", return_value=_releases(releases)):
        resp = await c.get("/api/update/check")
        return resp.status, await resp.json()


@pytest.mark.asyncio
async def test_stable_user_is_offered_the_release_candidate_published_as_stable(client):
    releases = [{"tag_name": "v1.0.0-rc1", "prerelease": False, "body": "rc1"},
                {"tag_name": "v0.9.29", "prerelease": False}]
    status, data = await _check(client, "0.9.29", releases)
    assert status == 200 and data["update_available"] is True and data["latest"] == "1.0.0-rc1"


@pytest.mark.asyncio
async def test_rc_user_is_offered_the_final_release(client):
    releases = [{"tag_name": "v1.0.0", "prerelease": False}, {"tag_name": "v1.0.0-rc1", "prerelease": False}]
    status, data = await _check(client, "1.0.0-rc1", releases)
    assert status == 200 and data["update_available"] is True and data["latest"] == "1.0.0"


@pytest.mark.asyncio
async def test_rc_user_on_the_newest_rc_has_no_update(client):
    releases = [{"tag_name": "v1.0.0-rc1", "prerelease": False}, {"tag_name": "v0.9.29", "prerelease": False}]
    status, data = await _check(client, "1.0.0-rc1", releases)
    assert status == 200 and data["update_available"] is False


@pytest.mark.asyncio
async def test_prerelease_flagged_release_is_ignored_by_stable_channel(client):
    releases = [{"tag_name": "v1.0.0-rc2", "prerelease": True}, {"tag_name": "v0.9.29", "prerelease": False}]
    status, data = await _check(client, "0.9.29", releases)
    assert status == 200 and data["update_available"] is False and data["latest"] == "0.9.29"
