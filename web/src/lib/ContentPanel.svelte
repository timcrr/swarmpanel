<script lang="ts">
  import { onMount } from 'svelte';
  import { api, mediaUrl, type ContentItem } from '$lib/api';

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
    if (!text.trim()) {
      error = 'Enter some text.';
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
    const value = prompt('Edit text', item.text ?? '');
    if (value === null) return;
    const next = value.trim();
    if (!next || next === item.text) return;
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
    if (!confirm('Delete this content item?')) return;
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
  <h2>Content ({contents.length})</h2>

  {#if error}<div class="alert" style="margin-top:12px">{error}</div>{/if}

  <form on:submit|preventDefault={add} style="margin-top:12px">
    <div class="field">
      <label for="text">Text (used for uniqueness)</label>
      <textarea id="text" bind:value={text} rows="2" placeholder="text to post"></textarea>
    </div>
    <div class="row" style="align-items:flex-end">
      <div style="flex:1;min-width:140px">
        <label for="file">Image (optional)</label>
        <input
          id="file"
          type="file"
          accept="image/*"
          bind:this={fileInput}
          on:change={(e) => (file = e.currentTarget.files?.[0] ?? null)}
        />
      </div>
      <button class="btn" type="submit" disabled={busy}>Add</button>
    </div>
  </form>

  {#if contents.length === 0}
    <div class="empty">No content yet.</div>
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
            <th>Content</th>
            <th>Type</th>
            <th>Status</th>
            <th>Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each contents as item}
            <tr>
              <td>
                <div class="row" style="flex-wrap:nowrap">
                  {#if item.mime}
                    <img class="thumb" src={mediaUrl(item._id)} alt={item.filename ?? 'image'} />
                  {/if}
                  <div class="truncate" style="min-width:0" title={item.text ?? ''}>{item.text}</div>
                </div>
              </td>
              <td>
                <span class="badge">{item.mime ? 'text + image' : 'text'}</span>
                {#if item.filename}
                  <div class="muted truncate" title={item.filename}>{item.filename}</div>
                {/if}
              </td>
              <td><span class="badge {item.status}">{item.status}</span></td>
              <td>
                <div class="actions-stack">
                  <button class="btn secondary small" on:click={() => toggleStatus(item)}>
                    {item.status === 'available' ? 'Mark used' : 'Mark available'}
                  </button>
                  <button class="btn secondary small" on:click={() => edit(item)}>Edit</button>
                  <button class="btn danger small" on:click={() => remove(item._id)}>Delete</button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
