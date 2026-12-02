<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type LinkGroup, type LinkItem } from '$lib/api';
  import { statusLabel } from '$lib/i18n';

  let links: LinkItem[] = [];
  let groups: LinkGroup[] = [];
  let url = '';
  let bulk = '';
  let linkGroup = '';
  let bulkGroup = '';
  let filterGroup = '';
  let error = '';
  let busy = false;
  let groupBusy = '';
  let imported = '';
  let showBulk = false;

  $: visibleLinks = filterGroup
    ? links.filter((link) => link.group === filterGroup)
    : links;

  async function load() {
    try {
      const [nextLinks, nextGroups] = await Promise.all([api.links(), api.linkGroups()]);
      links = nextLinks;
      groups = nextGroups;
      if (!linkGroup) linkGroup = groups[0]?.name ?? '';
      if (!bulkGroup) bulkGroup = linkGroup;
      if (filterGroup && !groups.some((group) => group.name === filterGroup)) {
        filterGroup = '';
      }
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function add() {
    if (!url.trim()) return;
    busy = true;
    try {
      await api.addLink(url.trim(), linkGroup.trim() || undefined);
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
      const result = await api.importLinks(urls, bulkGroup.trim() || undefined);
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

  async function toggleGroup(group: LinkGroup) {
    groupBusy = group.name;
    try {
      await api.setLinkGroupActive(group.name, !group.active);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      groupBusy = '';
    }
  }

  async function removeGroup(group: LinkGroup) {
    const message = `Удалить группу «${group.name}» и все её ссылки (${group.total})?`;
    if (!confirm(message)) return;
    groupBusy = group.name;
    try {
      const result = await api.deleteLinkGroup(group.name);
      imported = `Группа «${result.name}» удалена, ссылок: ${result.deleted_links}.`;
      if (filterGroup === group.name) filterGroup = '';
      if (linkGroup === group.name) linkGroup = '';
      if (bulkGroup === group.name) bulkGroup = '';
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    } finally {
      groupBusy = '';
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
  <h2>
    Ссылки ({visibleLinks.length}{filterGroup && visibleLinks.length !== links.length
      ? ` из ${links.length}`
      : ''})
  </h2>

  <div class="group-box">
    <div class="group-head">
      <strong>Группы ссылок</strong>
      <span class="muted">Отмеченные группы использует воркер</span>
    </div>
    {#if groups.length === 0}
      <div class="muted" style="font-size:12px;margin-top:6px">
        Групп пока нет — она появится при добавлении ссылок.
      </div>
    {:else}
      <div class="group-list">
        {#each groups as group}
          <div class="group-item" title={`Доступно ${group.available} из ${group.total}`}>
            <label class="group-check">
              <input
                type="checkbox"
                checked={group.active}
                disabled={groupBusy === group.name}
                on:change={() => toggleGroup(group)}
              />
              <span class="mono truncate">{group.name}</span>
            </label>
            <span class="badge available">{group.available}</span>
            <span class="muted">/ {group.total}</span>
            <button
              class="btn danger small group-delete"
              type="button"
              title="Удалить группу и все её ссылки"
              disabled={groupBusy === group.name}
              on:click={() => removeGroup(group)}
            >
              ×
            </button>
          </div>
        {/each}
      </div>
    {/if}
  </div>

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

  <datalist id="link-group-options">
    {#each groups as group}
      <option value={group.name}></option>
    {/each}
  </datalist>

  <form on:submit|preventDefault={add} style="margin-top:12px">
    <div class="row">
      <input
        type="text"
        bind:value={url}
        placeholder="https://vk.ru/goboblin"
        style="flex:1;min-width:160px"
      />
      <input
        type="text"
        bind:value={linkGroup}
        list="link-group-options"
        placeholder="Группа"
        title="Группа ссылки"
        style="width:160px"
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
      <div class="field">
        <label for="bulk-group">Группа</label>
        <input
          id="bulk-group"
          type="text"
          bind:value={bulkGroup}
          list="link-group-options"
          placeholder="Название группы"
        />
      </div>
      <button class="btn secondary" type="submit" disabled={busy}>Импортировать ссылки</button>
    </form>
  {/if}

  {#if links.length === 0}
    <div class="empty">Ссылок пока нет.</div>
  {:else}
    <div class="row" style="margin-top:10px">
      <label for="link-group-filter" style="margin:0">Показать группу</label>
      <select id="link-group-filter" bind:value={filterGroup} style="max-width:220px">
        <option value="">Все группы</option>
        {#each groups as group}
          <option value={group.name}>{group.name}</option>
        {/each}
      </select>
    </div>
    <div class="table-wrap panel-table">
      <table>
        <colgroup>
          <col />
          <col style="width:140px" />
          <col style="width:100px" />
          <col style="width:150px" />
        </colgroup>
        <thead>
          <tr>
            <th>Ссылка</th>
            <th>Группа</th>
            <th>Статус</th>
            <th>Действия</th>
          </tr>
        </thead>
        <tbody>
          {#each visibleLinks as link}
            <tr>
              <td class="truncate mono" title={link.url}>{link.url}</td>
              <td class="truncate" title={link.group}>{link.group}</td>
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
    {#if visibleLinks.length === 0}
      <div class="empty">В этой группе ссылок нет.</div>
    {/if}
  {/if}
</div>
