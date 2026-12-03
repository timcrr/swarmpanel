#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

if [ "$#" -eq 0 ]; then
  echo "usage: $0 <account-name> [account-name...]" >&2
  exit 2
fi

if ! docker compose version >/dev/null 2>&1; then
  echo "docker compose is required" >&2
  exit 1
fi

PORT="${REFRESHER_NOVNC_PORT:-6080}"
BIND="${REFRESHER_NOVNC_BIND:-127.0.0.1}"

echo "Stopping the refresher daemon to release browser profiles..."
docker compose --profile refresher stop refresher >/dev/null 2>&1 || true

if [ "$BIND" = "0.0.0.0" ]; then
  URL_HOST="<host>"
else
  URL_HOST="$BIND"
fi
echo "Open noVNC: http://${URL_HOST}:${PORT}/vnc.html?autoconnect=1&resize=scale"
if [ "$BIND" = "127.0.0.1" ] || [ "$BIND" = "localhost" ]; then
  echo "For a remote host use: ssh -L ${PORT}:127.0.0.1:${PORT} <user>@<host>"
fi
echo "Log in to VK in the browser window, then close it or press Ctrl+C."

status=0
docker compose --profile refresher run --rm --service-ports \
  -e ENABLE_VNC=true \
  -e HEADLESS=false \
  refresher node src/main.js login "$@" || status=$?

echo
echo "Start the daemon again: docker compose --profile refresher up -d refresher"
exit "$status"
