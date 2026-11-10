#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
source "$ROOT/scripts/env.sh"

fail() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[[ -f .env ]] || fail ".env not found — run ./setup.sh first"
load_env ".env"

[[ -n "${AGENT_TOKEN:-}" ]] || fail "AGENT_TOKEN is empty in .env (paste a VK access token)"

if [[ -z "${PANEL_URL:-}" ]]; then
  PORT="${BIND_ADDR##*:}"
  [[ "$PORT" =~ ^[0-9]+$ ]] || PORT=8080
  PANEL_URL="http://localhost:${PORT}"
fi

export PANEL_URL AGENT_TOKEN
exec cargo run -p swarm-agent
