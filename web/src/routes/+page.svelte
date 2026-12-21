<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type AssignmentItem, type Stats, type WorkMode } from '$lib/api';
  import LinksPanel from '$lib/LinksPanel.svelte';
  import ContentPanel from '$lib/ContentPanel.svelte';
  import { contentKindLabel, formatDate, statusLabel } from '$lib/i18n';

  let stats: Stats | null = null;
  let assignments: AssignmentItem[] = [];
  let workerRunning = false;
  let workerBusy = false;
  let workMode: WorkMode = 'both';
  let modeBusy = false;
  let error = '';
  let exporting = false;
  let timer: ReturnType<typeof setInterval>;

  async function load() {
    try {
      const [s, a, w] = await Promise.all([
        api.stats(),
        api.assignments({ excludeStatus: 'failed' }),
        api.workerStatus()
      ]);
      stats = s;
      assignments = a;
      workerRunning = w.running;
      workMode = w.mode;
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function toggleWorker() {
    workerBusy = true;
    try {
      const status = workerRunning ? await api.stopWorker() : await api.startWorker();
      workerRunning = status.running;
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      workerBusy = false;
    }
  }

  async function changeMode() {
    modeBusy = true;
    try {
      const status = await api.setWorkerMode(workMode);
      workMode = status.mode;
      workerRunning = status.running;
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
      await load();
    } finally {
      modeBusy = false;
    }
  }

  async function release(id: string) {
    if (!confirm('Освободить это задание и вернуть ссылку и контент в пул?')) return;
    try {
      await api.releaseAssignment(id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function removeAssignment(id: string) {
    if (!confirm('Удалить это задание из истории? Пост в VK останется.')) return;
    try {
      await api.deleteAssignment(id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function clearHistory() {
    if (!confirm('Удалить всю историю завершённых заданий? Посты в VK останутся.')) return;
    try {
      const result = await api.clearAssignments();
      await load();
      if (result.deleted === 0) alert('Нечего очищать.');
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  function postUrl(assignment: AssignmentItem): string | null {
    if (assignment.post_url) return assignment.post_url;
    const result = assignment.result;
    if (result && typeof result === 'object' && 'url' in result) {
      const value = (result as { url?: unknown }).url;
      if (typeof value === 'string' && value) return value;
    }
    return null;
  }

  function csvCell(value: string): string {
    return `"${value.replace(/"/g, '""')}"`;
  }

  async function exportCsv() {
    exporting = true;
    try {
      const all = await api.exportAssignments();
      const rows = [['machine', 'link', 'content', 'post_url']];
      for (const assignment of all) {
        rows.push([
          assignment.machine_name,
          assignment.link_url,
          assignment.content_preview,
          postUrl(assignment) ?? ''
        ]);
      }
      const csv = rows.map((row) => row.map(csvCell).join(',')).join('\n');
      const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = `swarmpanel-posts-${new Date().toISOString().slice(0, 10)}.csv`;
      link.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      exporting = false;
    }
  }

  onMount(() => {
    load();
    timer = setInterval(load, 3000);
    return () => clearInterval(timer);
  });
</script>

<svelte:head><title>Обзор · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>Обзор</h1>
    <div class="sub">
      Сводка по пулам, аккаунтам и заданиям в реальном времени. Процесс:
      <strong>{workerRunning ? 'запущен' : 'остановлен'}</strong>.
    </div>
  </div>
  <div class="row">
    <select
      bind:value={workMode}
      on:change={changeMode}
      disabled={modeBusy}
      title="Что обрабатывать"
      style="max-width:210px"
    >
      <option value="posts">Только посты</option>
      <option value="comments">Только комментарии</option>
      <option value="both">Посты и комментарии</option>
    </select>
    <button
      class="btn {workerRunning ? 'danger' : ''}"
      on:click={toggleWorker}
      disabled={workerBusy}
    >
      {workerBusy ? '…' : workerRunning ? 'Остановить' : 'Запустить'}
    </button>
    <button class="btn secondary" on:click={load}>Обновить</button>
    <button class="btn secondary" on:click={exportCsv} disabled={exporting}>
      {exporting ? 'Экспорт…' : 'Экспорт CSV'}
    </button>
    <button class="btn danger" on:click={clearHistory}>Очистить историю</button>
    <a class="btn secondary" href="/runs">Логи</a>
  </div>
</div>

{#if error}<div class="alert">{error}</div>{/if}

<div class="grid stats">
  <div class="card stat">
    <div class="label">Свободные ссылки</div>
    <div class="value">{stats?.links.available ?? '—'}</div>
    <div class="hint">
      {stats ? `${stats.links.reserved} зарезервировано · ${stats.links.used} использовано` : ''}
    </div>
  </div>
  <div class="card stat">
    <div class="label">Свободный контент</div>
    <div class="value">{stats?.contents.available ?? '—'}</div>
    <div class="hint">
      {stats ? `${stats.contents.reserved} зарезервировано · ${stats.contents.used} исключено` : ''}
    </div>
  </div>
  <div class="card stat">
    <div class="label">VK аккаунты онлайн</div>
    <div class="value">{stats?.machines.online ?? '—'}</div>
    <div class="hint">{stats ? `${stats.machines.offline} офлайн` : ''}</div>
  </div>
  <div class="card stat">
    <div class="label">В работе</div>
    <div class="value">{stats?.assignments.in_progress ?? '—'}</div>
    <div class="hint">
      {stats
        ? `${stats.assignments.completed} успешно · ${stats.assignments.failed} ошибок`
        : ''}
    </div>
  </div>
</div>

<div class="panels-grid" style="margin-bottom:18px">
  <LinksPanel />
  <ContentPanel />
</div>

<div class="card">
  <h2>Последние задания</h2>
  {#if assignments.length === 0}
    <div class="empty">Заданий пока нет. Добавьте ссылки, контент и VK аккаунты, затем запустите процесс.</div>
  {:else}
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Аккаунт</th>
            <th>Ссылка</th>
            <th>Контент</th>
            <th>Статус</th>
            <th>Пост</th>
            <th>Создано</th>
            <th>Завершено</th>
            <th>Действия</th>
          </tr>
        </thead>
        <tbody>
          {#each assignments as a}
            {@const post = postUrl(a)}
            <tr>
              <td>{a.machine_name}</td>
              <td class="truncate mono" title={a.link_url}>{a.link_url}</td>
              <td>
                <span class="badge">{contentKindLabel(a.content_kind)}</span>
                <div class="truncate muted" title={a.content_preview}>{a.content_preview}</div>
              </td>
              <td><span class="badge {a.status}">{statusLabel(a.status)}</span></td>
              <td>
                {#if post}
                  <a class="mono" href={post} target="_blank" rel="noreferrer">Открыть</a>
                {:else}
                  <span class="muted">—</span>
                {/if}
              </td>
              <td class="muted">{formatDate(a.created_at)}</td>
              <td class="muted">{formatDate(a.finished_at)}</td>
              <td>
                {#if a.status === 'in_progress'}
                  <button class="btn danger small" on:click={() => release(a._id)}>Освободить</button>
                {:else}
                  <button class="btn danger small" on:click={() => removeAssignment(a._id)}>
                    Удалить
                  </button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
