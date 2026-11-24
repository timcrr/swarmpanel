<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type MachineItem } from '$lib/api';
  import { formatDate, statusLabel } from '$lib/i18n';

  let machines: MachineItem[] = [];
  let name = '';
  let accessToken = '';
  let tokenHours = 24;
  let error = '';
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
    if (!accessToken.trim()) {
      error = 'Вставьте VK access token.';
      return;
    }
    busy = true;
    error = '';
    try {
      const hours = Number(tokenHours);
      const expiresIn =
        Number.isFinite(hours) && hours >= 0 ? Math.round(hours * 3600) : undefined;
      await api.createMachine(name.trim() || null, accessToken.trim(), expiresIn);
      name = '';
      accessToken = '';
      tokenHours = 24;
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
    const hoursRaw = prompt('Срок жизни токена, часы (0 = бессрочно)', '24');
    if (hoursRaw === null) return;
    const hours = Number(hoursRaw.replace(',', '.'));
    const expiresIn =
      Number.isFinite(hours) && hours >= 0 ? Math.round(hours * 3600) : undefined;
    try {
      await api.rotateMachine(machine._id, token.trim(), expiresIn);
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
    <div class="sub">Аккаунты, под которыми сервер сам публикует задания из пулов.</div>
  </div>
  <button class="btn secondary" on:click={load}>Обновить</button>
</div>

{#if error}<div class="alert">{error}</div>{/if}

<div class="two-col">
  <form class="card" on:submit|preventDefault={create}>
    <h2>Добавить аккаунт</h2>
    <p class="muted" style="font-size:12px;margin-top:0">
      Сервер хранит токен и сам публикует в VK с IP сервера, поэтому токен должен быть
      действителен для этого IP. Через API токен не возвращается. Меняйте его вручную,
      когда он истечёт (например, раз в сутки), — следующий цикл подхватит новый токен.
    </p>

    <div class="field">
      <label for="name">Имя (необязательно)</label>
      <input id="name" type="text" bind:value={name} placeholder="например, node-01" />
    </div>
    <div class="field">
      <label for="token">VK access token</label>
      <textarea id="token" bind:value={accessToken} placeholder="вставьте access_token"></textarea>
    </div>
    <div class="field">
      <label for="hours">Срок жизни, часы (0 = бессрочно)</label>
      <input id="hours" type="number" min="0" step="1" bind:value={tokenHours} />
    </div>

    <button class="btn" type="submit" disabled={busy}>
      {busy ? 'Добавление…' : 'Добавить аккаунт'}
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
                <td>
                  {machine.name}
                  {#if machine.has_token === false}
                    <span class="muted"> · нет токена</span>
                  {:else if machine.token_expired}
                    <span class="muted"> · токен истёк</span>
                  {:else if machine.token_expires_at}
                    <div class="muted" style="font-size:12px">
                      до {formatDate(machine.token_expires_at)}
                    </div>
                  {/if}
                  {#if machine.daily_limit !== undefined}
                    <div class="muted" style="font-size:12px">
                      сегодня {machine.completed_today ?? 0}/{machine.daily_limit === 0
                        ? '∞'
                        : machine.daily_limit}
                    </div>
                  {/if}
                </td>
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
