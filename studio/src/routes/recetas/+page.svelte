<script lang="ts">
  /**
   * Recetas — vista de solo lectura de GET /v1/schemas: qué tipos de documento
   * conoce el servidor, por qué ruta van, qué campos busca y cómo los valida.
   * Las recetas se editan en el YAML del servidor (VLKR_RECIPES_FILE).
   */
  import { getSchemas, errMsg, type Schemas, type Schema } from '$lib/api';
  import { onMount } from 'svelte';

  let schemas = $state<Schemas | null>(null);
  let loading = $state(true);
  let error = $state('');
  let search = $state('');

  async function reload() {
    loading = true; error = '';
    try { schemas = await getSchemas(); }
    catch (e) { error = `No se pudieron cargar las recetas: ${errMsg(e)}`; }
    finally { loading = false; }
  }

  onMount(reload);

  const list = $derived(
    (schemas?.types ?? []).filter(t => !search || (t.document_type ?? '').toLowerCase().includes(search.toLowerCase()))
  );

  function fieldRows(s: Schema) {
    return Object.entries(s.fields ?? {}).map(([name, f]) => ({
      name,
      ...f,
      required: f.required || s.required_fields.includes(name),
      validator: f.validator ?? s.validators?.[name] ?? null,
    }));
  }
</script>

<div class="page">
  <div class="page-header glass-heavy">
    <div>
      <h1 style="font-size:16px;font-weight:600;color:var(--cr-700)">Recetas</h1>
      <p style="font-size:11px;color:var(--studio-text-muted);margin-top:2px">
        Qué busca vlkr en cada tipo de documento — se editan en el archivo de recetas del servidor
      </p>
    </div>
    <div style="display:flex;gap:10px;margin-left:auto;align-items:center">
      <div class="stat-chip">
        <span class="stat-chip-val" style="color:var(--em-500)">{schemas?.types.length ?? '·'}</span>
        <span class="stat-chip-lbl">tipos</span>
      </div>
      <button class="btn btn-secondary" style="padding:6px 14px;font-size:12px" onclick={reload}>↻ Recargar</button>
    </div>
  </div>

  <div class="page-body">
    {#if error}
      <div class="err-banner glass">{error}</div>
    {/if}

    {#if loading}
      <div class="loading"><span class="spinner"></span> Cargando recetas…</div>
    {:else if schemas}
      <!-- Valores por defecto -->
      <div class="glass animate-in defaults">
        <div class="def-title">Por defecto</div>
        <div class="def-row">
          <span>Ruta <b class="mono">{schemas.defaults.route}</b></span>
          <span>Confianza mínima <b class="mono">{(schemas.defaults.min_confidence * 100).toFixed(0)}%</b></span>
          {#if schemas.defaults.required_fields.length}
            <span>Obligatorios <b class="mono">{schemas.defaults.required_fields.join(', ')}</b></span>
          {/if}
        </div>
      </div>

      <div class="toolbar">
        <input class="input" type="text" placeholder="Buscar tipo…" bind:value={search} style="max-width:220px" />
        <span style="margin-left:auto;font-size:11px;color:var(--studio-text-muted)">
          {list.length} {list.length === 1 ? 'tipo' : 'tipos'}
        </span>
      </div>

      {#if list.length === 0}
        <div class="empty-state glass animate-in">
          <div style="font-size:30px;margin-bottom:8px;opacity:.35">🧩</div>
          <p style="color:var(--studio-text-2);font-size:13px">
            {schemas.types.length === 0
              ? 'El servidor no tiene recetas por tipo. Configura VLKR_RECIPES_FILE para definirlas.'
              : 'Ningún tipo coincide con la búsqueda.'}
          </p>
        </div>
      {:else}
        {#each list as s (s.document_type)}
          {@const rows = fieldRows(s)}
          <section class="glass animate-in recipe">
            <div class="recipe-head">
              <span class="provider">{s.document_type}</span>
              <span class="meta">ruta <b class="mono">{s.route}</b></span>
              <span class="meta">confianza mínima <b class="mono">{(s.min_confidence * 100).toFixed(0)}%</b></span>
              <span class="meta">{rows.length} {rows.length === 1 ? 'campo' : 'campos'}</span>
            </div>
            {#if rows.length}
              <div style="overflow-x:auto">
                <table class="table-studio">
                  <thead>
                    <tr>
                      <th>Campo</th>
                      <th>Etiquetas</th>
                      <th>Patrón</th>
                      <th>Validador</th>
                      <th>Normaliza</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each rows as f (f.name)}
                      <tr>
                        <td>
                          <span class="mono" style="font-size:12px;font-weight:600;color:var(--cr-700)">{f.name}</span>
                          {#if f.required}<span class="badge badge-warning" style="margin-left:6px">obligatorio</span>{/if}
                        </td>
                        <td>
                          {#each f.labels ?? [] as l}<span class="label-chip">{l}</span>{:else}<span class="muted">—</span>{/each}
                        </td>
                        <td><code class="pattern" title={f.pattern ?? ''}>{f.pattern ?? '—'}</code></td>
                        <td><span class="mono" style="font-size:11px">{f.validator ?? '—'}</span></td>
                        <td><span class="mono" style="font-size:11px">{f.normalize ?? '—'}</span></td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {:else}
              <p class="muted" style="padding:10px 16px;font-size:12px">Sin campos: solo se extrae el texto.</p>
            {/if}
          </section>
        {/each}
      {/if}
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
    display: flex; flex-direction: column; gap: 12px;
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

  .toolbar { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }

  .err-banner { padding: 10px 14px; font-size: 12px; color: var(--cr-600); border-left: 3px solid var(--cr-500); }
  .loading { font-size: 12px; color: var(--studio-text-3); display: flex; align-items: center; gap: 8px; padding: 40px 0; justify-content: center; }
  .empty-state { text-align: center; padding: 50px 20px; }

  .defaults { padding: 12px 16px; }
  .def-title { font-size: 10px; text-transform: uppercase; letter-spacing: 1px; color: var(--studio-text-3); font-weight: 600; margin-bottom: 6px; }
  .def-row { display: flex; gap: 18px; flex-wrap: wrap; font-size: 12px; color: var(--studio-text-2); }
  .def-row b { color: var(--cr-700); font-weight: 600; }

  .recipe { overflow: hidden; }
  .recipe-head {
    display: flex; align-items: center; gap: 14px; flex-wrap: wrap;
    padding: 11px 16px; border-bottom: 1px solid rgba(193,18,31,0.08);
  }
  .meta { font-size: 11px; color: var(--studio-text-3); }
  .meta b { color: var(--studio-text); font-weight: 600; }
  .provider {
    background: rgba(193,18,31,0.07); color: var(--cr-600);
    font-size: 12px; font-weight: 600; padding: 2px 9px; border-radius: 4px;
    border: 1px solid rgba(193,18,31,0.15);
    font-family: var(--font-mono);
  }
  .label-chip {
    display: inline-block; margin: 1px 4px 1px 0;
    font-size: 10px; padding: 1px 6px; border-radius: 10px;
    background: rgba(255,255,255,0.7); border: 1px solid rgba(193,18,31,0.14);
    color: var(--studio-text-2);
  }
  .pattern {
    font-family: var(--font-mono); font-size: 10px; color: var(--studio-text-2);
    display: inline-block; max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
    vertical-align: middle;
  }
  .muted { color: var(--studio-text-muted); font-size: 11px; }
</style>
