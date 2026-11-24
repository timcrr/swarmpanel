<script lang="ts">
  import { onMount } from 'svelte';
  import { api, mediaUrl, type ContentItem } from '$lib/api';
  import { statusLabel } from '$lib/i18n';

  let contents: ContentItem[] = [];
  let text = '';
  let file: File | null = null;
  let fileInput: HTMLInputElement;
  let error = '';
  let busy = false;

  async function load() {
    try {
      contents = await api.contents();
      error = '';
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function add() {
    error = '';
    if (!text.trim() && !file) {
      error = 'Введите текст или выберите фото/видео.';
      return;
    }

    const form = new FormData();
    form.append('text', text);
    if (file) form.append('image', file);

    busy = true;
    try {
      await api.addContent(form);
      text = '';
      file = null;
      if (fileInput) fileInput.value = '';
      await load();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  function contentBadge(item: ContentItem): string {
    if (!item.mime) return 'текст';
    const hasText = (item.text ?? '').trim().length > 0;
    if (item.mime.startsWith('video/')) return hasText ? 'текст + видео' : 'видео';
    return hasText ? 'текст + фото' : 'фото';
  }

  async function toggleStatus(item: ContentItem) {
    const next = item.status === 'available' ? 'used' : 'available';
    try {
      await api.setContentStatus(item._id, next);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function edit(item: ContentItem) {
    const value = prompt('Изменить текст', item.text ?? '');
    if (value === null) return;
    const next = value.trim();
    if (next === (item.text ?? '')) return;
    if (!next && !item.mime) {
      alert('У этого контента нет файла — текст не может быть пустым.');
      return;
    }
    const form = new FormData();
    form.append('text', next);
    try {
      await api.updateContent(item._id, form);
      await load();
    } catch (e) {
      alert(e instanceof Error ? e.message : String(e));
    }
  }

  async function remove(id: string) {
    if (!confirm('Удалить этот контент?')) return;
    try {
      await api.deleteContent(id);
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
  <h2>Контент ({contents.length})</h2>
  <p class="muted" style="font-size:12px;margin-top:0">
    Контент общий: один и тот же пост могут брать все аккаунты. «Исключить» убирает
    элемент из пула, «Вернуть в пул» снова делает его доступным.
  </p>

  {#if error}<div class="alert" style="margin-top:12px">{error}</div>{/if}

  <form on:submit|preventDefault={add} style="margin-top:12px">
    <div class="field">
      <label for="text">Текст (необязательно, если есть файл)</label>
      <textarea id="text" bind:value={text} rows="2" placeholder="текст для публикации"></textarea>
    </div>
    <div class="row" style="align-items:flex-end">
      <div style="flex:1;min-width:140px">
        <label for="file">Изображение или видео (необязательно)</label>
        <input
          id="file"
          type="file"
          accept="image/*,video/*"
          bind:this={fileInput}
          on:change={(e) => (file = e.currentTarget.files?.[0] ?? null)}
        />
      </div>
      <button class="btn" type="submit" disabled={busy}>Добавить</button>
    </div>
  </form>

  {#if contents.length === 0}
    <div class="empty">Контент пока не добавлен.</div>
  {:else}
    <div class="table-wrap panel-table">
      <table>
        <colgroup>
          <col />
          <col style="width:110px" />
          <col style="width:100px" />
          <col style="width:150px" />
        </colgroup>
        <thead>
          <tr>
            <th>Контент</th>
            <th>Тип</th>
            <th>Статус</th>
            <th>Действия</th>
          </tr>
        </thead>
        <tbody>
          {#each contents as item}
            <tr>
              <td>
                <div class="row" style="flex-wrap:nowrap">
                  {#if item.mime}
                    {#if item.mime.startsWith('video/')}
                      <video
                        class="thumb"
                        src={mediaUrl(item._id)}
                        controls
                        muted
                        preload="metadata"
                      ></video>
                    {:else}
                      <img class="thumb" src={mediaUrl(item._id)} alt={item.filename ?? 'image'} />
                    {/if}
                  {/if}
                  <div class="truncate" style="min-width:0" title={item.text ?? ''}>{item.text}</div>
                </div>
              </td>
              <td>
                <span class="badge">{contentBadge(item)}</span>
                {#if item.filename}
                  <div class="muted truncate" title={item.filename}>{item.filename}</div>
                {/if}
              </td>
              <td><span class="badge {item.status}">{statusLabel(item.status)}</span></td>
              <td>
                <div class="actions-stack">
                  <button class="btn secondary small" on:click={() => toggleStatus(item)}>
                    {item.status === 'available' ? 'Исключить' : 'Вернуть в пул'}
                  </button>
                  <button class="btn secondary small" on:click={() => edit(item)}>Изменить</button>
                  <button class="btn danger small" on:click={() => remove(item._id)}>Удалить</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
