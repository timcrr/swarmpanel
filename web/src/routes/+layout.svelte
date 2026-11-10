<script lang="ts">
  import { onMount } from 'svelte';
  import { page } from '$app/stores';
  import { goto } from '$app/navigation';
  import { api, clearToken, getToken } from '$lib/api';
  import '../app.css';

  let ready = false;

  $: isLogin = $page.url.pathname.startsWith('/login');

  onMount(() => {
    if (!getToken() && !$page.url.pathname.startsWith('/login')) {
      goto('/login');
    }
    ready = true;
  });

  async function logout() {
    try {
      await api.logout();
    } catch {
      // Token may already be invalid/revoked; local sign-out still proceeds.
    }
    clearToken();
    goto('/login');
  }
</script>

{#if isLogin}
  <slot />
{:else if ready}
  <div class="shell">
    <aside class="sidebar">
      <div class="brand"><span class="dot"></span><span>SwarmPanel</span></div>
      <a class="nav-link" class:active={$page.url.pathname === '/'} href="/">
        <span class="label-text">Dashboard</span>
      </a>
      <a class="nav-link" class:active={$page.url.pathname.startsWith('/machines')} href="/machines">
        <span class="label-text">VK accounts</span>
      </a>
      <a class="nav-link" class:active={$page.url.pathname.startsWith('/settings')} href="/settings">
        <span class="label-text">Settings</span>
      </a>
      <div class="spacer"></div>
      <button class="btn secondary" on:click={logout}>Sign out</button>
    </aside>
    <main class="main">
      <slot />
    </main>
  </div>
{:else}
  <div class="loading">Loading…</div>
{/if}
