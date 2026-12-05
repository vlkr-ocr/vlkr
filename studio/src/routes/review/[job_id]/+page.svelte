<script lang="ts">
  /**
   * Revisión de un documento — el corazón de VLKR Studio.
   *
   * Flujo:
   *   1. GET /v1/jobs/{id} (resultado) y GET /v1/jobs/{id}/input (original)
   *   2. DocViewer pinta el original con las cajas de campos y palabras
   *   3. El revisor corrige campos y/o el texto
   *   4. "Guardar" → POST /v1/corrections (opcionalmente como gold)
   */
  import { page } from '$app/stores';
  import { base } from '$app/paths';
  import { onMount } from 'svelte';
  import { jobStore, trainingStore } from '$lib/stores/app.svelte';
  import {
    getJob, getSchemas, fetchJobInput, postCorrection, errMsg, fmtMs, jobBadge,
    type JobDetail, type Schema,
  } from '$lib/api';
  import DocViewer, { type OverlayBox } from '$lib/components/DocViewer.svelte';

  const job_id = $page.params.job_id ?? '';
  const REVIEWER_KEY = 'vlkr.reviewer';

  let job = $state<JobDetail | null>(null);
  let schema = $state<Schema | null>(null);
  let doc = $state<{ url: string; mime: string; text?: string } | null>(null);
  let docError = $state('');
  let loading = $state(true);
  let loadError = $state('');

  let edits = $state<Record<string, string>>({});
  let textValue = $state('');
  let tab = $state<'FIELDS' | 'TEXT' | 'WORDS'>('FIELDS');
  let showWords = $state(false);
  let selectedId = $state<string | null>(null);

  let reviewer = $state('');
  let gold = $state(false);
  let sending = $state(false);
  let sendStatus = $state('');
  let sendOk = $state(false);

  const result = $derived(job?.result ?? null);
  const originalText = $derived(result?.text ?? '');

  /** Campos del resultado más los de la receta que no aparecieron. */
  const fieldNames = $derived.by(() => {
    const names = new Set(Object.keys(result?.fields ?? {}));
    for (const n of Object.keys(schema?.fields ?? {})) names.add(n);
    for (const n of schema?.required_fields ?? []) names.add(n);
    return [...names];
  });

  function original(name: string): string {
    return result?.fields?.[name]?.value ?? '';
  }

  const changedFields = $derived(
    Object.fromEntries(fieldNames.filter(n => (edits[n] ?? '') !== original(n)).map(n => [n, edits[n] ?? '']))
  );
  const changedCount = $derived(Object.keys(changedFields).length);
  const textChanged = $derived(result != null && textValue !== originalText);

  const words = $derived((result?.words ?? []).map((w, i) => ({ ...w, id: `w:${i}` })));

  const boxes = $derived.by(() => {
    const out: OverlayBox[] = [];
    for (const [name, f] of Object.entries(result?.fields ?? {})) {
      if (f.bbox && (f.page ?? 1) === 1) {
        out.push({ id: `f:${name}`, bbox: f.bbox, kind: 'field', label: `${name}: ${f.value}`, valid: f.valid, confidence: f.confidence });
      }
    }
    if (showWords || tab === 'WORDS') {
      for (const w of words) {
        if (w.bbox && (w.page ?? 1) === 1) {
          out.push({ id: w.id, bbox: w.bbox, kind: 'word', label: w.text, confidence: w.confidence });
        }
      }
    }
    // Las palabras debajo, los campos encima.
    return out.sort((a, b) => (a.kind === b.kind ? 0 : a.kind === 'word' ? -1 : 1));
  });

  const confColor = (c?: number) =>
    c == null ? 'var(--studio-text-muted)' : c >= .85 ? 'var(--gd-600)' : c >= .70 ? 'var(--em-500)' : 'var(--cr-500)';

  onMount(() => {
    try { reviewer = localStorage.getItem(REVIEWER_KEY) ?? ''; } catch { /* sin almacenamiento */ }
    let objectUrl = '';
    (async () => {
      loading = true;
      try {
        job = await getJob(job_id);
        // Si ya lo corrigieron, se abre con lo corregido; "cambiado" sigue comparando con lo leído.
        textValue = job.review?.text ?? job.result?.text ?? '';
        edits = job.fields_final
          ?? Object.fromEntries(Object.entries(job.result?.fields ?? {}).map(([k, v]) => [k, v.value]));
        if (job.document_type) {
          getSchemas()
            .then(s => { schema = s.types.find(t => t.document_type === job?.document_type) ?? null; })
            .catch(() => {});
        }
      } catch (e) {
        loadError = errMsg(e);
      } finally {
        loading = false;
      }
      try {
        doc = await fetchJobInput(job_id);
        objectUrl = doc.url;
      } catch (e) {
        docError = errMsg(e);
      }
    })();
    trainingStore.loadStats();
    return () => { if (objectUrl) URL.revokeObjectURL(objectUrl); };
  });

  function selectBox(id: string) {
    selectedId = id;
    if (id.startsWith('f:')) {
      tab = 'FIELDS';
      document.getElementById(`field-${id.slice(2)}`)?.focus();
    } else if (id.startsWith('w:')) {
      tab = 'WORDS';
      document.getElementById(id)?.scrollIntoView({ block: 'nearest' });
    }
  }

  function resetField(name: string) {
    edits = { ...edits, [name]: original(name) };
  }

  async function save() {
    if (!result) return;
    let fields: Record<string, string> = { ...changedFields };
    let text: string | undefined = textChanged ? textValue : undefined;
    // Sin cambios: guardar la lectura como confirmada (útil con gold).
    if (Object.keys(fields).length === 0 && text === undefined) {
      fields = Object.fromEntries(Object.entries(result.fields).map(([k, v]) => [k, v.value]));
      if (Object.keys(fields).length === 0) text = originalText;
    }
    sending = true; sendStatus = '';
    try {
      try { localStorage.setItem(REVIEWER_KEY, reviewer.trim()); } catch { /* sin almacenamiento */ }
      await postCorrection({
        job_id,
        fields: Object.keys(fields).length ? fields : undefined,
        text,
        reviewer: reviewer.trim() || undefined,
        gold,
      });
      jobStore.markReviewed(job_id);
      await trainingStore.loadStats();
      const n = Object.keys(changedFields).length;
      sendOk = true;
      sendStatus = n || textChanged
        ? `✓ Corrección guardada (${n} ${n === 1 ? 'campo' : 'campos'}${textChanged ? ' y el texto' : ''})${gold ? ' como gold' : ''}`
        : `✓ Lectura confirmada sin cambios${gold ? ' como gold' : ''}`;
    } catch (e) {
      sendOk = false;
      sendStatus = `Error: ${errMsg(e)}`;
    } finally {
      sending = false;
    }
  }
