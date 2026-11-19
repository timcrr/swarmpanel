<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, type LogEntry } from '$lib/api';

  let entries: LogEntry[] = [];
  let workerRunning = false;
  let workerBusy = false;
  let onlyErrors = false;
  let error = '';
  let lastId = 0;
  let consoleEl: HTMLDivElement;
  let timer: ReturnType<typeof setInterval>;

  $: visible = onlyErrors ? entries.filter((entry) => entry.level !== 'info') : entries;

  function atBottom(): boolean {
    if (!consoleEl) return true;
    return consoleEl.scrollHeight - consoleEl.scrollTop - consoleEl.clientHeight < 60;
  }

  async function loadWorker() {
    try {
      workerRunning = (await api.workerStatus()).running;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function loadLogs() {
    try {
      const stick = atBottom();
      const response = await api.logs(lastId, 300);
      if (lastId > 0 && response.entries.length && response.entries[0].id === 1) {
        entries = [];
        lastId = 0;
      }
      if (response.entries.length) {
        entries = entries.concat(response.entries).slice(-1000);
        lastId = response.entries[response.entries.length - 1].id;
      }
      error = '';
      await tick();
      if (stick && consoleEl) consoleEl.scrollTop = consoleEl.scrollHeight;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function toggleWorker() {
    workerBusy = true;
    try {
      const status = workerRunning ? await api.stopWorker() : await api.startWorker();
      workerRunning = status.running;
      await loadLogs();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      workerBusy = false;
    }
  }

  async function refresh() {
    await Promise.all([loadWorker(), loadLogs()]);
  }

  function clearView() {
    entries = [];
  }

  async function applyFilter() {
    await tick();
    if (consoleEl) consoleEl.scrollTop = consoleEl.scrollHeight;
  }

  function formatTime(ts: string): string {
    return new Date(ts).toLocaleTimeString('ru-RU', { hour12: false });
  }

  function shortTarget(target: string): string {
    return target.replace('swarm_server::', '').replace('swarm_server', 'server');
  }

  onMount(() => {
    refresh();
    timer = setInterval(refresh, 2000);
    return () => clearInterval(timer);
  });
</script>

<svelte:head><title>Запуски · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>Запуски</h1>
    <div class="sub">
      Процесс публикации: <strong>{workerRunning ? 'запущен' : 'остановлен'}</strong>. Лог
      обновляется каждые 2 секунды.
    </div>
  </div>
  <div class="row">
    <button
      class="btn {workerRunning ? 'danger' : ''}"
      on:click={toggleWorker}
      disabled={workerBusy}
    >
      {workerBusy ? '…' : workerRunning ? 'Остановить' : 'Запустить'}
    </button>
    <button class="btn secondary" on:click={refresh}>Обновить</button>
    <button class="btn secondary" on:click={clearView}>Очистить</button>
  </div>
</div>

{#if error}<div class="alert">{error}</div>{/if}

<div class="card">
  <div class="log-head">
    <div class="row">
      <span class="badge {workerRunning ? 'online' : 'offline'}">
        {workerRunning ? 'online' : 'offline'}
      </span>
      <span class="muted">{entries.length} записей в буфере</span>
    </div>
    <label class="toggle">
      <input type="checkbox" bind:checked={onlyErrors} on:change={applyFilter} />
      только ошибки и предупреждения
    </label>
  </div>

  <div class="log" bind:this={consoleEl}>
    {#if visible.length === 0}
      <div class="log-empty">
        Логов пока нет. Запустите процесс и добавьте аккаунты, ссылки и контент.
      </div>
    {:else}
      {#each visible as entry (entry.id)}
        <div class="log-line {entry.level}">
          <span class="log-time">{formatTime(entry.ts)}</span>
          <span class="log-level">{entry.level}</span>
          <span class="log-target">{shortTarget(entry.target)}</span>
          <span class="log-msg">{entry.message}</span>
        </div>
      {/each}
    {/if}
  </div>
  <p class="muted hint">
    После рестарта контейнера процесс остановлен — запустите его кнопкой выше. Первое
    задание после «Запустить» выполняется сразу, следующие — с паузой 30–180 с
    (WORKER_MIN_DELAY_SECS–WORKER_MAX_DELAY_SECS). Ошибка загрузки на CDN VK повторяется
    автоматически (UPLOAD_RETRIES).
  </p>
</div>

<style>
  .log-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 10px;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    color: var(--muted);
    cursor: pointer;
  }

  .log {
    height: min(65vh, 620px);
    overflow: auto;
    background: #0a0e14;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 8px 10px;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 12px;
    line-height: 1.5;
  }

  .log-line {
    display: flex;
    gap: 8px;
    padding: 2px 0;
    white-space: pre-wrap;
    word-break: break-word;
    border-bottom: 1px solid rgba(255, 255, 255, 0.03);
  }

  .log-time {
    color: var(--muted);
    flex: 0 0 auto;
  }

  .log-level {
    flex: 0 0 44px;
    text-transform: uppercase;
    font-size: 10px;
    padding-top: 2px;
  }

  .log-line.info .log-level {
    color: var(--blue);
  }

  .log-line.warn .log-level {
    color: var(--accent);
  }

  .log-line.error .log-level {
    color: var(--danger);
  }

  .log-target {
    color: var(--accent-2);
    flex: 0 0 auto;
  }

  .log-msg {
    flex: 1 1 auto;
    min-width: 0;
  }

  .log-line.error .log-msg {
    color: var(--danger);
  }

  .log-line.warn .log-msg {
    color: var(--accent);
  }

  .log-empty {
    color: var(--muted);
    padding: 10px 4px;
  }

  .hint {
    margin: 10px 0 0;
    font-size: 12px;
  }
</style>
