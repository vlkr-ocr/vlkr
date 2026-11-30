<script lang="ts">
  import { jobStore } from '$lib/stores/app.svelte';
  import {
    submitJob, getJob, getSchemas, errMsg, fmtAgo, jobBadge, ROUTES,
    type JobSummary, type Route,
  } from '$lib/api';
  import UploadZone from '$lib/components/UploadZone.svelte';
  import { goto } from '$app/navigation';
  import { base } from '$app/paths';
  import { onMount } from 'svelte';

  type FilterKey = 'ALL' | 'DONE' | 'WORKING' | 'ISSUES';

  let filter = $state<FilterKey>('ALL');
  let search = $state('');
  let uploading = $state(false);
  let uploadError = $state('');
  let docType = $state('');
  let route = $state<Route | ''>('');
  let types = $state<string[]>([]);

  let viewer = $state<{ job: JobSummary; text: string | null; error: string } | null>(null);
  let copied = $state(false);

  const FILTERS: Array<{ key: FilterKey; label: string }> = [
    { key: 'ALL',     label: 'Todos' },
    { key: 'DONE',    label: 'Listos' },
    { key: 'WORKING', label: 'En proceso' },
    { key: 'ISSUES',  label: 'Con problemas' },
  ];

  onMount(async () => {
    try {
      const s = await getSchemas();
      types = s.types.map(t => t.document_type ?? '').filter(Boolean);
    } catch { /* sin recetas: tipo libre */ }
  });

  function matchesFilter(j: JobSummary): boolean {
    switch (filter) {
      case 'DONE':    return j.state === 'done' && j.status === 'ok';
      case 'WORKING': return j.state === 'pending' || j.state === 'running';
      case 'ISSUES':  return j.state === 'failed' || (j.state === 'done' && (j.status !== 'ok' || !!j.needs_review));
      default:        return true;
    }
  }

  const filtered = $derived(
    jobStore.jobs.filter(j => {
      if (!matchesFilter(j)) return false;
      if (!search) return true;
      const q = search.toLowerCase();
      return (j.filename ?? '').toLowerCase().includes(q) || (j.document_type ?? '').toLowerCase().includes(q);
    })
  );

  const stats = $derived(jobStore.stats);

  async function onFiles(files: File[]) {
    uploading = true; uploadError = '';
    for (const file of files) {
      try {
        const q = await submitJob(file, { document_type: docType || undefined, route });
        const now = Math.floor(Date.now() / 1000);
        jobStore.upsert({
          job_id: q.job_id, state: q.state, status: null, filename: file.name,
          document_type: docType || null, created_at: now, updated_at: now,
          needs_review: null, backend: null, error: null,
        });
        jobStore.refreshOne(q.job_id);
      } catch (err) {
        uploadError = `No se pudo subir ${file.name}: ${errMsg(err)}`;
      }
    }
    uploading = false;
  }

  function needsReview(j: JobSummary): boolean {
    return j.state === 'done' && !!j.needs_review && !jobStore.isReviewed(j.job_id);
  }

  async function openText(j: JobSummary) {
    viewer = { job: j, text: null, error: '' };
    copied = false;
    try {
      const d = await getJob(j.job_id);
      if (viewer?.job.job_id === j.job_id) viewer = { job: j, text: d.result?.text ?? '', error: '' };
    } catch (e) {
      if (viewer?.job.job_id === j.job_id) viewer = { job: j, text: null, error: errMsg(e) };
    }
  }

  async function copyText() {
    if (!viewer?.text) return;
    await navigator.clipboard.writeText(viewer.text);
    copied = true;
    setTimeout(() => (copied = false), 1800);
  }

  function downloadText(filename: string | null, text: string) {
    const blob = new Blob([text], { type: 'text/plain;charset=utf-8' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = (filename ?? 'documento').replace(/\.[^.]+$/, '') + '.txt';
    a.click();
    URL.revokeObjectURL(a.href);
  }

  async function downloadJob(j: JobSummary) {
    try {
      const d = await getJob(j.job_id);
      downloadText(j.filename, d.result?.text ?? '');
    } catch (e) {
      uploadError = `No se pudo descargar: ${errMsg(e)}`;
    }
  }
</script>

<div class="page">
  <!-- Header -->
  <div class="page-header glass-heavy">
    <div>
      <h1 style="font-size:16px;font-weight:600;color:var(--cr-700)">Documentos</h1>
      <p style="font-size:11px;color:var(--studio-text-muted);margin-top:2px">
        Sube un documento y vlkr extrae el texto y los campos por ti
      </p>
    </div>
    <div style="display:flex;gap:10px;margin-left:auto">
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--gd-600)">{stats.ok}</span>
        <span class="stat-chip-lbl">listos</span>
      </div>
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--em-500)">{stats.running + stats.pending}</span>
        <span class="stat-chip-lbl">en proceso</span>
      </div>
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--cr-500)">{jobStore.hitlPending.length}</span>
        <span class="stat-chip-lbl">por revisar</span>
      </div>
    </div>
  </div>

  <div class="page-body">
    <!-- Upload hero -->
    <div class="upload-zone">
      <UploadZone onfiles={onFiles} />
      <div class="upload-opts">
        <label>
          <span>Tipo de documento</span>
          <input class="input" list="doc-types" placeholder="sin tipo" bind:value={docType} maxlength="64" />
          <datalist id="doc-types">
            {#each types as t}<option value={t}></option>{/each}
          </datalist>
        </label>
        <label>
          <span>Ruta</span>
          <select class="input" bind:value={route}>
            <option value="">la de la receta</option>
            {#each ROUTES as r}<option value={r}>{r}</option>{/each}
          </select>
        </label>
      </div>
      {#if uploading}
        <div style="display:flex;align-items:center;justify-content:center;gap:8px;margin-top:10px;font-size:12px;color:var(--studio-text-3)">
          <span class="spinner"></span>
          Subiendo tus documentos…
        </div>
      {/if}
      {#if uploadError}
        <p style="margin-top:8px;font-size:12px;color:var(--cr-500)">{uploadError}</p>
      {/if}
    </div>

    <!-- Toolbar -->
    <div class="toolbar">
      {#each FILTERS as f}
        <button class="filter-pill" class:active={filter === f.key} onclick={() => filter = f.key}>
          {f.label}
        </button>
      {/each}
      <input class="input" type="text" placeholder="Buscar documento o tipo…"
             bind:value={search} style="max-width:220px;margin-left:8px" />
      <span style="margin-left:auto;font-size:11px;color:var(--studio-text-muted)">
        {filtered.length} {filtered.length === 1 ? 'documento' : 'documentos'}
      </span>
    </div>

    {#if jobStore.error && !jobStore.authError}
      <p style="font-size:12px;color:var(--cr-500)">No se pudo cargar la lista: {jobStore.error}</p>
    {/if}

    <!-- Lista -->
    {#if filtered.length === 0}
      <div class="empty-state glass animate-in">
        <div style="font-size:32px;margin-bottom:10px;opacity:.35">🗂</div>
        <p style="color:var(--studio-text-2);font-size:13px">
          {!jobStore.loaded
            ? 'Cargando documentos…'
            : jobStore.jobs.length === 0
            ? 'Todavía no hay documentos. Arrastra uno arriba para empezar.'
            : 'No hay documentos que coincidan con este filtro.'}
        </p>
      </div>
    {:else}
      <div class="glass animate-in" style="overflow:hidden">
        <div style="overflow-x:auto">
          <table class="table-studio">
            <thead>
              <tr>
                <th>Documento</th>
                <th>Tipo</th>
                <th>Estado</th>
                <th>Lector</th>
                <th>Subido</th>
                <th style="text-align:right">Acciones</th>
              </tr>
            </thead>
            <tbody>
              {#each filtered as job (job.job_id)}
                {@const st = jobBadge(job)}
                {@const review = needsReview(job)}
                <tr class:row-alert={review}>
                  <td>
                    <div style="display:flex;align-items:center;gap:8px">
                      <span style="font-size:15px;opacity:.55">📄</span>
                      <span class="truncate" style="display:inline-block;max-width:240px;font-weight:500;color:var(--cr-700)" title={job.filename ?? job.job_id}>
                        {job.filename ?? job.job_id}
                      </span>
                    </div>
                  </td>
                  <td><span class="mono" style="font-size:11px;color:var(--studio-text-3)">{job.document_type ?? '—'}</span></td>
                  <td>
                    <span class={st.cls} title={job.error ?? ''}>{st.label}</span>
                    {#if job.state === 'done' && jobStore.isReviewed(job.job_id)}
                      <span class="badge badge-success" style="margin-left:4px">revisado</span>
                    {/if}
                  </td>
                  <td>
                    {#if job.state === 'running' || job.state === 'pending'}
                      <span class="spinner" style="width:11px;height:11px"></span>
                    {:else}
                      <span class="mono" style="font-size:11px;color:var(--studio-text-muted)">{job.backend ?? '—'}</span>
                    {/if}
                  </td>
                  <td>
                    <span style="font-size:11px;color:var(--studio-text-muted)">{fmtAgo(job.created_at)}</span>
                  </td>
                  <td style="text-align:right;white-space:nowrap">
                    {#if job.state === 'done'}
                      <button class="btn btn-ghost" style="padding:4px 10px;font-size:11px"
                              onclick={() => openText(job)}>
                        Ver texto
                      </button>
                      <button class="btn btn-ghost" style="padding:4px 10px;font-size:11px"
                              onclick={() => downloadJob(job)}>
                        ⬇ .txt
                      </button>
                      <button class="btn {review ? 'btn-secondary' : 'btn-ghost'}" style="padding:4px 10px;font-size:11px"
                              onclick={() => goto(`${base}/review/${job.job_id}`)}>
                        ✎ Revisar
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}
  </div>
</div>

<!-- Visor de texto -->
{#if viewer}
  <div class="overlay" role="button" tabindex="-1"
       onclick={(e) => { if (e.target === e.currentTarget) viewer = null; }}
       onkeydown={(e) => e.key === 'Escape' && (viewer = null)}>
    <div class="viewer glass-heavy animate-in">
      <div class="viewer-head">
        <div style="min-width:0">
          <div class="truncate" style="font-weight:600;color:var(--cr-700);font-size:14px" title={viewer.job.filename ?? ''}>
            {viewer.job.filename ?? viewer.job.job_id}
          </div>
          <div style="font-size:11px;color:var(--studio-text-muted);margin-top:1px">
            Texto extraído del documento
          </div>
        </div>
        <div style="display:flex;gap:6px;flex-shrink:0">
          <button class="btn btn-secondary" style="padding:5px 12px;font-size:12px" disabled={!viewer.text} onclick={copyText}>
            {copied ? '✓ Copiado' : 'Copiar'}
          </button>
          <button class="btn btn-secondary" style="padding:5px 12px;font-size:12px" disabled={viewer.text == null}
                  onclick={() => viewer && downloadText(viewer.job.filename, viewer.text ?? '')}>
            ⬇ Descargar
          </button>
          <button class="btn btn-ghost" style="padding:5px 10px;font-size:14px" onclick={() => viewer = null}>✕</button>
        </div>
      </div>
      <pre class="viewer-text">{viewer.error
        ? `No se pudo cargar: ${viewer.error}`
        : viewer.text == null
        ? 'Cargando…'
        : viewer.text || 'El documento no contiene texto legible.'}</pre>
    </div>
  </div>
{/if}

<style>
  .page { display: flex; flex-direction: column; height: 100vh; }

  .page-header {
    display: flex; align-items: center; flex-wrap: wrap; gap: 16px;
    padding: 16px 22px 14px;
    border-bottom: 1px solid rgba(193,18,31,0.10);
    flex-shrink: 0; margin: 0; border-radius: 0;
    border-top: none; border-left: none; border-right: none;
    backdrop-filter: blur(16px) saturate(180%);
    -webkit-backdrop-filter: blur(16px) saturate(180%);
  }

  .page-body {
    flex: 1; overflow-y: auto; padding: 18px 22px;
    display: flex; flex-direction: column; gap: 14px;
  }

  .stat-chip {
    display: flex; flex-direction: column; align-items: center; gap: 1px;
    padding: 6px 12px;
    background: rgba(255,255,255,0.60);
    border: 1px solid rgba(193,18,31,0.10);
    border-radius: 8px;
    backdrop-filter: blur(8px);
  }
  .stat-chip-val { font-family: var(--font-mono); font-size: 18px; font-weight: 700; line-height: 1.1; }
  .stat-chip-lbl { font-size: 9px; text-transform: uppercase; letter-spacing: .5px; color: var(--studio-text-muted); font-weight: 500; }

  .upload-opts {
    display: flex; gap: 12px; justify-content: center; flex-wrap: wrap;
    margin-top: 12px;
  }
  .upload-opts label { display: flex; flex-direction: column; gap: 3px; text-align: left; }
  .upload-opts label span {
    font-size: 9px; text-transform: uppercase; letter-spacing: .6px;
    color: var(--studio-text-muted); font-weight: 600;
  }
  .upload-opts .input { min-width: 180px; padding: 5px 10px; font-size: 12px; }

  .toolbar { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }

  .filter-pill {
    background: rgba(255,255,255,0.60);
    border: 1px solid rgba(193,18,31,0.14);
    color: var(--studio-text-2);
    border-radius: 20px; padding: 4px 12px;
    font-size: 12px; font-weight: 500; cursor: pointer;
    transition: all 0.12s;
    font-family: var(--font-sans);
    backdrop-filter: blur(6px);
  }
  .filter-pill:hover { background: rgba(255,241,240,0.80); border-color: rgba(193,18,31,0.25); color: var(--cr-600); }
  .filter-pill.active { background: rgba(193,18,31,0.09); border-color: rgba(193,18,31,0.30); color: var(--cr-600); font-weight: 600; }

  .empty-state { text-align: center; padding: 50px 20px; }

  :global(.row-alert td) { background: rgba(250,140,22,0.04) !important; }

  /* Visor */
  .overlay {
    position: fixed; inset: 0;
    background: rgba(45,0,0,0.28);
    backdrop-filter: blur(4px);
    display: flex; align-items: center; justify-content: center;
    z-index: 60; padding: 24px;
  }
  .viewer {
    width: min(760px, 100%);
    max-height: 84vh;
    display: flex; flex-direction: column;
    overflow: hidden;
  }
  .viewer-head {
    display: flex; align-items: center; justify-content: space-between; gap: 14px;
    padding: 14px 18px;
    border-bottom: 1px solid rgba(193,18,31,0.10);
  }
  .viewer-text {
    flex: 1; overflow: auto;
    padding: 16px 18px;
    font-family: var(--font-mono);
    font-size: 12.5px; line-height: 1.7;
    color: var(--studio-text);
    white-space: pre-wrap;
    word-break: break-word;
    margin: 0;
  }
</style>