</script>

<div class="review-page">
  <!-- Header -->
  <div class="rh glass-heavy">
    <div class="rh-left">
      <a href="{base}/review" class="back">← Revisión</a>
      <div class="rh-title">
        <span class="filename truncate" title={job?.filename ?? job_id}>{job?.filename ?? job_id}</span>
        {#if job}<span class={jobBadge(job).cls}>{jobBadge(job).label}</span>{/if}
        {#if result?.route.backend}<span class="engine-badge">{result.route.backend}</span>{/if}
        {#if job?.document_type}<span class="engine-badge">{job.document_type}</span>{/if}
      </div>
      {#if result}
        <div class="rh-meta">
          <span style="color:{confColor(result.confidence)};font-weight:600">
            {result.confidence != null ? (result.confidence * 100).toFixed(0) + '% de confianza' : 'sin confianza'}
          </span>
          · nivel {result.route.tier}{result.route.escalated ? ' (escalado)' : ''}
          · ruta {result.route.route}
          · {fmtMs(result.timing_ms)}
          · {result.cost.pages} {result.cost.pages === 1 ? 'página' : 'páginas'}
          {#if result.cost.left_server}· <span style="color:var(--em-600)">salió del servidor</span>{/if}
        </div>
      {/if}
    </div>
    <div class="rh-right">
      {#if changedCount > 0 || textChanged}
        <span class="badge badge-success">{changedCount} {changedCount === 1 ? 'campo' : 'campos'}{textChanged ? ' + texto' : ''}</span>
      {/if}
      <button class="btn btn-primary" style="padding:7px 16px;font-size:12px" disabled={sending || !result} onclick={save}>
        {sending ? 'Guardando…' : changedCount > 0 || textChanged ? 'Guardar corrección' : 'Confirmar lectura'}
      </button>
    </div>
  </div>

  {#if sendStatus}
    <div class="status-bar" class:status-ok={sendOk} class:status-err={!sendOk}>{sendStatus}</div>
  {/if}

  {#if result && ((result.review_reasons?.length ?? 0) > 0 || (result.warnings?.length ?? 0) > 0)}
    <div class="reasons">
      {#each result.review_reasons ?? [] as r}<span class="reason">⚠ {r}</span>{/each}
      {#each result.warnings ?? [] as w}<span class="reason warn">ℹ {w}</span>{/each}
    </div>
  {/if}

  <!-- Progreso hacia el umbral de entrenamiento -->
  {#if trainingStore.correctionStats}
    {@const s = trainingStore.correctionStats}
    <div class="training-mini">
      <span class="tm-label">Documentos corregidos:</span>
      <div class="progress-track" style="width:110px">
        <div class="progress-fill" style="width:{trainingStore.progressPct}%"></div>
      </div>
      <span class="tm-count">{s.jobs_corrected}/{s.training_threshold}</span>
      <span class="tm-label">· {s.gold} gold</span>
    </div>
  {/if}

  <!-- Body -->
  {#if loading}
    <div class="loading-state"><span class="spinner"></span> Cargando documento…</div>
  {:else if loadError}
    <div class="loading-state" style="color:var(--cr-500)">No se pudo cargar el trabajo: {loadError}</div>
  {:else if job && !result}
    <div class="loading-state">
      {job.state === 'failed' ? `La lectura falló: ${job.error ?? 'sin detalle'}` : 'El documento todavía se está leyendo…'}
    </div>
  {:else}
    <div class="review-body">
      <!-- Visor del documento -->
      <div class="viewer-col">
        {#if docError}
          <div class="glass doc-err">No se pudo cargar el original: {docError}</div>
        {:else}
          <DocViewer src={doc?.url ?? ''} mime={doc?.mime ?? ''} text={doc?.text} {boxes} {selectedId} onselect={selectBox} />
        {/if}
        {#if doc?.mime.startsWith('image/')}
          <label class="words-toggle">
            <input type="checkbox" bind:checked={showWords} /> Mostrar cajas de palabras ({words.filter(w => w.bbox).length})
          </label>
        {/if}
      </div>

      <!-- Editor -->
      <div class="editor-col glass">
        <div class="region-filters">
          <button class="rf" class:active={tab === 'FIELDS'} onclick={() => tab = 'FIELDS'}>
            Campos ({fieldNames.length})
          </button>
          <button class="rf" class:active={tab === 'TEXT'} onclick={() => tab = 'TEXT'}>
            Texto{textChanged ? ' ✎' : ''}
          </button>
          <button class="rf" class:active={tab === 'WORDS'} onclick={() => tab = 'WORDS'}>
            Palabras ({words.length})
          </button>
        </div>

        <div class="region-list">
          {#if tab === 'FIELDS'}
            {#each fieldNames as name (name)}
              {@const f = result?.fields?.[name]}
              {@const changed = (edits[name] ?? '') !== original(name)}
              {@const required = schema?.required_fields?.includes(name) || schema?.fields?.[name]?.required}
              <div class="field-item" class:selected={selectedId === `f:${name}`} class:corrected={changed}
                   class:low={f?.valid === false && !changed} class:missing={!f && !changed}>
                <div class="fi-head">
                  <label class="fi-name mono" for="field-{name}">{name}{required ? ' *' : ''}</label>
                  <div class="ri-meta">
                    {#if !f}<span class="tag tag-warn">falta</span>{/if}
                    {#if f?.valid === true}<span class="tag tag-ok">válido</span>{/if}
                    {#if f?.valid === false}<span class="tag tag-err">no válido</span>{/if}
                    {#if f?.confidence != null}
                      <span style="color:{confColor(f.confidence)};font-family:var(--font-mono);font-size:10px;font-weight:600">
                        {(f.confidence * 100).toFixed(0)}%
                      </span>
                    {/if}
                  </div>
                </div>
                <div class="fi-row">
                  <input id="field-{name}" class="input fi-input mono" bind:value={edits[name]}
                         placeholder={f ? '' : 'valor que debió leerse'}
                         onfocus={() => (selectedId = f?.bbox ? `f:${name}` : selectedId)} />
                  {#if changed}
                    <button class="btn btn-ghost" style="padding:3px 7px;font-size:11px" title="Deshacer" onclick={() => resetField(name)}>↺</button>
                  {/if}
                </div>
                {#if changed && f}
                  <div class="fi-orig">Leído: <span class="mono">{f.value || '(vacío)'}</span></div>
                {/if}
              </div>
            {:else}
              <div class="ri-empty">Este documento no tiene campos. Corrige el texto en la pestaña Texto.</div>
            {/each}
          {:else if tab === 'TEXT'}
            <div class="text-wrap">
              <textarea class="textarea text-edit mono" bind:value={textValue} spellcheck="false"></textarea>
              {#if textChanged}
                <button class="btn btn-ghost" style="padding:3px 10px;font-size:11px;align-self:flex-start" onclick={() => (textValue = originalText)}>↺ Deshacer cambios del texto</button>
              {/if}
            </div>
          {:else}
            {#each words as w (w.id)}
              <div id={w.id} class="region-item" class:selected={selectedId === w.id}
                   class:low={(w.confidence ?? 1) < 0.75}
                   role="button" tabindex="0"
                   onclick={() => (selectedId = w.id)}
                   onkeydown={(e) => e.key === 'Enter' && (selectedId = w.id)}>
                <div class="ri-text">{w.text}</div>
                <div class="ri-meta">
                  <span style="color:{confColor(w.confidence)};font-family:var(--font-mono);font-size:10px;font-weight:600">
                    {w.confidence != null ? (w.confidence * 100).toFixed(0) + '%' : '—'}
                  </span>
                  {#if w.page > 1}<span class="tag">p{w.page}</span>{/if}
                </div>
              </div>
            {:else}
              <div class="ri-empty">El lector no devolvió palabras con posición.</div>
            {/each}
          {/if}
        </div>

        <div class="save-box">
          <input class="input" placeholder="Revisor (opcional)" bind:value={reviewer} maxlength="100" style="font-size:12px;padding:5px 9px" />
          <label class="gold">
            <input type="checkbox" bind:checked={gold} /> Marcar como gold
          </label>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
.review-page { display: flex; flex-direction: column; height: 100vh; overflow: hidden; }

.rh {
  padding: 12px 20px;
  border-bottom: 1px solid rgba(193,18,31,0.10);
  display: flex; align-items: center; justify-content: space-between; gap: 16px;
  flex-shrink: 0; margin: 0; border-radius: 0;
  border-top: none; border-left: none; border-right: none;
}
.rh-left { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.back { font-size: 11px; color: var(--studio-text-3); text-decoration: none; margin-bottom: 2px; transition: color var(--t-fast); }
.back:hover { color: var(--cr-500); }
.rh-title { display: flex; align-items: center; gap: 8px; min-width: 0; flex-wrap: wrap; }
.filename { font-size: 14px; font-weight: 600; color: var(--cr-700); max-width: 420px; }
.engine-badge {
  background: rgba(193,18,31,0.08); color: var(--cr-600);
  font-size: 10px; padding: 2px 7px; border-radius: 4px;
  font-family: var(--font-mono); border: 1px solid rgba(193,18,31,0.15);
  flex-shrink: 0;
}
.rh-meta { font-size: 11px; color: var(--studio-text-3); display: flex; gap: 6px; flex-wrap: wrap; }
.rh-right { display: flex; align-items: center; gap: 10px; flex-shrink: 0; }

.status-bar { padding: 7px 20px; font-size: 12px; flex-shrink: 0; }

.reasons {
  display: flex; flex-wrap: wrap; gap: 6px;
  padding: 7px 20px; flex-shrink: 0;
  background: rgba(250,140,22,0.07);
  border-bottom: 1px solid rgba(250,140,22,0.20);
}
.reason { font-size: 11px; color: #ad4e00; }
.reason.warn { color: var(--studio-text-3); }

.training-mini {
  display: flex; align-items: center; gap: 8px;
  padding: 6px 20px;
  background: rgba(255,255,255,0.55);
  border-bottom: 1px solid rgba(193,18,31,0.08);
  flex-shrink: 0;
  backdrop-filter: blur(8px);
}
.tm-label { font-size: 11px; color: var(--studio-text-3); white-space: nowrap; }
.tm-count { font-family: var(--font-mono); font-size: 11px; color: var(--studio-text-2); white-space: nowrap; }

.loading-state {
  display: flex; align-items: center; justify-content: center; flex: 1;
  gap: 10px; color: var(--studio-text-3); font-size: 13px; padding: 20px;
}

.review-body {
  display: grid; grid-template-columns: minmax(0, 1fr) 360px;
  flex: 1; overflow: hidden; gap: 14px; padding: 14px 20px 18px;
}
@media (max-width: 900px) {
  .review-body { grid-template-columns: 1fr; overflow-y: auto; }
  .viewer-col { max-height: 50vh; }
}
.viewer-col { overflow-y: auto; min-width: 0; display: flex; flex-direction: column; gap: 8px; }
.doc-err { padding: 40px 20px; text-align: center; font-size: 12px; color: var(--cr-500); }
.words-toggle { font-size: 11px; color: var(--studio-text-3); display: flex; align-items: center; gap: 6px; }
.editor-col { display: flex; flex-direction: column; overflow: hidden; }

.region-filters { display: flex; border-bottom: 1px solid rgba(193,18,31,0.10); flex-shrink: 0; }
.rf {
  flex: 1; background: transparent; border: none;
  border-bottom: 2px solid transparent;
  color: var(--studio-text-3);
  padding: 9px 4px; font-size: 11px; font-weight: 500;
  cursor: pointer; transition: all var(--t-fast);
  font-family: var(--font-sans);
}
.rf:hover { color: var(--cr-600); }
.rf.active { color: var(--cr-500); border-bottom-color: var(--cr-500); font-weight: 600; }

.region-list { flex: 1; overflow-y: auto; }

.field-item {
  padding: 9px 14px;
  border-bottom: 1px solid rgba(193,18,31,0.06);
  border-left: 2px solid transparent;
  display: flex; flex-direction: column; gap: 5px;
}
.field-item.selected { background: rgba(193,18,31,0.05); border-left-color: var(--cr-500); }
.field-item.corrected { background: rgba(255,197,61,0.08); }
.field-item.low { background: rgba(250,140,22,0.06); }
.field-item.missing { background: rgba(250,140,22,0.04); }
.fi-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.fi-name { font-size: 11px; font-weight: 600; color: var(--cr-700); }
.fi-row { display: flex; gap: 4px; align-items: center; }
.fi-input { flex: 1; font-size: 12px; padding: 5px 8px; }
.fi-orig { font-size: 10px; color: var(--studio-text-muted); }

.tag {
  font-size: 9px; padding: 1px 6px; border-radius: 3px;
  border: 1px solid rgba(0,0,0,0.08); color: var(--studio-text-3);
  text-transform: uppercase; letter-spacing: .4px; font-weight: 600;
}
.tag-ok { color: var(--gd-600); border-color: rgba(56,158,13,0.3); }
.tag-err { color: var(--cr-500); border-color: rgba(193,18,31,0.3); }
.tag-warn { color: var(--em-600); border-color: rgba(250,140,22,0.35); }

.text-wrap { display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; height: 100%; }
.text-edit { flex: 1; min-height: 320px; font-size: 12px; line-height: 1.6; resize: vertical; }

.region-item {
  padding: 8px 14px; cursor: pointer;
  border-bottom: 1px solid rgba(193,18,31,0.06);
  display: flex; align-items: flex-start; justify-content: space-between; gap: 8px;
  transition: background var(--t-fast);
  border-left: 2px solid transparent;
}
.region-item:hover { background: rgba(255,241,240,0.55); }
.region-item.selected { background: rgba(193,18,31,0.07); border-left-color: var(--cr-500); }
.region-item.low { background: rgba(250,140,22,0.06); }
.ri-text {
  font-size: 12px; color: var(--studio-text-2);
  font-family: var(--font-mono); line-height: 1.4;
  flex: 1; word-break: break-word; max-height: 3em; overflow: hidden;
}
.ri-meta { display: flex; align-items: center; gap: 4px; flex-shrink: 0; }
.ri-empty { padding: 20px; text-align: center; color: var(--studio-text-muted); font-size: 12px; }

.save-box {
  display: flex; align-items: center; gap: 10px; flex-wrap: wrap;
  padding: 10px 14px; border-top: 1px solid rgba(193,18,31,0.10); flex-shrink: 0;
}
.save-box .input { flex: 1; min-width: 120px; }
.gold { font-size: 12px; color: var(--studio-text-2); display: flex; align-items: center; gap: 5px; white-space: nowrap; }
</style>
