import fs from 'node:fs/promises';
import fsSync from 'node:fs';
import path from 'node:path';
import readline from 'node:readline/promises';
import { chromium } from 'playwright';

function loadEnvFiles() {
  const candidates = [
    path.resolve(process.cwd(), '.env'),
    path.resolve(process.cwd(), '..', '.env')
  ];
  for (const file of candidates) {
    if (!fsSync.existsSync(file)) continue;
    for (const line of fsSync.readFileSync(file, 'utf8').split('\n')) {
      const trimmed = line.trim();
      if (!trimmed || trimmed.startsWith('#') || !trimmed.includes('=')) continue;
      const index = trimmed.indexOf('=');
      const key = trimmed.slice(0, index).trim();
      let value = trimmed.slice(index + 1).trim();
      if (
        (value.startsWith('"') && value.endsWith('"')) ||
        (value.startsWith("'") && value.endsWith("'"))
      ) {
        value = value.slice(1, -1);
      }
      if (key && !(key in process.env)) process.env[key] = value;
    }
  }
}

loadEnvFiles();

const PANEL_URL = (process.env.PANEL_URL || 'http://localhost:8080').replace(/\/+$/, '');
const PANEL_USERNAME = process.env.PANEL_USERNAME || process.env.ADMIN_USERNAME || 'admin';
const PANEL_PASSWORD = process.env.PANEL_PASSWORD || process.env.ADMIN_PASSWORD || 'secureadmin';
const ACCOUNTS_FILE = process.env.ACCOUNTS_FILE || path.resolve('accounts.json');
const ACCOUNTS_LIST =
  process.env.ACCOUNTS_LIST || path.resolve(path.dirname(ACCOUNTS_FILE), 'accounts.txt');
const PROFILES_DIR = process.env.PROFILES_DIR || path.resolve('profiles');
const VK_API_BASE = process.env.VK_API_BASE || 'https://api.vk.com/method';
const VK_API_VERSION = process.env.VK_API_VERSION || '5.199';
const DEFAULT_SCOPE = process.env.VK_SCOPE || 'wall,photos,video,groups,offline';
const DEFAULT_CLIENT_ID = process.env.VK_CLIENT_ID || '';
const DEFAULT_AUTHORIZE_URL = process.env.VK_AUTHORIZE_URL || '';

const REFRESH_INTERVAL_SECS = Number(process.env.REFRESH_INTERVAL_SECS || 3600);
const REFRESH_BEFORE_SECS = Number(process.env.REFRESH_BEFORE_SECS || 21600);
const INITIAL_DELAY_SECS = Number(process.env.INITIAL_DELAY_SECS || 30);
const REFRESH_TIMEOUT_SECS = Number(process.env.REFRESH_TIMEOUT_SECS || 180);
const LOGIN_TIMEOUT_SECS = Number(process.env.LOGIN_TIMEOUT_SECS || 900);
const ACCOUNT_MIN_DELAY_SECS = Math.max(
  0,
  Number.isFinite(Number(process.env.ACCOUNT_MIN_DELAY_SECS))
    ? Number(process.env.ACCOUNT_MIN_DELAY_SECS)
    : 30
);
const ACCOUNT_MAX_DELAY_SECS = Math.max(
  ACCOUNT_MIN_DELAY_SECS,
  Number.isFinite(Number(process.env.ACCOUNT_MAX_DELAY_SECS))
    ? Number(process.env.ACCOUNT_MAX_DELAY_SECS)
    : 90
);
const JOIN_POLL_SECS = Math.max(1, Number(process.env.JOIN_POLL_SECS || 5));
const JOIN_TIMEOUT_SECS = Math.max(10, Number(process.env.JOIN_TIMEOUT_SECS || 180));
const JOIN_WORKER_ENABLED = process.env.JOIN_WORKER_ENABLED !== 'false';

function joinHeadless() {
  const value = String(process.env.JOIN_HEADLESS || '').toLowerCase();
  if (value === 'true' || value === '1') return true;
  if (value === 'false' || value === '0') return false;
  return process.env.HEADLESS === 'true';
}
const LOGIN_START_URL = process.env.LOGIN_START_URL || 'https://vk.com/';
const USER_AGENT = process.env.USER_AGENT || '';
const IGNORE_HTTPS_ERRORS = ['1', 'true', 'yes'].includes(
  String(process.env.IGNORE_HTTPS_ERRORS || '').toLowerCase()
);
const PROXY_SERVER = process.env.PROXY_SERVER || process.env.HTTPS_PROXY || process.env.ALL_PROXY || '';
const PROXY_USERNAME = process.env.PROXY_USERNAME || '';
const PROXY_PASSWORD = process.env.PROXY_PASSWORD || '';
const BROWSER_CHANNEL = process.env.BROWSER_CHANNEL || '';
const EXTRA_ARGS = (process.env.CHROMIUM_ARGS || '').split(/\s+/).filter(Boolean);
const REWRITE_REDIRECT = process.env.VK_AUTH_REWRITE_REDIRECT === 'true';
const NO_SANDBOX = ['1', 'true', 'yes'].includes(
  String(process.env.NO_SANDBOX || '').toLowerCase()
);

