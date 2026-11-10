<script lang="ts">
  import { goto } from '$app/navigation';
  import { api, setToken } from '$lib/api';

  let username = 'admin';
  let password = '';
  let error = '';
  let loading = false;

  async function submit() {
    error = '';
    loading = true;
    try {
      const result = await api.login(username, password);
      setToken(result.token);
      goto('/');
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }
</script>

<svelte:head><title>Вход · SwarmPanel</title></svelte:head>

<div class="login-wrap">
  <form class="login-card" on:submit|preventDefault={submit}>
    <h1>SwarmPanel</h1>
    <p>Войдите, чтобы управлять роем.</p>

    {#if error}<div class="alert">{error}</div>{/if}

    <div class="field">
      <label for="username">Логин</label>
      <input id="username" type="text" bind:value={username} autocomplete="username" />
    </div>
    <div class="field">
      <label for="password">Пароль</label>
      <input
        id="password"
        type="password"
        bind:value={password}
        autocomplete="current-password"
        placeholder="••••••••"
      />
    </div>

    <button class="btn" type="submit" disabled={loading} style="width:100%">
      {loading ? 'Вход…' : 'Войти'}
    </button>
  </form>
</div>
