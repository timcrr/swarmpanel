<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '$lib/api';

  let minutes = 60;
  let error = '';
  let notice = '';
  let busy = false;

  async function load() {
    try {
      const settings = await api.settings();
      minutes = Math.round(settings.reset_after_secs / 60);
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function save() {
    busy = true;
    error = '';
    notice = '';
    try {
      const seconds = Math.max(0, Math.round(minutes * 60));
      const result = await api.updateSettings(seconds);
      minutes = Math.round(result.reset_after_secs / 60);
      notice = 'Saved.';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  onMount(load);
</script>

<svelte:head><title>Settings · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>Settings</h1>
    <div class="sub">Pool lifecycle controls.</div>
  </div>
  <button class="btn secondary" on:click={load}>Refresh</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}
{#if notice}<div class="card" style="margin-bottom:14px">{notice}</div>{/if}

<div class="card" style="max-width:540px">
  <h2>Reset used items</h2>
  <p class="muted" style="font-size:13px;margin-top:0">
    Links and content marked <span class="badge used">used</span> automatically return to
    <span class="badge available">available</span> after this interval. Set to 0 to disable.
    Reserved items are handled by the lease reaper, not this setting.
  </p>

  <form on:submit|preventDefault={save}>
    <div class="field">
      <label for="minutes">Interval (minutes)</label>
      <input id="minutes" type="number" min="0" step="1" bind:value={minutes} />
    </div>
    <button class="btn" type="submit" disabled={busy}>{busy ? 'Saving…' : 'Save settings'}</button>
  </form>
</div>
