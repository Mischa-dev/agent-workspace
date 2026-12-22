#!/bin/sh
# Links this computer to {origin}, so the agents installed on it can be
# messaged from there. It needs no administrator rights and writes only under
# ~/.agent-workspace, plus one entry that starts it when you sign in.
#
# Take it off again with:  ~/.agent-workspace/link unlink
set -eu

origin='{origin}'
code="${1:-}"

say() { printf '%s\n' "$*"; }
fail() {
  printf '%s\n' "$*" >&2
  exit 1
}

case "$(uname -s)" in
  Darwin | Linux) ;;
  *) fail "This works on macOS and Linux. On Windows, run it inside WSL." ;;
esac

new_enough() {
  "$1" -c 'import sys, ssl; sys.exit(sys.version_info < (3, 9))' >/dev/null 2>&1
}

# macOS answers a missing Python with a window asking to install developer
# tools, so its own python3 is only tried when those are there.
usable() {
  [ -n "$1" ] || return 1
  if [ "$(uname -s)" = Darwin ] && [ "$1" = /usr/bin/python3 ]; then
    xcode-select -p >/dev/null 2>&1 || return 1
  fi
  new_enough "$1"
}

# The Python an agent already on this computer runs with.
python_of() {
  command -v "$1" >/dev/null 2>&1 || return 0
  sed -n '1s/^#! *\([^ ]*python[^ ]*\).*/\1/p' "$(command -v "$1")" 2>/dev/null || true
}

python=''
for candidate in \
  "$(command -v python3 2>/dev/null || true)" \
  /opt/homebrew/bin/python3 /usr/local/bin/python3 /usr/bin/python3 \
  "$(python_of hermes)"; do
  if usable "$candidate"; then
    python="$candidate"
    break
  fi
done
if [ -z "$python" ] && command -v uv >/dev/null 2>&1; then
  say "Getting Python with uv..."
  uv python install 3.12 >/dev/null 2>&1 || true
  python="$(uv python find 3.12 2>/dev/null || true)"
fi
[ -n "$python" ] || fail "This needs Python 3.9 or newer. Install it (macOS: brew install python, Debian or Ubuntu: sudo apt install python3), then paste the line again."

folder="$HOME/.agent-workspace"
mkdir -p "$folder"
chmod 700 "$folder"
fetched="$folder/.link.$$"
trap 'rm -f "$fetched"' EXIT INT TERM

if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$origin/link.pyz" -o "$fetched" || fail "Couldn't reach $origin. Check the connection, then paste the line again."
else
  wget -qO "$fetched" "$origin/link.pyz" || fail "Couldn't reach $origin. Check the connection, then paste the line again."
fi

"$python" "$fetched" link --origin "$origin" ${code:+--code "$code"}
