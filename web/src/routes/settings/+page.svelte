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
      notice = 'Сохранено.';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  onMount(load);
</script>

<svelte:head><title>Настройки · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>Настройки</h1>
    <div class="sub">Управление жизненным циклом пулов.</div>
  </div>
  <button class="btn secondary" on:click={load}>Обновить</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}
{#if notice}<div class="card" style="margin-bottom:14px">{notice}</div>{/if}

<div class="card" style="max-width:540px">
  <h2>Сброс использованных ссылок</h2>
  <p class="muted" style="font-size:13px;margin-top:0">
    Ссылки со статусом <span class="badge used">использован</span> автоматически
    возвращаются в <span class="badge available">доступен</span> через этот интервал.
    Укажите 0, чтобы отключить. Зарезервированные элементы обрабатываются lease-reaper,
    а не этой настройкой. Контент общий для всех аккаунтов и не расходуется; статус
    «использован» у контента — ручное исключение из пула.
  </p>

  <form on:submit|preventDefault={save}>
    <div class="field">
      <label for="minutes">Интервал (минуты)</label>
      <input id="minutes" type="number" min="0" step="1" bind:value={minutes} />
    </div>
    <button class="btn" type="submit" disabled={busy}>{busy ? 'Сохранение…' : 'Сохранить'}</button>
  </form>
</div>
