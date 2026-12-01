<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type LinkItem } from '$lib/api';
  import { statusLabel } from '$lib/i18n';

  let links: LinkItem[] = [];
  let url = '';
  let bulk = '';
  let error = '';
  let busy = false;
  let imported = '';
  let showBulk = false;

  async function load() {
    try {
      links = await api.links();
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function add() {
    if (!url.trim()) return;
    busy = true;
    try {
      await api.addLink(url.trim());
      url = '';
      imported = '';
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function importMany() {
    const urls = bulk
      .split(/\s+/)
      .map((v) => v.trim())
      .filter(Boolean);
    if (urls.length === 0) return;
    busy = true;
    imported = '';
    try {
      const result = await api.importLinks(urls);
      imported = `Добавлено ${result.inserted}, пропущено ${result.skipped}.`;
      bulk = '';
      showBulk = false;
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function toggleStatus(link: LinkItem) {
    const next = link.status === 'available' ? 'used' : 'available';
    try {
      await api.setLinkStatus(link._id, next);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function setAllStatus(status: 'used' | 'available') {
    const question =
      status === 'used' ? 'Отметить все ссылки использованными?' : 'Освободить все ссылки?';
    if (!confirm(question)) return;
    busy = true;
    try {
      await api.setAllLinkStatus(status);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      busy = false;
    }
  }

  async function edit(link: LinkItem) {
    const value = prompt('Изменить URL ссылки', link.url);
    if (value === null) return;
    const next = value.trim();
    if (!next || next === link.url) return;
    try {
      await api.updateLink(link._id, next);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function remove(id: string) {
    if (!confirm('Удалить эту ссылку?')) return;
    try {
      await api.deleteLink(id);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  onMount(() => {
    load();
    const timer = setInterval(load, 3000);
    return () => clearInterval(timer);
  });
</script>

<div class="card panel-card">
  <h2>Ссылки ({links.length})</h2>

  {#if links.length > 0}
    <div class="row" style="margin-top:12px">
      <button class="btn secondary" on:click={() => setAllStatus('used')} disabled={busy}>
        Использовать все
      </button>
      <button class="btn secondary" on:click={() => setAllStatus('available')} disabled={busy}>
        Освободить все
      </button>
    </div>
  {/if}

  {#if error}<div class="alert" style="margin-top:12px">{error}</div>{/if}
  {#if imported}<div class="muted" style="font-size:12px;margin-top:8px">{imported}</div>{/if}

  <form on:submit|preventDefault={add} style="margin-top:12px">
    <div class="row">
      <input
        type="text"
        bind:value={url}
        placeholder="https://vk.ru/goboblin"
        style="flex:1;min-width:160px"
      />
      <button class="btn" type="submit" disabled={busy}>Добавить</button>
      <button class="btn secondary" type="button" on:click={() => (showBulk = !showBulk)}>
        Bulk
      </button>
    </div>
  </form>

  {#if showBulk}
    <form on:submit|preventDefault={importMany} style="margin-top:10px">
      <div class="field">
        <label for="bulk">По одной VK ссылке в строке</label>
        <textarea
          id="bulk"
          bind:value={bulk}
          placeholder={'https://vk.ru/goboblin\nhttps://vk.com/club123'}
        ></textarea>
      </div>
      <button class="btn secondary" type="submit" disabled={busy}>Импортировать ссылки</button>
    </form>
  {/if}

  {#if links.length === 0}
    <div class="empty">Ссылок пока нет.</div>
  {:else}
    <div class="table-wrap panel-table">
      <table>
        <colgroup>
          <col />
          <col style="width:100px" />
          <col style="width:150px" />
        </colgroup>
        <thead>
          <tr>
            <th>Ссылка</th>
            <th>Статус</th>
            <th>Действия</th>
          </tr>
        </thead>
        <tbody>
          {#each links as link}
            <tr>
              <td class="truncate mono" title={link.url}>{link.url}</td>
              <td><span class="badge {link.status}">{statusLabel(link.status)}</span></td>
              <td>
                <div class="actions-stack">
                  <button class="btn secondary small" on:click={() => toggleStatus(link)}>
                    {link.status === 'available' ? 'Использовать' : 'Освободить'}
                  </button>
                  <button class="btn secondary small" on:click={() => edit(link)}>Изменить</button>
                  <button class="btn danger small" on:click={() => remove(link._id)}>Удалить</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
