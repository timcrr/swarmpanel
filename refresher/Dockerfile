FROM mcr.microsoft.com/playwright:v1.65.1-noble

WORKDIR /app

ENV PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    HEADLESS=true \
    ACCOUNTS_FILE=/config/accounts.json \
    PROFILES_DIR=/profiles

COPY package.json package-lock.json ./
RUN npm ci

COPY src ./src

CMD ["node", "src/main.js", "daemon"]
