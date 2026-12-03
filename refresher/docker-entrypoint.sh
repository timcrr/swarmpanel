#!/usr/bin/env bash
set -euo pipefail

if [ "${ENABLE_VNC:-false}" = "true" ]; then
  export DISPLAY="${DISPLAY:-:99}"
  VNC_GEOMETRY="${VNC_GEOMETRY:-1280x900x24}"
  VNC_PORT="${VNC_PORT:-5900}"
  NOVNC_PORT="${NOVNC_PORT:-6080}"

  for tool in Xvfb x11vnc websockify xdpyinfo; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      echo "missing $tool; rebuild the refresher image with Xvfb/noVNC support" >&2
      exit 1
    fi
  done

  display_num="${DISPLAY#:}"
  display_num="${display_num%%.*}"
  rm -f "/tmp/.X${display_num}-lock"

  Xvfb "$DISPLAY" -screen 0 "$VNC_GEOMETRY" -nolisten tcp -ac &
  XVFB_PID=$!

  for _ in $(seq 1 50); do
    if xdpyinfo -display "$DISPLAY" >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done

  AUTH_ARGS=(-nopw)
  if [ -n "${VNC_PASSWORD:-}" ]; then
    auth_dir="${HOME:-/root}/.vnc"
    mkdir -p "$auth_dir"
    x11vnc -storepasswd "$VNC_PASSWORD" "$auth_dir/passwd" >/dev/null
    chmod 600 "$auth_dir/passwd"
    AUTH_ARGS=(-rfbauth "$auth_dir/passwd")
  fi

  x11vnc -display "$DISPLAY" -localhost -forever -shared -rfbport "$VNC_PORT" \
    -quiet "${AUTH_ARGS[@]}" &
  X11VNC_PID=$!

  if [ -d /usr/share/novnc ]; then
    cat >/usr/share/novnc/index.html <<'HTML'
<!doctype html>
<meta http-equiv="refresh" content="0; url=vnc.html?autoconnect=1&resize=scale">
HTML
  fi

  websockify --web=/usr/share/novnc "0.0.0.0:${NOVNC_PORT}" "127.0.0.1:${VNC_PORT}" &
  WEBSOCKIFY_PID=$!

  echo "noVNC: http://<host>:${NOVNC_PORT}/vnc.html?autoconnect=1&resize=scale"
  if [ -n "${VNC_PASSWORD:-}" ]; then
    echo "VNC password: enabled"
  else
    echo "VNC password: disabled (expose only on localhost or through an SSH tunnel)"
  fi

  cleanup() {
    kill "$WEBSOCKIFY_PID" "$X11VNC_PID" "$XVFB_PID" 2>/dev/null || true
    wait 2>/dev/null || true
  }
  trap cleanup EXIT INT TERM
fi

exec "$@"
