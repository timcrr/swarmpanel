<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type MachineItem } from '$lib/api';
  import { formatDate, statusLabel } from '$lib/i18n';

  let machines: MachineItem[] = [];
  let name = '';
  let error = '';
  let newToken = '';
  let newTokenName = '';
  let busy = false;

  async function load() {
    try {
      machines = await api.machines();
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function create() {
    if (!name.trim()) {
      error = 'Введите имя аккаунта.';
      return;
    }
    busy = true;
    error = '';
    try {
      const result = await api.createMachine(name.trim());
      newToken = result.token;
      newTokenName = result.machine.name;
      name = '';
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function rotate(machine: MachineItem) {
    if (!confirm(`Выпустить новый токен для ${machine.name}? Старый токен перестанет работать.`)) {
      return;
    }
    try {
      const result = await api.rotateMachine(machine._id);
      newToken = result.token;
      newTokenName = machine.name;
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
    if (!confirm(`Удалить ${machine.name}?`)) return;
    try {
      await api.deleteMachine(machine._id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function copyToken() {
    try {
      await navigator.clipboard.writeText(newToken);
    } catch {
      alert('Не удалось скопировать, выделите токен вручную.');
    }
  }

  onMount(load);
</script>

<svelte:head><title>VK аккаунты · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>VK аккаунты</h1>
    <div class="sub">Аккаунты, которые агенты используют для получения заданий.</div>
  </div>
  <button class="btn secondary" on:click={load}>Обновить</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}

{#if newToken}
  <div class="card" style="margin-bottom:18px">
    <h2>Токен агента для {newTokenName}</h2>
    <p class="muted" style="font-size:13px;margin-top:0">
      Скопируйте сейчас — токен показывается один раз. Укажите его на машине как
      <span class="mono">AGENT_TOKEN</span>.
    </p>
    <div class="token-box">{newToken}</div>
    <div class="row">
      <button class="btn" on:click={copyToken}>Скопировать</button>
      <button class="btn secondary" on:click={() => (newToken = '')}>Скрыть</button>
    </div>
  </div>
{/if}

<div class="two-col">
  <form class="card" on:submit|preventDefault={create}>
    <h2>Добавить аккаунт</h2>
    <p class="muted" style="font-size:12px;margin-top:0">
      VK access token задаётся на машине агента в переменной <span class="mono">VK_ACCESS_TOKEN</span>.
      Панель его не получает и не проверяет, поэтому привязка токена к IP не мешает.
    </p>

    <div class="field">
      <label for="name">Имя аккаунта</label>
      <input id="name" type="text" bind:value={name} placeholder="например, node-01" />
    </div>

    <button class="btn" type="submit" disabled={busy}>
      {busy ? 'Создание…' : 'Создать аккаунт'}
    </button>
  </form>

  <div class="card">
    <h2>Аккаунты ({machines.length})</h2>
    {#if machines.length === 0}
      <div class="empty">VK аккаунтов пока нет.</div>
    {:else}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Имя</th>
              <th>Статус</th>
              <th>Последняя активность</th>
              <th>Успешно / ошибок</th>
              <th>Действия</th>
            </tr>
          </thead>
          <tbody>
            {#each machines as machine}
              <tr>
                <td>{machine.name}</td>
                <td><span class="badge {machine.status}">{statusLabel(machine.status)}</span></td>
                <td class="muted">{formatDate(machine.last_seen_at, 'никогда')}</td>
                <td>{machine.completed} / {machine.failed}</td>
                <td>
                  <div class="row">
                    <button class="btn secondary small" on:click={() => rotate(machine)}>
                      Новый токен
                    </button>
                    <button class="btn secondary small" on:click={() => toggle(machine)}>
                      {machine.status === 'disabled' ? 'Включить' : 'Отключить'}
                    </button>
                    <button class="btn danger small" on:click={() => remove(machine)}>Удалить</button>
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
