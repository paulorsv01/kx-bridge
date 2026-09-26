#!/usr/bin/env python3
"""check_plugin_js_es5.py - guards plugin widget JS against non-ES5 syntax.

Every plugins/<id>/widgets/<wid>/script.js runs unmodified inside
OrcaSlicer's embedded webview (an old, frozen Chromium with no modern
syntax support - see PLUGIN_DEVELOPMENT.md's ES5 warning). A syntax error
there doesn't just break the console: new Function(...) throws while
PARSING, before any try/catch in the loader can catch it, which can take
down the whole OrcaSlicer device page.

This is a cheap heuristic grep, not a real JS parser: it strips string/
template literals and comments first, then flags arrow functions,
const/let, and any remaining backtick (a leftover template literal).
False negatives are possible for exotic formatting; false positives are
not expected for the plugin scripts this project ships. Run directly
(exit 1 on violations) or import `find_violations`.
"""
import re
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
WIDGET_GLOB = "plugins/*/widgets/*/script.js"

_LINE_COMMENT = re.compile(r"//.*$", re.MULTILINE)
_BLOCK_COMMENT = re.compile(r"/\*.*?\*/", re.DOTALL)
_STRING_LITERAL = re.compile(r"'(?:\\.|[^'\\])*'|\"(?:\\.|[^\"\\])*\"")
_TEMPLATE_LITERAL = re.compile(r"`(?:\\.|[^`\\])*`")

_ARROW_FN = re.compile(r"=>")
_CONST_LET = re.compile(r"(?<![a-zA-Z0-9_$.])(const|let)\s")


def _strip_noise(src: str) -> str:
    """Removes comments and string/template literals so keywords inside
    them (e.g. a comment mentioning "const" as prose) don't false-positive
    - but leaves template-literal backticks as a literal `\x00` marker so a
    genuine template literal still trips the final backtick check."""
    src = _BLOCK_COMMENT.sub("", src)
    src = _LINE_COMMENT.sub("", src)
    src = _STRING_LITERAL.sub("''", src)
    # Replace each template literal with a single backtick marker, so the
    # backtick check below still fires (that's the actual ES5 violation
    # this pass exists to catch), without the fenced expression tripping
    # arrow-function/const-let false positives via ${...} contents.
    src = _TEMPLATE_LITERAL.sub("`", src)
    return src


def find_violations(path: Path) -> list[str]:
    src = path.read_text(encoding="utf-8")
    clean = _strip_noise(src)
    violations = []
    if _ARROW_FN.search(clean):
        violations.append("arrow function (=>)")
    if _CONST_LET.search(clean):
        violations.append("const/let (use var)")
    if "`" in clean:
        violations.append("template literal (`...`)")
    return violations


def main() -> int:
    failed = False
    for path in sorted(REPO_ROOT.glob(WIDGET_GLOB)):
        violations = find_violations(path)
        if violations:
            failed = True
            rel = path.relative_to(REPO_ROOT)
            for v in violations:
                print(f"{rel}: {v}", file=sys.stderr)
    if failed:
        print(
            "\nOrcaSlicer's embedded webview cannot parse this syntax - "
            "see PLUGIN_DEVELOPMENT.md's ES5 warning.",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
