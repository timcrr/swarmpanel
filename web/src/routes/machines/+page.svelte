<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type MachineItem } from '$lib/api';
  import { formatDate, statusLabel } from '$lib/i18n';

  let machines: MachineItem[] = [];
  let name = '';
  let accessToken = '';
  let error = '';
  let notice = '';
  let busy = false;

  function identity(machine: MachineItem) {
    if (machine.screen_name) return `@${machine.screen_name}`;
    if (machine.vk_user_id) return `VK ID ${machine.vk_user_id}`;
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
      error = 'Вставьте VK access token.';
      return;
    }
    busy = true;
    error = '';
    notice = '';
    try {
      const result = await api.createMachine(name.trim() || null, accessToken.trim());
      notice = `Добавлен ${result.machine.name} (${identity(result.machine)}).`;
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
      `Вставьте новый VK access token для ${machine.name}.\nСтарый токен перестанет работать.`
    );
    if (!token || !token.trim()) return;
    try {
      const result = await api.rotateMachine(machine._id, token.trim());
      notice = `Токен обновлён для ${result.machine.name}.`;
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

  onMount(load);
</script>

<svelte:head><title>VK аккаунты · SwarmPanel</title></svelte:head>

<div class="page-head">
  <div>
    <h1>VK аккаунты</h1>
    <div class="sub">Каждый аккаунт — VK профиль, определяемый токеном доступа.</div>
  </div>
  <button class="btn secondary" on:click={load}>Обновить</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}
{#if notice}<div class="card" style="margin-bottom:14px">{notice}</div>{/if}

<div class="two-col">
  <form class="card" on:submit|preventDefault={create}>
    <h2>Добавить VK аккаунт</h2>
    <p class="muted" style="font-size:12px;margin-top:0">
      Токен проверяется через <span class="mono">users.get</span>, в базе хранится только его хеш.
      Нужен scope <span class="mono">wall</span> (и <span class="mono">photos</span> для изображений).
      VK ID access token живёт 1 час, если не обновлять его отдельно.
    </p>

    <div class="field">
      <label for="name">Отображаемое имя (необязательно)</label>
      <input id="name" type="text" bind:value={name} placeholder="по умолчанию имя из VK профиля" />
    </div>
    <div class="field">
      <label for="token">Токен доступа VK</label>
      <textarea id="token" bind:value={accessToken} placeholder="вставьте access_token"></textarea>
    </div>

    <button class="btn" type="submit" disabled={busy}>
      {busy ? 'Проверка…' : 'Добавить аккаунт'}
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
              <th>VK</th>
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
                <td class="mono">{identity(machine)}</td>
                <td><span class="badge {machine.status}">{statusLabel(machine.status)}</span></td>
                <td class="muted">{formatDate(machine.last_seen_at, 'никогда')}</td>
                <td>{machine.completed} / {machine.failed}</td>
                <td>
                  <div class="row">
                    <button class="btn secondary small" on:click={() => replaceToken(machine)}>
                      Заменить токен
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
