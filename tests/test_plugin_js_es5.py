"""Guards every plugins/<id>/widgets/<wid>/script.js against non-ES5
syntax. These files run unmodified inside OrcaSlicer's embedded webview
(old, frozen Chromium) - a syntax error there breaks new Function(...)
while parsing, before any try/catch can isolate it. See
PLUGIN_DEVELOPMENT.md's ES5 warning and tools/check_plugin_js_es5.py."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))

from check_plugin_js_es5 import find_violations, REPO_ROOT, WIDGET_GLOB


def test_no_bundled_widget_script_uses_es6_syntax():
    offenders = {}
    for path in sorted(REPO_ROOT.glob(WIDGET_GLOB)):
        violations = find_violations(path)
        if violations:
            offenders[str(path.relative_to(REPO_ROOT))] = violations
    assert offenders == {}


def test_checker_detects_arrow_functions(tmp_path):
    f = tmp_path / "script.js"
    f.write_text("plugin.on('x', (ctx) => { ctx.log(); });", encoding="utf-8")
    assert any("arrow" in v for v in find_violations(f))


def test_checker_detects_const_and_let(tmp_path):
    f = tmp_path / "script.js"
    f.write_text("const a = 1;\nlet b = 2;", encoding="utf-8")
    violations = find_violations(f)
    assert any("const/let" in v for v in violations)


def test_checker_detects_template_literals(tmp_path):
    f = tmp_path / "script.js"
    f.write_text("var s = `hello ${name}`;", encoding="utf-8")
    assert any("template literal" in v for v in find_violations(f))


def test_checker_ignores_backtick_in_a_string_literal(tmp_path):
    f = tmp_path / "script.js"
    f.write_text("var s = 'not a `template`';", encoding="utf-8")
    assert find_violations(f) == []


def test_checker_ignores_keywords_in_comments(tmp_path):
    f = tmp_path / "script.js"
    f.write_text(
        "// const/let/=> mentioned here only as prose, not real syntax\nvar x = 1;",
        encoding="utf-8",
    )
    assert find_violations(f) == []
