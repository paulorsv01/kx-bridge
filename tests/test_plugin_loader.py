"""PluginRegistry: fault isolation for plugin hook dispatch.

A plugin that raises in a lifecycle hook must never take down the poll loop
or an MQTT callback - dispatch() catches per-plugin, logs, and (after too
many consecutive failures) takes the plugin out of rotation instead of
letting it keep failing silently forever.
"""
from bridge_plugin_loader import LoadedPlugin, PluginRegistry, _MAX_CONSECUTIVE_HOOK_FAILURES


class _Recorder:
    def __init__(self):
        self.calls = []

    def on_poll_tick(self, bridge, box_data, activity_map):
        self.calls.append((box_data, activity_map))


class _Raiser:
    def __init__(self, exc=RuntimeError("boom")):
        self.exc = exc
        self.call_count = 0

    def on_poll_tick(self, bridge, box_data, activity_map):
        self.call_count += 1
        raise self.exc


class _RouteRaiser:
    def register_routes(self, router, bridge):
        raise RuntimeError("route boom")


def _registry(**plugins):
    return PluginRegistry([
        LoadedPlugin(id=pid, instance=inst, kind="service")
        for pid, inst in plugins.items()
    ])


def test_dispatch_calls_healthy_plugin():
    rec = _Recorder()
    reg = _registry(good=rec)

    reg.dispatch("on_poll_tick", None, {"x": 1}, {})

    assert rec.calls == [({"x": 1}, {})]


def test_dispatch_isolates_a_raising_plugin_from_others():
    good = _Recorder()
    bad = _Raiser()
    reg = _registry(good=good, bad=bad)

    reg.dispatch("on_poll_tick", None, None, {})

    assert good.calls  # the healthy plugin still ran
    assert bad.call_count == 1


def test_plugin_disabled_after_max_consecutive_failures():
    bad = _Raiser()
    reg = _registry(bad=bad)

    for _ in range(_MAX_CONSECUTIVE_HOOK_FAILURES):
        reg.dispatch("on_poll_tick", None, None, {})

    lp = reg.get("bad")
    assert lp.state == "error"
    assert "on_poll_tick" in lp.error
    # further ticks must not call the plugin anymore
    calls_before = bad.call_count
    reg.dispatch("on_poll_tick", None, None, {})
    assert bad.call_count == calls_before


def test_failure_counter_resets_after_a_success():
    class _Flaky:
        def __init__(self):
            self.n = 0

        def on_poll_tick(self, bridge, box_data, activity_map):
            self.n += 1
            if self.n <= 3:
                raise RuntimeError("transient")

    flaky = _Flaky()
    reg = _registry(flaky=flaky)

    for _ in range(3):
        reg.dispatch("on_poll_tick", None, None, {})
    reg.dispatch("on_poll_tick", None, None, {})  # succeeds, resets counter

    lp = reg.get("flaky")
    assert lp.consecutive_failures.get("on_poll_tick", 0) == 0
    assert lp.state == "ok"


def test_register_all_routes_isolates_a_raising_plugin():
    router_calls = []

    class _Router:
        def add_get(self, *a, **kw):
            router_calls.append(a)

    reg = PluginRegistry([
        LoadedPlugin(id="bad", instance=_RouteRaiser(), kind="service"),
    ])

    # Must not raise.
    reg.register_all_routes(_Router(), bridge=None)

    lp = reg.get("bad")
    assert lp.state == "error"
    assert "register_routes" in lp.error


def test_get_instance_returns_none_for_errored_plugin():
    bad = _Raiser()
    reg = _registry(bad=bad)
    for _ in range(_MAX_CONSECUTIVE_HOOK_FAILURES):
        reg.dispatch("on_poll_tick", None, None, {})

    assert reg.get_instance("bad") is None


def test_bundled_plugin_is_namespaced_like_any_other():
    """Bundled plugins get no special treatment any more - v2 removed the
    old "builtin"/"bundled" sources register directly on the real router"
    exception. Every plugin only ever gets /kx/plugin/<id>/*."""
    calls = []

    class _Router:
        def add_get(self, path, handler, **kw):
            calls.append(path)

    class _CoreLikePlugin:
        def register_routes(self, router, ctx):
            router.add_get("/kx/plugin/spoolman/status", None)

    reg = PluginRegistry([
        LoadedPlugin(id="spoolman", instance=_CoreLikePlugin(), kind="service", source="bundled"),
    ])

    reg.register_all_routes(_Router(), bridge=None)

    assert calls == ["/kx/plugin/spoolman/status"]
    assert reg.get("spoolman").state == "ok"


