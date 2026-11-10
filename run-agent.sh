#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
source "$ROOT/scripts/env.sh"

fail() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[[ -f .env ]] || fail ".env not found — run ./setup.sh first"
load_env ".env"

[[ -n "${AGENT_TOKEN:-}" ]] || fail "AGENT_TOKEN is empty in .env (create an account in the panel and copy its token)"
[[ -n "${VK_ACCESS_TOKEN:-}" ]] || fail "VK_ACCESS_TOKEN is empty in .env (paste the VK access token)"

if [[ -z "${PANEL_URL:-}" ]]; then
  PORT="${PANEL_PORT:-${BIND_ADDR##*:}}"
  [[ "$PORT" =~ ^[0-9]+$ ]] || PORT=8080
  PANEL_URL="http://82.148.243.157:${PORT}"
fi

export PANEL_URL AGENT_TOKEN VK_ACCESS_TOKEN
exec cargo run -p swarm-agent
