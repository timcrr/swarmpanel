<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type MachineItem } from '$lib/api';

  let machines: MachineItem[] = [];
  let name = '';
  let accessToken = '';
  let error = '';
  let notice = '';
  let busy = false;

  function fmt(value?: string | null) {
    return value ? new Date(value).toLocaleString() : 'never';
  }

  function identity(machine: MachineItem) {
    if (machine.screen_name) return `@${machine.screen_name}`;
    if (machine.vk_user_id) return `vk id ${machine.vk_user_id}`;
    return '—';
  }

  async function load() {
    try {
      machines = await api.machines();
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function create() {
    if (!accessToken.trim()) {
      error = 'Paste a VK access token.';
      return;
    }
    busy = true;
    error = '';
    notice = '';
    try {
      const result = await api.createMachine(name.trim() || null, accessToken.trim());
      notice = `Added ${result.machine.name} (${identity(result.machine)}).`;
      name = '';
      accessToken = '';
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function replaceToken(machine: MachineItem) {
    const token = prompt(
      `Paste a new VK access token for ${machine.name}.\nThe old token will stop working.`
    );
    if (!token || !token.trim()) return;
    try {
      const result = await api.rotateMachine(machine._id, token.trim());
      notice = `Updated token for ${result.machine.name}.`;
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function toggle(machine: MachineItem) {
    try {
      await api.toggleMachine(machine._id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function remove(machine: MachineItem) {
    if (!confirm(`Delete ${machine.name}?`)) return;
    try {
      await api.deleteMachine(machine._id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  onMount(load);
</script>

<svelte:head><title>VK accounts · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>VK accounts</h1>
    <div class="sub">Each account is a VK profile identified by its access token.</div>
  </div>
  <button class="btn secondary" on:click={load}>Refresh</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}
{#if notice}<div class="card" style="margin-bottom:14px">{notice}</div>{/if}

<div class="two-col">
  <form class="card" on:submit|preventDefault={create}>
    <h2>Add VK account</h2>
    <p class="muted" style="font-size:12px;margin-top:0">
      The token is validated with <span class="mono">users.get</span> and only its hash is stored.
      It needs the <span class="mono">wall</span> scope (and <span class="mono">photos</span> for
      images). VK ID access tokens expire after 1 hour unless refreshed elsewhere.
    </p>

    <div class="field">
      <label for="name">Display name (optional)</label>
      <input id="name" type="text" bind:value={name} placeholder="uses VK profile name by default" />
    </div>
    <div class="field">
      <label for="token">VK access token</label>
      <textarea id="token" bind:value={accessToken} placeholder="paste access_token here"></textarea>
    </div>

    <button class="btn" type="submit" disabled={busy}>
      {busy ? 'Validating…' : 'Add account'}
    </button>
  </form>

  <div class="card">
    <h2>Accounts ({machines.length})</h2>
    {#if machines.length === 0}
      <div class="empty">No VK accounts yet.</div>
    {:else}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Name</th>
              <th>VK</th>
              <th>Status</th>
              <th>Last seen</th>
              <th>Done / failed</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {#each machines as machine}
              <tr>
                <td>{machine.name}</td>
                <td class="mono">{identity(machine)}</td>
                <td><span class="badge {machine.status}">{machine.status}</span></td>
                <td class="muted">{fmt(machine.last_seen_at)}</td>
                <td>{machine.completed} / {machine.failed}</td>
                <td>
                  <div class="row">
                    <button class="btn secondary small" on:click={() => replaceToken(machine)}>
                      Replace token
                    </button>
                    <button class="btn secondary small" on:click={() => toggle(machine)}>
                      {machine.status === 'disabled' ? 'Enable' : 'Disable'}
                    </button>
                    <button class="btn danger small" on:click={() => remove(machine)}>Delete</button>
                  </div>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>
</div>
