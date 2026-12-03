FROM mcr.microsoft.com/playwright:v1.65.1-noble

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        xvfb \
        x11-utils \
        x11vnc \
        novnc \
        websockify \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

ENV PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    HEADLESS=true \
    ACCOUNTS_FILE=/config/accounts.json \
    PROFILES_DIR=/profiles \
    DISPLAY=:99 \
    ENABLE_VNC=false \
    VNC_PORT=5900 \
    NOVNC_PORT=6080 \
    VNC_GEOMETRY=1280x900x24

COPY package.json package-lock.json ./
RUN npm ci

COPY src ./src
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN chmod +x /usr/local/bin/docker-entrypoint.sh

ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
CMD ["node", "src/main.js", "daemon"]