function log(...args) {
  console.log(new Date().toISOString(), ...args);
}

function isVkHost(url) {
  try {
    const host = new URL(url).hostname;
    if (/^(st\d*-|st\.|r3-test\.)/.test(host)) return false;
    return /(^|\.)(vk\.com|vk\.ru|vk\.me|userapi\.com|mycdn\.me|vkid\.ru)$/.test(host);
  } catch {
    return false;
  }
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function pauseBetweenAccounts() {
  const min = ACCOUNT_MIN_DELAY_SECS;
  const max = ACCOUNT_MAX_DELAY_SECS;
  const span = Math.max(0, max - min);
  const seconds = min + Math.floor(Math.random() * (span + 1));
  if (seconds <= 0) return;
  log(`waiting ${seconds}s before the next account`);
  await sleep(seconds * 1000);
}

function browserLaunchOptions(headless) {
  const proxy = PROXY_SERVER
    ? {
        server: PROXY_SERVER,
        ...(PROXY_USERNAME ? { username: PROXY_USERNAME } : {}),
        ...(PROXY_PASSWORD ? { password: PROXY_PASSWORD } : {})
      }
    : undefined;
  const args = ['--disable-quic', ...EXTRA_ARGS];
  if (NO_SANDBOX) args.push('--no-sandbox');
  return {
    headless,
    locale: 'ru-RU',
    timezoneId: 'Europe/Moscow',
    viewport: { width: 1280, height: 900 },
    ignoreHTTPSErrors: IGNORE_HTTPS_ERRORS,
    args,
    ...(USER_AGENT ? { userAgent: USER_AGENT } : {}),
    ...(BROWSER_CHANNEL ? { channel: BROWSER_CHANNEL } : {}),
    ...(proxy ? { proxy } : {})
  };
}

function logBrowserConfig() {
  if (PROXY_SERVER) {
    log(`using proxy ${PROXY_SERVER.replace(/\/\/.*@/, '//***@')}`);
  }
  if (BROWSER_CHANNEL) log(`browser channel=${BROWSER_CHANNEL}`);
}

let browserChain = Promise.resolve();

function withBrowserLock(task) {
  const result = browserChain.then(task, task);
  browserChain = result.then(
    () => undefined,
    () => undefined
  );
  return result;
}

async function readJsonAccounts() {
  try {
    const raw = await fs.readFile(ACCOUNTS_FILE, 'utf8');
    const parsed = JSON.parse(raw);
    const accounts = Array.isArray(parsed) ? parsed : parsed.accounts;
    if (!Array.isArray(accounts)) {
      throw new Error(`${ACCOUNTS_FILE}: expected an array or { "accounts": [...] }`);
    }
    return accounts.filter((account) => account && account.name);
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
}

async function readListAccounts() {
  try {
    const raw = await fs.readFile(ACCOUNTS_LIST, 'utf8');
    return raw
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && !line.startsWith('#'))
      .map((name) => ({ name, profile: name }));
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
}

async function loadAccounts() {
  const list = await readListAccounts();
  const json = await readJsonAccounts();
  const merged = new Map();
  for (const account of list) merged.set(account.name, account);
  for (const account of json) {
    merged.set(account.name, { ...(merged.get(account.name) || {}), ...account });
  }
  const accounts = [...merged.values()];
  if (accounts.length === 0) {
    throw new Error(
      `no accounts: add names to ${ACCOUNTS_LIST} or entries to ${ACCOUNTS_FILE}`
    );
  }
  return accounts;
}

async function addAccounts(names) {
  const cleaned = names.map((name) => name.trim()).filter(Boolean);
  if (cleaned.length === 0) {
    throw new Error('usage: node src/main.js add <name> [name...]');
  }
  const existing = await readListAccounts();
  const all = [...new Set([...existing.map((account) => account.name), ...cleaned])];
  await fs.mkdir(path.dirname(ACCOUNTS_LIST), { recursive: true });
  await fs.writeFile(ACCOUNTS_LIST, `${all.join('\n')}\n`, 'utf8');
  return all;
}

async function listAccounts() {
  const accounts = await loadAccounts();
  for (const account of accounts) {
    const dir = profileDir(account);
    const exists = fsSync.existsSync(dir);
    log(`${account.name}: profile=${dir} ${exists ? '(exists)' : '(not created)'}`);
  }
}

function profileDir(account) {
  const name = account.profile || account.name;
  if (!name) throw new Error('each account needs "name" or "profile"');
  return path.resolve(PROFILES_DIR, name);
}

function ensureAuthorizeScopes(rawUrl, extraScope) {
  try {
    const parsed = new URL(rawUrl);
    const scopes = new Set();
    const add = (value) => {
      for (const item of String(value || '').split(',')) {
        const scope = item.trim();
        if (scope) scopes.add(scope);
      }
    };
    add(parsed.searchParams.get('scope'));
    add(extraScope);
    // Auto-join for communities needs this scope even if a custom URL omitted it.
    scopes.add('groups');
    parsed.searchParams.set('scope', [...scopes].join(','));
    return parsed.toString();
  } catch {
    return rawUrl;
  }
}

function authorizeUrl(account, sessionDomain) {
  let url;
  if (account.authorize_url) {
    url = account.authorize_url;
  } else if (DEFAULT_AUTHORIZE_URL) {
    url = DEFAULT_AUTHORIZE_URL;
  } else {
    const clientId = account.client_id || DEFAULT_CLIENT_ID;
    if (!clientId) {
      throw new Error(
        `account ${account.name}: set "authorize_url"/"client_id", or VK_AUTHORIZE_URL/VK_CLIENT_ID`
      );
    }
    const params = new URLSearchParams({
      client_id: clientId,
      display: 'page',
      redirect_uri: 'https://oauth.vk.com/blank.html',
      scope: account.scope || DEFAULT_SCOPE,
      response_type: 'token',
      v: VK_API_VERSION,
      revoke: '1'
    });
    url = `https://oauth.vk.com/authorize?${params.toString()}`;
  }

  url = ensureAuthorizeScopes(url, account.scope);

  const mode = process.env.VK_AUTH_DOMAIN || 'auto';
  const useRu = mode === 'vk.ru' || (mode === 'auto' && sessionDomain === 'vk.ru');
  if (!useRu) return url;

  try {
    const parsed = new URL(url);
    if (/(^|\.)vk\.com$/.test(parsed.hostname)) {
      parsed.hostname = parsed.hostname.replace(/vk\.com$/, 'vk.ru');
    }
    const redirect = parsed.searchParams.get('redirect_uri');
    if (redirect) {
      try {
        const target = new URL(redirect);
        if (REWRITE_REDIRECT) {
          if (/(^|\.)vk\.com$/.test(target.hostname)) {
            target.hostname = target.hostname.replace(/vk\.com$/, 'vk.ru');
          }
        } else if (/(^|\.)vk\.ru$/.test(target.hostname)) {
          // Keep the app's registered oauth.vk.com/blank.html redirect so it
          // does not return 405 on oauth.vk.ru.
          target.hostname = target.hostname.replace(/vk\.ru$/, 'vk.com');
        }
        parsed.searchParams.set('redirect_uri', target.toString());
      } catch {
        // keep the original redirect_uri
      }
    }
    return parsed.toString();
  } catch {
    return url;
  }
}

function isTokenPageUrl(urlString) {
  try {
    return new URL(urlString).pathname.endsWith('/blank.html');
  } catch {
    return false;
  }
}

function parseTokenUrl(urlString) {
  let url;
  try {
    url = new URL(urlString);
  } catch {
    return null;
  }
  if (!isTokenPageUrl(urlString)) return null;
  const params = new URLSearchParams(url.hash.replace(/^#/, ''));
  const accessToken = params.get('access_token');
  if (!accessToken) return null;
  const expiresRaw = params.get('expires_in');
  const expiresIn = expiresRaw === null ? undefined : Number(expiresRaw);
  const userId = params.get('user_id');
  return { accessToken, expiresIn, userId };
}

async function panelToken() {
  if (process.env.PANEL_TOKEN) return process.env.PANEL_TOKEN;
  const response = await fetch(`${PANEL_URL}/api/auth/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: PANEL_USERNAME, password: PANEL_PASSWORD })
  });
  if (!response.ok) throw new Error(`panel login failed: HTTP ${response.status}`);
  const data = await response.json();
  if (!data?.token) throw new Error('panel login returned no token');
  return data.token;
}

async function panelRequest(pathname, token, options = {}) {
  const response = await fetch(`${PANEL_URL}${pathname}`, {
    ...options,
    headers: {
      authorization: `Bearer ${token}`,
      ...(options.body ? { 'content-type': 'application/json' } : {}),
      ...(options.headers || {})
    }
  });
  const text = await response.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!response.ok) {
    throw new Error(
      `panel ${pathname}: HTTP ${response.status} ${
        typeof data === 'string' ? data : JSON.stringify(data)
      }`
    );
  }
  return data;
}

let cachedPanelToken = null;

async function fetchPanel(pathname, options = {}) {
  let token = cachedPanelToken;
  if (!token) {
    token = await panelToken();
    cachedPanelToken = token;
  }
  try {
    return await panelRequest(pathname, token, options);
  } catch (error) {
    if (!String(error.message).includes('HTTP 401')) throw error;
    cachedPanelToken = null;
    token = await panelToken();
    cachedPanelToken = token;
    return await panelRequest(pathname, token, options);
  }
}

async function vkUser(token) {
  const params = new URLSearchParams({
    access_token: token,
    v: VK_API_VERSION,
    fields: 'screen_name'
  });
  const response = await fetch(`${VK_API_BASE}/users.get?${params}`);
  const data = await response.json();
  if (data.error) {
    throw new Error(`VK error ${data.error.error_code}: ${data.error.error_msg}`);
  }
  return data.response?.[0] ?? null;
}

async function isLoginPage(page) {
  const url = page.url();
  if (url.includes('login.vk.com') || url.includes('vk.com/login')) {
    return true;
  }
  const selectors = [
    'input[name="login"]',
    '#index_email',
    'input[name="email"]',
    'input[name="identifier"]',
    'input[name="phone"]',
    'input[type="tel"]',
    'input[type="email"]',
    'input[autocomplete="username"]'
  ];
  for (const selector of selectors) {
    if ((await page.locator(selector).count()) > 0) return true;
  }
  return false;
}

async function vkSessionDomain(context) {
  const cookies = await context.cookies();
  const names = new Set(['remixsid', 'remixsid_domain', 'remix_userid', 'remix_userkey']);
  let family = null;
  for (const cookie of cookies) {
    if (!cookie.value || !names.has(cookie.name)) continue;
    if (cookie.expires > 0 && cookie.expires * 1000 < Date.now()) continue;
    if (/vk\.ru$/.test(cookie.domain)) return 'vk.ru';
    if (/vk\.com$/.test(cookie.domain)) family = 'vk.com';
  }
  return family;
}

async function waitForVkLogin(context, page, timeoutSecs) {
  const deadline = Date.now() + timeoutSecs * 1000;
  while (Date.now() < deadline) {
    if (await vkSessionDomain(context)) return true;
    await page.waitForTimeout(1000);
  }
  return false;
}

async function clickConsent(page) {
  const selectors = [
    'button:has-text("Разрешить")',
    'button:has-text("Продолжить")',
    'button:has-text("Allow")',
    'button:has-text("Continue")',
    'input[type="submit"][value*="Разрешить"]'
  ];
  for (const selector of selectors) {
    const button = page.locator(selector).first();
    if ((await button.count()) > 0) {
      try {
        await button.click({ timeout: 2000 });
        log('clicked consent button');
        return true;
      } catch {
        // not clickable yet
      }
    }
  }
  return false;
}

async function captureToken(page, { interactive, timeoutSecs, vkApiError }) {
  const cdp = await page.context().newCDPSession(page).catch(() => null);

  return new Promise((resolve, reject) => {
    let finished = false;
    let poll;
    let timer;
    let blankSince = 0;
    let lastConsentAt = 0;
    let announced = false;
    const startedAt = Date.now();

    const cleanup = () => {
      page.off('framenavigated', onFrame);
      page.off('request', onRequest);
      page.off('response', onResponse);
      if (poll) clearInterval(poll);
      if (timer) clearTimeout(timer);
    };
    const finish = (token) => {
      if (finished) return;
      finished = true;
      cleanup();
      resolve(token);
    };
    const fail = (error) => {
      if (finished) return;
      finished = true;
      cleanup();
      reject(error);
    };
    const check = (url) => {
      const token = parseTokenUrl(url);
      if (token) finish(token);
    };

    const onFrame = (frame) => {
      if (frame === page.mainFrame()) check(frame.url());
    };
    const onRequest = (request) => check(request.url());
    const onResponse = (response) => {
      check(response.url());
      if (response.status() >= 300 && response.status() < 400) {
        const location = response.headers()['location'];
        if (location) {
          try {
            check(new URL(location, response.url()).href);
          } catch {
            // malformed Location header
          }
        }
      }
    };

    page.on('framenavigated', onFrame);
    page.on('request', onRequest);
    page.on('response', onResponse);

    const checkCurrentUrls = async () => {
      let cdpUrl = null;
      check(page.url());
      const href = await page.evaluate(() => window.location.href).catch(() => null);
      if (href) check(href);
      if (cdp) {
        try {
          const history = await cdp.send('Page.getNavigationHistory');
          const entry = history.entries?.[history.currentIndex];
          if (entry?.url) {
            cdpUrl = entry.url;
            check(entry.url);
          }
        } catch {
          // CDP not available
        }
        try {
          const tree = await cdp.send('Page.getFrameTree');
          if (tree?.frameTree?.frame?.url) {
            cdpUrl = tree.frameTree.frame.url;
            check(tree.frameTree.frame.url);
          }
        } catch {
          // CDP not available
        }
      }
      return { pageUrl: page.url(), href, cdpUrl };
    };

    poll = setInterval(async () => {
      if (finished) return;
      try {
        const { pageUrl, href, cdpUrl } = await checkCurrentUrls();
        const onTokenPage = [pageUrl, href, cdpUrl].some(
          (value) => value && isTokenPageUrl(value)
        );
        if (onTokenPage) {
          if (!blankSince) blankSince = Date.now();
          if (!announced) {
            log('token page detected; waiting for automatic capture (Ctrl+C only after this step)');
            announced = true;
          }
          if (interactive && Date.now() - blankSince > 5000) {
            return fail(new Error('could not read access_token from the address bar'));
          }
        } else {
          blankSince = 0;
          const login = await isLoginPage(page).catch(() => false);
          if (login && !interactive) {
            return fail(new Error('browser session expired; run the "login" command again'));
          }
          if (!login) {
            const clicked = await clickConsent(page).catch(() => false);
            if (clicked) lastConsentAt = Date.now();
            if (interactive && Date.now() - startedAt > 20000) {
              return fail(new Error('could not read access_token after 20s'));
            }
          }
        }
        if (
          !interactive &&
          vkApiError &&
          vkApiError.count > 0 &&
          Date.now() - startedAt > 8000
        ) {
          return fail(
            new Error(
              `VK auth API error (${vkApiError.lastText}); saved session is invalid — run login/set-token for this account`
            )
          );
        }
        if (interactive && lastConsentAt && Date.now() - lastConsentAt > 15000 && !blankSince) {
          return fail(new Error('could not read access_token after consent'));
        }
      } catch {
        // page may be navigating; keep polling
      }
    }, 300);

    timer = setTimeout(
      () =>
        fail(
          new Error(
            'timed out waiting for access_token; if VK shows "Unknown method passed", try another app/client_id from vkhost and log in at vk.com first'
          )
        ),
      timeoutSecs * 1000
    );
  });
}

function tokenFromString(input) {
  const value = input.trim();
  if (!value) return null;
  const fromUrl = parseTokenUrl(value);
  if (fromUrl) return fromUrl;
  const hash = value.indexOf('#');
  const query = hash >= 0 ? value.slice(hash + 1) : value;
  const params = new URLSearchParams(query);
  const accessToken = params.get('access_token');
  if (accessToken) {
    const expiresRaw = params.get('expires_in');
    return {
      accessToken,
      expiresIn: expiresRaw === null ? undefined : Number(expiresRaw),
      userId: params.get('user_id')
    };
  }
  return { accessToken: value, expiresIn: undefined, userId: undefined };
}

async function promptManualToken() {
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  try {
    const answer = (
      await rl.question(
        'Не удалось поймать токен автоматически. Вставьте access_token или URL из адресной строки (Enter — отмена): '
      )
    ).trim();
    const token = tokenFromString(answer);
    if (!token) return null;
    log('token received manually');
    return token;
  } finally {
    rl.close();
  }
}

async function navigate(page, url, label) {
  try {
    await page.goto(url, { waitUntil: 'commit', timeout: 60000 });
  } catch (error) {
    if (error.message.includes('ERR_ABORTED')) {
      log(`${label}: navigation aborted (likely a redirect); continuing`);
    } else {
      log(`${label}: ${error.message}`);
    }
  }
}

async function saveStorageState(context, file) {
  try {
    await context.storageState({ path: file });
    log(`saved storage state: ${file}`);
  } catch (error) {
    log(`storage state save failed: ${error.message}`);
  }
}

async function restoreStorageState(context, file) {
  if (!fsSync.existsSync(file)) return;
  try {
    const state = JSON.parse(await fs.readFile(file, 'utf8'));
    if (Array.isArray(state.cookies) && state.cookies.length > 0) {
      await context.addCookies(state.cookies);
      log(`restored ${state.cookies.length} cookie(s) from ${file}`);
    }
  } catch (error) {
    log(`storage state load failed: ${error.message}`);
  }
}

async function applyToken({ account, machine, panelAuth, tokenInfo }) {
  let user = null;
  try {
    user = await vkUser(tokenInfo.accessToken);
    log(
      `token ok: user_id=${user?.id ?? tokenInfo.userId ?? '?'} screen_name=${
        user?.screen_name ?? ''
      }`
    );
  } catch (error) {
    log(`VK validation skipped (${error.message}); rotating anyway`);
  }

  const payload = { access_token: tokenInfo.accessToken };
  if (Number.isFinite(tokenInfo.expiresIn)) payload.expires_in = tokenInfo.expiresIn;
  if (user?.id) payload.vk_user_id = user.id;
  if (user?.screen_name) payload.screen_name = user.screen_name;

  if (machine) {
    await panelRequest(`/api/machines/${machine._id}/rotate`, panelAuth, {
      method: 'POST',
      body: JSON.stringify(payload)
    });
    log(`rotated ${account.name} in panel (expires_in=${tokenInfo.expiresIn ?? 'default'})`);
  } else {
    await panelRequest('/api/machines', panelAuth, {
      method: 'POST',
      body: JSON.stringify({ name: account.name, ...payload })
    });
    log(`created ${account.name} in panel (expires_in=${tokenInfo.expiresIn ?? 'default'})`);
  }
}

async function runAccountInner(account, { interactive, machine, panelAuth, relogin = false }) {
  const dir = profileDir(account);
  await fs.mkdir(dir, { recursive: true, mode: 0o700 });

  const canPrompt = interactive || relogin;
  const headless = interactive
    ? process.env.HEADLESS === 'true'
    : relogin
      ? false
      : process.env.HEADLESS !== 'false';
  log(`${interactive ? 'login' : 'refresh'} ${account.name} (headless=${headless}) profile=${dir}`);
  logBrowserConfig();

  const context = await chromium.launchPersistentContext(
    dir,
    browserLaunchOptions(headless)
  );

  // VK redirects to blank.html with the token in the fragment and some servers
  // answer that POST with 405, which aborts the navigation in Chromium. Serve a
  // local blank page so the URL (including #access_token) is committed.
  await context.route(
    (url) => url.pathname.endsWith('/blank.html'),
    (route) =>
      route.fulfill({
        status: 200,
        contentType: 'text/html; charset=utf-8',
        body: '<!doctype html><html><head><meta charset="utf-8"><title>ok</title></head><body>ok</body></html>'
      })
  );

  const statePath = path.join(dir, 'storage-state.json');
  await restoreStorageState(context, statePath);

  try {
    const page = context.pages()[0] || (await context.newPage());
    const vkApiError = { count: 0, lastText: '' };
    page.on('console', (message) => {
      if (message.type() !== 'error') return;
      const text = message.text();
      if (
        text.includes('Permissions policy violation') ||
        text.includes('Ignoring duplicate Content-Security-Policy') ||
        text.includes('Access to font') ||
        text.includes('CORS policy') ||
        text.includes('Failed to load resource')
      ) {
        return;
      }
      if (text.includes('api_error') || text.includes('Unknown method')) {
        vkApiError.count += 1;
        vkApiError.lastText = text;
      }
      log(`page console: ${text}`);
    });
    page.on('pageerror', (error) => log(`page error: ${error.message}`));
    page.on('requestfailed', (request) => {
      const reason = request.failure()?.errorText || 'failed';
      if (reason.includes('ERR_ABORTED')) return;
      if (!isVkHost(request.url())) return;
      log(`request failed: ${reason} ${request.url()}`);
    });
    page.on('response', (response) => {
      if (response.status() < 400) return;
      if (!isVkHost(response.url())) return;
      if (response.url().includes('/css/al/')) return;
      log(`HTTP ${response.status()} ${response.url()}`);
    });

    let sessionDomain = await vkSessionDomain(context);
    log(`VK session: ${sessionDomain ?? 'none'}`);
    if (process.env.DEBUG_COOKIES === '1') {
      const cookies = await context.cookies();
      const vkCookies = cookies.filter((cookie) => /(^|\.)vk\.(ru|com)$/.test(cookie.domain));
      log(
        `VK cookies: ${
          vkCookies
            .map((cookie) => `${cookie.name}@${cookie.domain}(exp=${cookie.expires})`)
            .join(', ') || 'none'
        }`
      );
    }

    if (!interactive && !sessionDomain) {
      if (relogin && process.stdin.isTTY) {
        log(`VK session expired for ${account.name}; opening ${LOGIN_START_URL}`);
        await navigate(page, LOGIN_START_URL, 'vk login');
        const ok = await waitForVkLogin(context, page, LOGIN_TIMEOUT_SECS);
        if (!ok) throw new Error('VK login was not completed in time');
        sessionDomain = await vkSessionDomain(context);
        log(`VK session detected (${sessionDomain ?? 'unknown'})`);
        await saveStorageState(context, statePath);
      } else {
        throw new Error(
          `VK session expired for ${account.name}; run: node src/main.js login ${account.name}`
        );
      }
    }

    if (interactive && process.env.SKIP_VK_HOME !== '1' && !sessionDomain) {
      log(`opening ${LOGIN_START_URL}; log in to VK in the browser window`);
      await navigate(page, LOGIN_START_URL, 'vk login');
      const ok = await waitForVkLogin(context, page, LOGIN_TIMEOUT_SECS);
      if (!ok) throw new Error('VK login was not completed in time');
      sessionDomain = await vkSessionDomain(context);
      log(`VK session detected (${sessionDomain ?? 'unknown'}), opening OAuth authorize URL`);
    }

    const url = authorizeUrl(account, sessionDomain);
    log(`authorize url: ${url}`);
    log(`authorize host: ${new URL(url).hostname}`);
    await navigate(page, url, 'authorize');

    const timeoutSecs = interactive ? LOGIN_TIMEOUT_SECS : REFRESH_TIMEOUT_SECS;
    let tokenInfo;
    try {
      tokenInfo = await captureToken(page, { interactive: canPrompt, timeoutSecs, vkApiError });
    } catch (error) {
      if (!canPrompt || !process.stdin.isTTY) throw error;
      log(`auto-capture failed: ${error.message}`);
      tokenInfo = await promptManualToken();
      if (!tokenInfo) throw error;
    }

    await applyToken({ account, machine, panelAuth, tokenInfo });
    await saveStorageState(context, statePath);
  } finally {
    await context.close();
  }
}

function runAccount(account, options) {
  return withBrowserLock(() => runAccountInner(account, options));
}

function findMachine(machines, account) {
  if (account.machine_id) {
    const byId = machines.find((machine) => machine._id === account.machine_id);
    if (byId) return byId;
  }
  return machines.find((machine) => machine.name === account.name);
}

function shouldRefresh(machine, force = false) {
  if (force) return true;
  if (!machine) return true;
  if (!machine.has_token) return true;
  if (!machine.token_expires_at) return false;
  const expires = Date.parse(machine.token_expires_at);
  if (!Number.isFinite(expires)) return true;
  return expires - Date.now() <= REFRESH_BEFORE_SECS * 1000;
}

async function refreshAll(nameFilter, { force = false, relogin = false } = {}) {
  const accounts = (await loadAccounts()).filter(
    (account) => !nameFilter || account.name === nameFilter
  );
  if (accounts.length === 0) throw new Error(`account ${nameFilter} not found in ${ACCOUNTS_FILE}`);

  const headless = process.env.HEADLESS !== 'false';
  log(
    `refresh: ${accounts.length} account(s), headless=${headless}, force=${force}, relogin=${relogin}, ` +
      `refresh_before=${REFRESH_BEFORE_SECS}s, account_delay=${ACCOUNT_MIN_DELAY_SECS}-${ACCOUNT_MAX_DELAY_SECS}s`
  );

  const panelAuth = await panelToken();
  const machines = await panelRequest('/api/machines', panelAuth);

  let failed = 0;
  let skipped = 0;
  let launched = 0;
  for (const account of accounts) {
    const machine = findMachine(machines, account);
    if (!shouldRefresh(machine, force)) {
      skipped += 1;
      log(
        `skip ${account.name}: token valid until ${machine.token_expires_at} ` +
          `(refresh when < ${REFRESH_BEFORE_SECS}s left; use --force to override)`
      );
      continue;
    }
    const dir = profileDir(account);
    if (!fsSync.existsSync(dir)) {
      skipped += 1;
      log(`skip ${account.name}: no browser profile (run: node src/main.js login ${account.name})`);
      continue;
    }
    if (launched > 0) await pauseBetweenAccounts();
    launched += 1;
    try {
      await runAccount(account, { interactive: false, machine, panelAuth, relogin });
    } catch (error) {
      log(`ERROR ${account.name}: ${error.message}`);
      failed += 1;
    }
  }
  if (skipped === accounts.length) {
    log('nothing to do: all tokens are fresh (use --force to refresh anyway)');
  }
  return failed;
}

async function loginAccounts(names) {
  const accounts = await loadAccounts();
  const targets = names.length
    ? accounts.filter((account) => names.includes(account.name))
    : accounts;
  if (targets.length === 0) {
    throw new Error(`accounts not found: ${names.join(', ')}`);
  }
  const panelAuth = await panelToken();
  const machines = await panelRequest('/api/machines', panelAuth);
  let failed = 0;
  let launched = 0;
  for (const account of targets) {
    const machine = findMachine(machines, account);
    if (launched > 0) await pauseBetweenAccounts();
    launched += 1;
    try {
      await runAccount(account, { interactive: true, machine, panelAuth });
    } catch (error) {
      failed += 1;
      log(`ERROR ${account.name}: ${error.message}`);
    }
  }
  return failed;
}

const JOINED_MARKERS = [
  'Вы подписаны',
  'Отписаться',
  'Вы вступили',
  'Вы участник',
  'Вы состоите',
  'You are subscribed',
  'Leave'
];
const PENDING_MARKERS = [
  'Заявка отправлена',
  'Заявка на вступление',
  'Заявка рассматривается',
  'Заявка отправлена на рассмотрение',
  'Request sent',
  'Request pending'
];

async function pageText(page) {
  return page.locator('body').innerText().catch(() => '');
}

async function clickJoinButton(page) {
  const selectors = [
    'button:has-text("Подписаться")',
    'button:has-text("Вступить")',
    'button:has-text("Присоединиться")',
    'button:has-text("Подать заявку")',
    'a:has-text("Подписаться")',
    'a:has-text("Вступить")',
    '[role="button"]:has-text("Подписаться")',
    '[role="button"]:has-text("Вступить")',
    'button:has-text("Join")',
    'button:has-text("Follow")'
  ];
  for (const selector of selectors) {
    const button = page.locator(selector).first();
    if ((await button.count().catch(() => 0)) === 0) continue;
    if (!(await button.isVisible().catch(() => false))) continue;
    try {
      await button.click({ timeout: 3000 });
      log(`clicked join button (${selector})`);
      return true;
    } catch {
      // try the next selector
    }
  }
  return false;
}

async function waitForJoinOutcome(page) {
  const deadline = Date.now() + JOIN_TIMEOUT_SECS * 1000;
  let clicked = false;
  while (Date.now() < deadline) {
    const text = await pageText(page);
    if (JOINED_MARKERS.some((marker) => text.includes(marker))) {
      return { ok: true, joined: clicked };
    }
    if (PENDING_MARKERS.some((marker) => text.includes(marker))) {
      return { ok: false, error: 'membership request pending / requires approval' };
    }
    if (await isLoginPage(page)) {
      throw new Error('VK session expired; run login');
    }
    if (!clicked) clicked = await clickJoinButton(page);
    await page.waitForTimeout(1000);
  }
  return {
    ok: false,
    error: 'timeout waiting for membership (captcha? solve it in the browser)'
  };
}

async function reportJoin(id, ok, error, joined = false) {
  await fetchPanel(`/api/join-requests/${id}/complete`, {
    method: 'POST',
    body: JSON.stringify({ ok, error: error || null, joined })
  });
}

async function processJoinRequestInner(request) {
  const accounts = await loadAccounts();
  const account =
    accounts.find(
      (item) =>
        item.machine_id === request.machine_id || item.name === request.machine_name
    ) || { name: request.machine_name, profile: request.machine_name };
  const dir = profileDir(account);
  if (!fsSync.existsSync(dir)) {
    throw new Error(`no browser profile for ${account.name}; run login`);
  }

  const headless = joinHeadless();
  const groupUrl = request.group_url || `https://vk.com/club${request.group_id}`;
  log(
    `join ${account.name} group=${request.group_id} headless=${headless} url=${groupUrl}`
  );
  logBrowserConfig();
  const context = await chromium.launchPersistentContext(
    dir,
    browserLaunchOptions(headless)
  );
  try {
    const statePath = path.join(dir, 'storage-state.json');
    await restoreStorageState(context, statePath);
    const page = context.pages()[0] || (await context.newPage());
    await page
      .goto(groupUrl, { waitUntil: 'domcontentloaded', timeout: 60000 })
      .catch((error) => log(`join navigation: ${error.message}`));
    if (await isLoginPage(page)) {
      throw new Error('VK session expired; run login');
    }

    const outcome = await waitForJoinOutcome(page);
    if (!outcome.ok) throw new Error(outcome.error);

    await saveStorageState(context, statePath);
    await reportJoin(request._id, true, null, outcome.joined);
    log(`joined ${account.name} -> group ${request.group_id} (clicked=${outcome.joined})`);
  } catch (error) {
    await reportJoin(request._id, false, error.message, false).catch((reportError) =>
      log(`join report failed: ${reportError.message}`)
    );
    throw error;
  } finally {
    await context.close();
  }
}

function processJoinRequest(request) {
  return withBrowserLock(() => processJoinRequestInner(request));
}

async function processJoinRequests() {
  const requests = await fetchPanel('/api/join-requests?status=pending');
  if (!Array.isArray(requests) || requests.length === 0) return 0;

  log(`join queue: ${requests.length} request(s)`);
  let failed = 0;
  for (const request of requests) {
    try {
      await processJoinRequest(request);
    } catch (error) {
      failed += 1;
      log(
        `join ERROR ${request.machine_name} group=${request.group_id}: ${error.message}`
      );
    }
    await sleep(5000);
  }
  return failed;
}

async function main() {
  const argv = process.argv.slice(2);
  const command = argv[0];
  const rest = argv.slice(1);
  const force = rest.includes('--force') || process.env.REFRESH_FORCE === '1';
  const relogin = rest.includes('--relogin');
  const headed = rest.includes('--headed') || rest.includes('--relogin') || process.env.REFRESH_HEADED === '1';
  if (headed) process.env.HEADLESS = 'false';
  const positional = rest.filter((item) => !item.startsWith('--'));

  if (command === 'login') {
    const failed = await loginAccounts(positional);
    if (failed > 0) process.exitCode = 1;
    return;
  }

  if (command === 'add') {
    const all = await addAccounts(positional);
    log(`accounts list (${ACCOUNTS_LIST}): ${all.join(', ')}`);
    return;
  }

  if (command === 'list') {
    await listAccounts();
    return;
  }

  if (command === 'set-token') {
    const name = positional[0];
    const raw = positional.slice(1).join(' ').trim();
    if (!name || !raw) {
      throw new Error('usage: node src/main.js set-token <name> <url-or-token>');
    }
    const tokenInfo = tokenFromString(raw);
    if (!tokenInfo) throw new Error('empty token');
    const account = { name, profile: name };
    const panelAuth = await panelToken();
    const machines = await panelRequest('/api/machines', panelAuth);
    const machine = findMachine(machines, account);
    await applyToken({ account, machine, panelAuth, tokenInfo });
    return;
  }

  if (command === 'refresh') {
    const failed = await refreshAll(positional[0], { force, relogin });
    if (failed > 0) process.exitCode = 1;
    return;
  }

  if (command === 'status') {
    const panelAuth = await panelToken();
    const machines = await panelRequest('/api/machines', panelAuth);
    for (const machine of machines) {
      log(
        `${machine.name}: has_token=${machine.has_token} expires_at=${
          machine.token_expires_at ?? 'none'
        } vk_user_id=${machine.vk_user_id ?? '?'} status=${machine.status}`
      );
    }
    return;
  }

  if (command === 'joins') {
    log(
      `join worker started: poll=${JOIN_POLL_SECS}s timeout=${JOIN_TIMEOUT_SECS}s headless=${joinHeadless()}`
    );
    for (;;) {
      try {
        const failed = await processJoinRequests();
        if (failed > 0) log(`join cycle: ${failed} error(s)`);
      } catch (error) {
        log(`join cycle failed: ${error.message}`);
      }
      await sleep(JOIN_POLL_SECS * 1000);
    }
  }

  if (command === 'daemon') {
    log(
      `daemon started: interval=${REFRESH_INTERVAL_SECS}s, refresh when < ${REFRESH_BEFORE_SECS}s left`
    );
    (async () => {
      if (!JOIN_WORKER_ENABLED) {
        log('browser join worker disabled in daemon (JOIN_WORKER_ENABLED=false)');
        return;
      }
      for (;;) {
        try {
          await processJoinRequests();
        } catch (error) {
          log(`join cycle failed: ${error.message}`);
        }
        await sleep(JOIN_POLL_SECS * 1000);
      }
    })();
    await sleep(INITIAL_DELAY_SECS * 1000);
    for (;;) {
      try {
        const failed = await refreshAll();
        if (failed > 0) log(`cycle finished with ${failed} error(s)`);
      } catch (error) {
        log(`cycle failed: ${error.message}`);
      }
      await sleep(REFRESH_INTERVAL_SECS * 1000);
    }
  }

  console.log(
    'usage: node src/main.js add <name...> | list | login [name...] | set-token <name> <url> | refresh [name] [--force] [--headed] [--relogin] | joins | status | daemon'
  );
  process.exitCode = 2;
}

main().catch((error) => {
  log(`FATAL ${error.message}`);
  process.exitCode = 1;
});
