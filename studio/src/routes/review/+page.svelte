<script lang="ts">
  import { jobStore } from '$lib/stores/app.svelte';
  import { fmtAgo, jobBadge, type JobSummary } from '$lib/api';
  import { goto } from '$app/navigation';
  import { base } from '$app/paths';

  const pending = $derived(jobStore.hitlPending);
  const others = $derived(
    jobStore.jobs.filter(j => j.state === 'done' && !pending.some(p => p.job_id === j.job_id))
  );

  function open(j: JobSummary) {
    goto(`${base}/review/${j.job_id}`);
  }

  function statusText(j: JobSummary): string {
    if (j.status === 'unreadable') return 'Ilegible — puede pedir otra foto';
    if (j.status === 'review') return 'vlkr pidió una revisión humana';
    return 'Marcado para revisión';
  }
</script>

<div class="page">
  <div class="page-header glass-heavy">
    <div>
      <h1 style="font-size:16px;font-weight:600;color:var(--cr-700)">Revisión</h1>
      <p style="font-size:11px;color:var(--studio-text-muted);margin-top:2px">
        Corrige las lecturas dudosas — cada corrección alimenta el dataset de entrenamiento
      </p>
    </div>
    <div style="display:flex;gap:10px;margin-left:auto">
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--em-500)">{pending.length}</span>
        <span class="stat-chip-lbl">por revisar</span>
      </div>
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--gd-600)">{others.length}</span>
        <span class="stat-chip-lbl">leídos</span>
      </div>
    </div>
  </div>

  <div class="page-body">
    <!-- Pendientes de revisión -->
    <section>
      <h2 class="sec-title">Necesitan tu revisión</h2>
      {#if !jobStore.loaded}
        <div class="empty-state glass animate-in">
          <p style="color:var(--studio-text-2);font-size:13px"><span class="spinner"></span> Cargando documentos…</p>
        </div>
      {:else if pending.length === 0}
        <div class="empty-state glass animate-in">
          <div style="font-size:30px;margin-bottom:8px;opacity:.35">✅</div>
          <p style="color:var(--studio-text-2);font-size:13px">
            No hay documentos pendientes de revisión. ¡Todo al día!
          </p>
        </div>
      {:else}
        <div class="doc-grid">
          {#each pending as j (j.job_id)}
            {@const st = jobBadge(j)}
            <button class="doc-card glass animate-in" onclick={() => open(j)}>
              <div class="doc-head">
                <span style="font-size:16px;opacity:.55">📄</span>
                <span class="truncate doc-name" title={j.filename ?? j.job_id}>{j.filename ?? j.job_id}</span>
              </div>
              <div style="display:flex;align-items:center;gap:6px;margin-top:10px;flex-wrap:wrap">
                <span class={st.cls}>{st.label}</span>
                {#if j.document_type}<span class="type-tag">{j.document_type}</span>{/if}
              </div>
              <div class="doc-sub">{statusText(j)} · {fmtAgo(j.created_at)}</div>
              <div class="doc-cta">✎ Revisar ahora</div>
            </button>
          {/each}
        </div>
      {/if}
    </section>

    <!-- Otros documentos leídos -->
    {#if others.length > 0}
      <section>
        <h2 class="sec-title">Otros documentos leídos</h2>
        <div class="glass animate-in" style="overflow:hidden">
          <table class="table-studio">
            <thead>
              <tr>
                <th>Documento</th>
                <th>Tipo</th>
                <th>Resultado</th>
                <th style="text-align:right">Acciones</th>
              </tr>
            </thead>
            <tbody>
              {#each others as j (j.job_id)}
                {@const st = jobBadge(j)}
                <tr>
                  <td>
                    <div style="display:flex;align-items:center;gap:8px">
                      <span style="font-size:15px;opacity:.55">📄</span>
                      <span class="truncate" style="display:inline-block;max-width:280px;font-weight:500;color:var(--cr-700)" title={j.filename ?? j.job_id}>
                        {j.filename ?? j.job_id}
                      </span>
                      {#if jobStore.isReviewed(j.job_id)}
                        <span class="badge badge-success">✓ Revisado</span>
                      {/if}
                    </div>
                  </td>
                  <td><span class="mono" style="font-size:11px;color:var(--studio-text-3)">{j.document_type ?? '—'}</span></td>
                  <td><span class={st.cls}>{st.label}</span></td>
                  <td style="text-align:right">
                    <button class="btn btn-ghost" style="padding:4px 10px;font-size:11px" onclick={() => open(j)}>
                      ✎ Revisar
                    </button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </section>
    {/if}

    {#if jobStore.loaded && jobStore.jobs.length === 0}
      <div class="empty-state glass animate-in">
        <div style="font-size:30px;margin-bottom:8px;opacity:.35">🗂</div>
        <p style="color:var(--studio-text-2);font-size:13px">
          Todavía no hay documentos.
        </p>
        <a href="{base}/" class="btn btn-primary" style="margin-top:14px">Subir un documento</a>
      </div>
    {/if}
  </div>
</div>

<style>
  .page { display: flex; flex-direction: column; height: 100vh; }

  .page-header {
    display: flex; align-items: center; flex-wrap: wrap; gap: 16px;
    padding: 16px 22px 14px;
    border-bottom: 1px solid rgba(193,18,31,0.10);
    flex-shrink: 0; margin: 0; border-radius: 0;
    border-top: none; border-left: none; border-right: none;
  }

  .page-body {
    flex: 1; overflow-y: auto; padding: 18px 22px;
    display: flex; flex-direction: column; gap: 22px;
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

  .sec-title {
    font-size: 11px; text-transform: uppercase; letter-spacing: 1px;
    color: var(--studio-text-3); font-weight: 600; margin-bottom: 10px;
  }

  .doc-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 12px;
  }
  .doc-card {
    text-align: left; cursor: pointer; padding: 14px 16px;
    border-left: 3px solid var(--em-400);
    font-family: var(--font-sans);
    transition: transform var(--t-base) var(--ease-out), box-shadow var(--t-base) var(--ease-out);
  }
  .doc-card:hover { transform: translateY(-2px); }
  .doc-head { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .doc-name { font-size: 13px; font-weight: 600; color: var(--cr-700); flex: 1; }
  .doc-sub { margin-top: 8px; font-size: 11px; color: var(--studio-text-3); }
  .doc-cta {
    margin-top: 12px; font-size: 12px; font-weight: 500; color: var(--cr-500);
  }
  .type-tag {
    background: rgba(193,18,31,0.07); color: var(--cr-600);
    font-size: 10px; padding: 2px 7px; border-radius: 4px;
    border: 1px solid rgba(193,18,31,0.15);
    font-family: var(--font-mono);
  }

  .empty-state { text-align: center; padding: 44px 20px; }
</style>
