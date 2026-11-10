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

<svelte:head><title>Sign in · SwarmPanel</title></svelte:head>

<div class="login-wrap">
  <form class="login-card" on:submit|preventDefault={submit}>
    <h1>SwarmPanel</h1>
    <p>Sign in to manage your swarm.</p>

    {#if error}<div class="alert">{error}</div>{/if}

    <div class="field">
      <label for="username">Username</label>
      <input id="username" type="text" bind:value={username} autocomplete="username" />
    </div>
    <div class="field">
      <label for="password">Password</label>
      <input
        id="password"
        type="password"
        bind:value={password}
        autocomplete="current-password"
        placeholder="••••••••"
      />
    </div>

    <button class="btn" type="submit" disabled={loading} style="width:100%">
      {loading ? 'Signing in…' : 'Sign in'}
    </button>
  </form>
</div>
