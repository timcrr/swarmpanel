<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type AssignmentItem, type Stats } from '$lib/api';
  import LinksPanel from '$lib/LinksPanel.svelte';
  import ContentPanel from '$lib/ContentPanel.svelte';

  let stats: Stats | null = null;
  let assignments: AssignmentItem[] = [];
  let error = '';
  let timer: ReturnType<typeof setInterval>;

  function fmt(value?: string | null) {
    return value ? new Date(value).toLocaleString() : '—';
  }

  async function load() {
    try {
      const [s, a] = await Promise.all([api.stats(), api.assignments()]);
      stats = s;
      assignments = a;
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function release(id: string) {
    if (!confirm('Release this assignment and return the link/content to the pool?')) return;
    try {
      await api.releaseAssignment(id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  onMount(() => {
    load();
    timer = setInterval(load, 3000);
    return () => clearInterval(timer);
  });
</script>

<svelte:head><title>Dashboard · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>Dashboard</h1>
    <div class="sub">Live overview of pools, machines and assignments.</div>
  </div>
  <button class="btn secondary" on:click={load}>Refresh</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}

<div class="grid stats">
  <div class="card stat">
    <div class="label">Links available</div>
    <div class="value">{stats?.links.available ?? '—'}</div>
    <div class="hint">
      {stats ? `${stats.links.reserved} reserved · ${stats.links.used} used` : ''}
    </div>
  </div>
  <div class="card stat">
    <div class="label">Content available</div>
    <div class="value">{stats?.contents.available ?? '—'}</div>
    <div class="hint">
      {stats ? `${stats.contents.reserved} reserved · ${stats.contents.used} used` : ''}
    </div>
  </div>
  <div class="card stat">
    <div class="label">VK accounts online</div>
    <div class="value">{stats?.machines.online ?? '—'}</div>
    <div class="hint">{stats ? `${stats.machines.offline} offline` : ''}</div>
  </div>
  <div class="card stat">
    <div class="label">In progress</div>
    <div class="value">{stats?.assignments.in_progress ?? '—'}</div>
    <div class="hint">
      {stats
        ? `${stats.assignments.completed} done · ${stats.assignments.failed} failed`
        : ''}
    </div>
  </div>
</div>

<div class="panels-grid" style="margin-bottom:18px">
  <LinksPanel />
  <ContentPanel />
</div>

<div class="card">
  <h2>Recent assignments</h2>
  {#if assignments.length === 0}
    <div class="empty">No assignments yet. Add links, content and VK accounts, then start an agent.</div>
  {:else}
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Machine</th>
            <th>Link</th>
            <th>Content</th>
            <th>Status</th>
            <th>Created</th>
            <th>Finished</th>
            <th></th>
          </tr>
        </thead>
        <tbody>
          {#each assignments as a}
            <tr>
              <td>{a.machine_name}</td>
              <td class="truncate mono" title={a.link_url}>{a.link_url}</td>
              <td>
                <span class="badge">{a.content_kind}</span>
                <div class="truncate muted" title={a.content_preview}>{a.content_preview}</div>
              </td>
              <td><span class="badge {a.status}">{a.status.replace('_', ' ')}</span></td>
              <td class="muted">{fmt(a.created_at)}</td>
              <td class="muted">{fmt(a.finished_at)}</td>
              <td>
                {#if a.status === 'in_progress'}
                  <button class="btn danger small" on:click={() => release(a._id)}>Release</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