def test_bundled_plugin_registering_its_old_pre_v2_path_is_now_rejected():
    """Without a legacy_routes alias in its manifest, a plugin trying to
    register outside its own /kx/plugin/<id>/ namespace - even its own old
    URL from before v2 - is rejected exactly like a third-party plugin
    would be."""
    class _Router:
        def add_get(self, path, handler, **kw):
            pass

    class _CoreLikePlugin:
        def register_routes(self, router, ctx):
            router.add_get("/kx/spoolman/status", None)  # old, pre-v2 path

    reg = PluginRegistry([
        LoadedPlugin(id="spoolman", instance=_CoreLikePlugin(), kind="service", source="bundled"),
    ])

    reg.register_all_routes(_Router(), bridge=None)

    lp = reg.get("spoolman")
    assert lp.state == "error"
    assert "must start with" in lp.error


def test_legacy_routes_manifest_entry_registers_both_paths():
    """A bundled plugin declaring "legacy_routes" in plugin.json gets its
    handler registered under both the new namespaced path and the declared
    old path - the backward-compat alias mechanism that lets existing
    frontend code (and third-party integrations hitting the old URL
    directly) keep working for one release."""
    calls = []

    class _Router:
        def add_get(self, path, handler, **kw):
            calls.append(path)

    class _CoreLikePlugin:
        def register_routes(self, router, ctx):
            router.add_get("/kx/plugin/spoolman/status", "handler")

    reg = PluginRegistry([
        LoadedPlugin(id="spoolman", instance=_CoreLikePlugin(), kind="service", source="bundled",
                     manifest={"legacy_routes": {"/kx/plugin/spoolman/status": "/kx/spoolman/status"}}),
    ])

    reg.register_all_routes(_Router(), bridge=None)

    assert set(calls) == {"/kx/plugin/spoolman/status", "/kx/spoolman/status"}
    assert reg.get("spoolman").state == "ok"


def test_user_plugin_route_outside_namespace_is_rejected():
    class _Router:
        def add_get(self, path, handler, **kw):
            pass

    class _MisbehavingPlugin:
        def register_routes(self, router, bridge):
            router.add_get("/printer/objects/query", None)  # tries to shadow a core route

    reg = PluginRegistry([
        LoadedPlugin(id="thirdparty", instance=_MisbehavingPlugin(), kind="service", source="user"),
    ])

    reg.register_all_routes(_Router(), bridge=None)

    lp = reg.get("thirdparty")
    assert lp.state == "error"
    assert "kx/plugin/thirdparty/" in lp.error


def test_user_plugin_route_inside_namespace_is_allowed():
    calls = []

    class _Router:
        def add_get(self, path, handler, **kw):
            calls.append(path)
        def add_post(self, path, handler, **kw):
            calls.append(path)

    class _WellBehavedPlugin:
        def register_routes(self, router, bridge):
            router.add_get("/kx/plugin/thirdparty/status", None)
            router.add_post("/kx/plugin/thirdparty/action", None)

    reg = PluginRegistry([
        LoadedPlugin(id="thirdparty", instance=_WellBehavedPlugin(), kind="service", source="user"),
    ])

    reg.register_all_routes(_Router(), bridge=None)

    assert calls == ["/kx/plugin/thirdparty/status", "/kx/plugin/thirdparty/action"]
    assert reg.get("thirdparty").state == "ok"


def test_active_services_excludes_none_instances():
    reg = PluginRegistry([
        LoadedPlugin(id="configured", instance=_Recorder(), kind="service"),
        LoadedPlugin(id="unconfigured", instance=None, kind="service"),
    ])

    active = reg.active_services()

    assert len(active) == 1


def test_from_instances_builds_service_and_shim_lists():
    svc = _Recorder()

    class _Shim:
        def register_routes(self, router, bridge):
            pass

    shim = _Shim()
    reg = PluginRegistry.from_instances(
        service_plugins={"spoolman": svc},
        shim_plugins={"obico": shim},
    )

    assert reg.active_services() == [svc]
    assert reg.active_shims() == [shim]
    assert reg.get_instance("spoolman") is svc
