#!/usr/bin/env bash
# Checks a running kx-bridge service whose tokens are in /etc/kx-bridge.
set -euo pipefail
ui=http://127.0.0.1:7125
mcp=http://127.0.0.1:7126
as_ui="Authorization: Bearer $(cat /etc/kx-bridge/ui-token)"
as_mcp="Authorization: Bearer $(cat /etc/kx-bridge/mcp-token)"

status() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
expect() {
  local wanted=$1
  shift
  local got
  got=$(status "$@")
  [[ $got == "$wanted" ]] || { echo "expected $wanted, got $got: ${*: -1}" >&2; exit 1; }
}

curl -sf "$ui/" | grep 'id="root"' >/dev/null
expect 401 "$ui/api/v2/printer"
expect 403 -H "$as_ui" "$mcp/api/v2/printer"
expect 404 -H "$as_mcp" "$mcp/api/v2/system"
curl -sf -H "$as_mcp" "$mcp/api/v2/printer" | jq -e '.link.status != "online"' >/dev/null

# A 10 mm cube, as text STL.
python='
v = [(x, y, z) for x in (0, 10) for y in (0, 10) for z in (0, 10)]
quads = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
print("solid cube")
for a, b, c, d in quads:
    for corners in ((a, b, c), (a, c, d)):
        print("facet normal 0 0 0\nouter loop")
        for i in corners:
            print("vertex %d %d %d" % v[i])
        print("endloop\nendfacet")
print("endsolid cube")'
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 -c "$python" > "$work/cube.stl"
file=$(curl -sf -H "$as_ui" -F "file=@$work/cube.stl" "$ui/api/v2/files" | jq -r .id)
job=$(curl -sf -H "$as_ui" --json "{\"file_id\": \"$file\", \"materials\": [{\"material\": \"PLA\"}]}" "$ui/api/v2/jobs" | jq -r .id)
for _ in $(seq 120); do
  answer=$(curl -sf -H "$as_ui" "$ui/api/v2/jobs/$job")
  [[ $(jq -r .status <<<"$answer") == slicing ]] || break
  sleep 1
done
jq -e '.status == "ready" and .slice.total_grams > 0' <<<"$answer" >/dev/null || { echo "$answer" >&2; exit 1; }
jq -r '"sliced: \(.slice.estimated_duration_s) s, \(.slice.total_grams) g"' <<<"$answer"
