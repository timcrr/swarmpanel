#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
source "$ROOT/scripts/env.sh"

log()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
fail() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<'USAGE'
Usage: ./setup.sh [--stack] [--agent]

  (no flags)  Start MongoDB, install/build the frontend and check/build Rust.
  --stack     Build and start the full Docker stack (Mongo + server + web).
  --agent     After setup, start the swarm agent using AGENT_TOKEN from .env.
USAGE
}

RUN_AGENT=0
STACK=0
for arg in "$@"; do
  case "$arg" in
    --agent) RUN_AGENT=1 ;;
    --stack) STACK=1 ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown option: $arg (use --help)" ;;
  esac
done

if [[ ! -f .env ]]; then
  [[ -f .env.example ]] || fail "missing .env and .env.example"
  cp .env.example .env
  log "Created .env from .env.example — edit it before exposing the panel."
fi
load_env ".env"

MONGO_USER="${MONGO_USER:-admin}"
MONGO_PASSWORD="${MONGO_PASSWORD:-secureadmin}"
MONGO_CONTAINER="${MONGO_CONTAINER:-swarmpanel-mongodb}"
MONGO_IMAGE="${MONGO_IMAGE:-mongodb/mongodb-community-server:9.0-ubuntu2204-slim}"
MONGO_VOLUME="${MONGO_VOLUME:-mongo_data}"
MONGO_PORT="${MONGO_PORT:-27017}"
export MONGO_CONTAINER MONGO_IMAGE MONGO_VOLUME MONGO_PORT

need() {
  command -v "$1" >/dev/null 2>&1 || fail "missing required command: $1"
}

log "Checking prerequisites"
need docker
need cargo
need npm
docker info >/dev/null 2>&1 || fail "Docker daemon is not running"
docker compose version >/dev/null 2>&1 || fail "docker compose is not available"

# ---------------------------------------------------------------- MongoDB
# A container created by older versions with `docker run --name mongodb`
# would hold port 27017. Stop it first (its data is preserved).
if [[ "$MONGO_CONTAINER" != "mongodb" ]] \
  && docker inspect mongodb >/dev/null 2>&1 \
  && [[ "$(docker inspect -f '{{.State.Running}}' mongodb 2>/dev/null || true)" == "true" ]]; then
  fail "legacy container 'mongodb' is using port ${MONGO_PORT}. Stop it with: docker stop mongodb"
fi

log "Starting MongoDB with docker compose"
docker compose up -d mongo

log "Waiting for MongoDB..."
ready=0
for _ in $(seq 1 60); do
  if docker compose exec -T mongo mongosh --quiet --eval 'db.adminCommand({ ping: 1 })' >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 1
done
[[ "$ready" == 1 ]] || fail "MongoDB did not become ready"

mongo_auth_ok() {
  docker compose exec -T mongo mongosh --quiet \
    -u "$MONGO_USER" -p "$MONGO_PASSWORD" --authenticationDatabase admin \
    --eval 'db.adminCommand({ ping: 1 })' >/dev/null 2>&1
}

if mongo_auth_ok; then
  log "MongoDB authentication OK (user: $MONGO_USER)"
else
  log "Creating MongoDB admin user: $MONGO_USER"
  escape_js() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'; }
  USER_ESC="$(escape_js "$MONGO_USER")"
  PASS_ESC="$(escape_js "$MONGO_PASSWORD")"
  docker compose exec -T mongo mongosh --quiet >/dev/null 2>&1 <<JS || true
try {
  db.getSiblingDB("admin").createUser({
    user: "$USER_ESC",
    pwd: "$PASS_ESC",
    roles: [{ role: "root", db: "admin" }]
  });
} catch (e) {}
JS
  if ! mongo_auth_ok; then
    fail "MongoDB authentication failed. Check MONGO_USER/MONGO_PASSWORD in .env"
  fi
  log "MongoDB authentication OK (user: $MONGO_USER)"
fi

# ---------------------------------------------------------------- Docker stack
if [[ "$STACK" == 1 ]]; then
  log "Building and starting the Docker stack"
  docker compose up -d --build

  PORT="${PANEL_PORT:-${BIND_ADDR##*:}}"
  [[ "$PORT" =~ ^[0-9]+$ ]] || PORT=8080

  echo
  log "Stack is running"
  echo "  Panel   : http://localhost:${PORT}"
  echo "  Logs    : docker compose logs -f"
  echo "  Stop    : docker compose down"

  if [[ "$RUN_AGENT" == 1 ]]; then
    echo
    log "Starting agent (Ctrl+C to stop)"
    exec "$ROOT/run-agent.sh"
  fi
  exit 0
fi

# ---------------------------------------------------------------- Frontend
log "Installing frontend dependencies"
(cd web && npm install)

log "Building frontend"
(cd web && npm run build)

# ---------------------------------------------------------------- Rust
log "Checking Rust workspace"
cargo check --workspace

log "Running Rust tests"
cargo test --workspace

log "Building binaries"
cargo build --workspace

# ---------------------------------------------------------------- Summary
PORT="${BIND_ADDR##*:}"
[[ "$PORT" =~ ^[0-9]+$ ]] || PORT=8080

echo
log "Setup complete"
echo "  MongoDB : localhost:${MONGO_PORT} (user: ${MONGO_USER})"
echo "  Panel   : http://localhost:${PORT} (login: ${ADMIN_USERNAME:-admin}, password from .env)"
echo "  Server  : cargo run -p swarm-server"
echo "  Stack   : docker compose up -d --build"
echo "  Agent   : ./run-agent.sh"

if [[ -n "${AGENT_TOKEN:-}" && -n "${VK_ACCESS_TOKEN:-}" ]]; then
  echo "  Agent credentials found in .env"
else
  warn "Set AGENT_TOKEN (generated in the panel) and VK_ACCESS_TOKEN (VK) in .env before ./run-agent.sh."
fi

if [[ "$RUN_AGENT" == 1 ]]; then
  echo
  log "Starting agent (Ctrl+C to stop)"
  exec "$ROOT/run-agent.sh"
fi
