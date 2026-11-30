<script lang="ts">
  import { onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import { base } from '$app/paths';
  import { jobStore } from '$lib/stores/app.svelte';
  import {
    getHealth, getAnalytics, getPools, getModels, getApiKey, setApiKey, apiKeySource, apiUrl,
    errMsg, fmtMs, fmtPct, fmtUnix,
    type Health, type AnalyticsSummary, type PoolsInfo, type ModelsInfo,
  } from '$lib/api';

  let health = $state<Health>({ status: 'connecting' });
  let analytics = $state<AnalyticsSummary | null>(null);
  let analyticsDays = $state(7);
  let pools = $state<PoolsInfo | null>(null);
  let models = $state<ModelsInfo | null>(null);
  let lastRefresh = $state<Date | null>(null);
  let errors = $state<string[]>([]);

  let keyInput = $state('');
  let keySource = $state<'usuario' | 'host' | 'ninguna'>('ninguna');
  let keyMsg = $state('');

  async function refresh() {
    const [h, a, p, m] = await Promise.allSettled([
      getHealth(), getAnalytics(analyticsDays), getPools(), getModels(),
    ]);
    const errs: string[] = [];
    if (h.status === 'fulfilled') health = h.value;
    if (a.status === 'fulfilled') analytics = a.value; else errs.push(`Analítica: ${errMsg(a.reason)}`);
    if (p.status === 'fulfilled') pools = p.value; else errs.push(`Workers: ${errMsg(p.reason)}`);
    if (m.status === 'fulfilled') models = m.value; else errs.push(`Backends: ${errMsg(m.reason)}`);
    errors = [...new Set(errs)];
    lastRefresh = new Date();
    jobStore.refresh();
  }

  onMount(() => {
    keySource = apiKeySource();
    refresh();
    const t = setInterval(refresh, 10000);
    return () => clearInterval(t);
  });

  function saveKey() {
    setApiKey(keyInput);
    keyInput = '';
    keySource = apiKeySource();
    keyMsg = keySource === 'usuario' ? 'Clave guardada en este navegador.' : 'No se pudo guardar la clave.';
    jobStore.restart();
    refresh();
  }

  function clearKey() {
    setApiKey('');
    keySource = apiKeySource();
    keyMsg = keySource === 'host' ? 'Clave borrada: se usa la del host.' : 'Clave borrada.';
    jobStore.restart();
    refresh();
  }

  async function setAnalyticsDays(d: number) {
    analyticsDays = d;
    try { analytics = await getAnalytics(d); } catch { /* se ve en el próximo refresco */ }
  }

  // ── derivados ──────────────────────────────────────────────────────────────

  const jobs = $derived(jobStore.jobs);
  const jobStats = $derived(jobStore.stats);
  const apiOk = $derived(health.status === 'ok');
  const workers = $derived(pools?.workers ?? []);
  const pendingByPool = $derived(Object.entries(pools?.pending ?? {}));
  const tiers = $derived(Object.entries(models?.tiers ?? {}).sort((a, b) => Number(a[0]) - Number(b[0])));
  const byDayMax = $derived(Math.max(1, ...(analytics?.by_day ?? []).map(d => d.count)));

  const services = $derived([
    { name: 'API vlkr', ok: apiOk, sub: apiOk ? `v${health.version ?? '?'} · ${apiUrl() || 'mismo origen'}` : 'sin conexión' },
    { name: 'Workers vivos', ok: (health.workers_alive ?? 0) > 0, warn: true, sub: `${health.workers_alive ?? 0} conectados` },
    { name: 'Eventos', ok: jobStore.mode !== 'off', sub: jobStore.mode === 'sse' ? 'SSE en vivo' : jobStore.mode === 'polling' ? 'consulta cada 5 s' : 'sin conexión' },
    { name: 'Clave de API', ok: !jobStore.authError, sub: jobStore.authError ? 'rechazada o ausente' : keySource === 'ninguna' ? 'sin clave' : `clave del ${keySource}` },
  ]);

  function stateBadge(state: string): string {
    const m: Record<string, string> = {
      done: 'adm-badge adm-badge-ok',
      running: 'adm-badge adm-badge-running',
      pending: 'adm-badge adm-badge-idle',
      failed: 'adm-badge adm-badge-err',
    };
    return m[state] ?? 'adm-badge adm-badge-idle';
  }

  function statusBadge(status: string | null): string {
    if (status === 'ok') return 'adm-badge adm-badge-ok';
    if (status === 'review') return 'adm-badge adm-badge-warn';
    if (status === 'unreadable') return 'adm-badge adm-badge-err';
    return 'adm-badge adm-badge-idle';
  }

  function entries(r?: Record<string, number>) {
    return Object.entries(r ?? {}).sort((a, b) => b[1] - a[1]);
  }

  function caps(c: unknown): string {
    if (Array.isArray(c)) return c.join(', ');
    if (c && typeof c === 'object') {
      return Object.entries(c as Record<string, unknown>)
        .filter(([, v]) => v !== false && v != null)
        .map(([k, v]) => (v === true ? k : `${k}: ${Array.isArray(v) ? v.join('/') : String(v)}`))
        .join(' · ');
    }
    return c == null ? '' : String(c);
  }
</script>

<div class="adm-shell adm-page">
  <!-- Header -->
  <div class="adm-header">
    <div>
      <h1 style="font-size:15px;font-weight:600;color:var(--adm-t);display:flex;align-items:center;gap:8px">
        <span style="color:var(--adm-brand)">◈</span> Panel técnico
        {#if jobStore.mode === 'sse'}
          <span class="adm-badge adm-badge-ok" title="Eventos SSE en vivo desde /v1/events">LIVE</span>
        {/if}
      </h1>
      <p style="font-size:10px;color:var(--adm-t3);margin-top:2px;font-family:var(--font-mono)">
        vlkr {health.version ? 'v' + health.version : ''}
        {#if lastRefresh} · refresh {lastRefresh.toLocaleTimeString('es-PA')}{/if}
      </p>
    </div>
    <button class="adm-btn" onclick={refresh}>↻ Refrescar</button>
  </div>

  <div class="adm-body">
    <!-- Servicios -->
    <div class="svc-row">
      {#each services as svc}
        <div class="adm-metric" class:ok={svc.ok} class:warn={!svc.ok && svc.warn} class:err={!svc.ok && !svc.warn}>
          <div style="display:flex;align-items:center;gap:8px;min-width:0">
            <span class="adm-dot" class:ok={svc.ok} class:warn={!svc.ok && svc.warn} class:err={!svc.ok && !svc.warn}></span>
            <div style="min-width:0">
              <div class="adm-metric-label" style="margin:0">{svc.name}</div>
              <div style="font-size:10px;color:var(--adm-t2);font-family:var(--font-mono)" class="truncate">{svc.sub}</div>
            </div>
          </div>
        </div>
      {/each}
    </div>

    {#if errors.length}
      <div class="adm-card" style="padding:9px 12px;font-size:11px;color:var(--sem-err)">
        {#each errors as e}<div>{e}</div>{/each}
      </div>
    {/if}

    <!-- Clave de API -->
    <div class="adm-card" id="clave">
      <div class="adm-card-head">
        <span>Clave de API</span>
        <span style="font-size:10px;color:var(--adm-t3)">
          {keySource === 'usuario' ? 'guardada en este navegador' : keySource === 'host' ? 'inyectada por el host' : 'sin clave'}
        </span>
      </div>
      <div style="padding:12px 14px;display:flex;flex-direction:column;gap:8px">
        <p style="font-size:11px;color:var(--adm-t3)">
          Si el servidor tiene <span class="mono">VLKR_API_KEYS</span>, cada llamada a <span class="mono">/v1</span> la necesita
          (cabecera <span class="mono">x-api-key</span>). Se guarda solo en este navegador. Con clave, los cambios
          de trabajos se consultan cada 5 s en lugar de llegar por SSE.
        </p>
        <form class="key-row" onsubmit={(e) => { e.preventDefault(); saveKey(); }}>
          <input class="adm-input mono" type="password" autocomplete="off"
                 placeholder={getApiKey() ? '•••••••• (hay una clave en uso)' : 'pega aquí la clave'}
                 bind:value={keyInput} />
          <button class="adm-btn" type="submit" disabled={!keyInput.trim()}>Guardar</button>
          {#if keySource === 'usuario'}
            <button class="adm-btn warn" type="button" onclick={clearKey}>Borrar</button>
          {/if}
        </form>
        {#if keyMsg}<p style="font-size:11px;color:var(--sem-ok)">{keyMsg}</p>{/if}
      </div>
    </div>

    <!-- Métricas -->
    <div class="metric-row">
      <div class="adm-metric brand">
        <div class="adm-metric-label">Trabajos (últimos 200)</div>
        <div class="adm-metric-val" style="--adm-accent:var(--adm-brand)">{jobStats.total}</div>
      </div>
      <div class="adm-metric ok">
        <div class="adm-metric-label">Listos (ok)</div>
        <div class="adm-metric-val">{jobStats.ok}</div>
      </div>
      <div class="adm-metric info">
        <div class="adm-metric-label">Leyendo / En cola</div>
        <div class="adm-metric-val" style="--adm-accent:var(--sem-info)">{jobStats.running}/{jobStats.pending}</div>
      </div>
      <div class="adm-metric warn">
        <div class="adm-metric-label">Para revisión</div>
        <div class="adm-metric-val" style="--adm-accent:var(--sem-warn)">{jobStats.review}</div>
      </div>
      <div class="adm-metric err">
        <div class="adm-metric-label">Fallidos</div>
        <div class="adm-metric-val" style="--adm-accent:var(--sem-err)">{jobStats.failed}</div>
      </div>
    </div>

    <!-- Analítica -->
    <div class="adm-card">
      <div class="adm-card-head">
        <span>Analítica — últimos {analyticsDays} días</span>
        <div style="display:flex;gap:4px">
          {#each [7, 30, 90] as d}
            <button class="adm-btn" class:active-range={analyticsDays === d}
                    onclick={() => setAnalyticsDays(d)}>{d}d</button>
          {/each}
        </div>
      </div>
      {#if analytics}
        <div class="analytics-grid">
          <div class="an-kpis">
            <div class="an-kpi"><span class="an-kpi-lbl">Documentos</span><span class="an-kpi-val">{analytics.total}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">Fallidos</span><span class="an-kpi-val" style="color:var(--sem-err)">{analytics.failed}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">A revisión</span><span class="an-kpi-val" style="color:var(--sem-warn)">{fmtPct(analytics.review_rate)}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">Escalados</span><span class="an-kpi-val">{fmtPct(analytics.escalation_rate)}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">Tiempo medio</span><span class="an-kpi-val">{fmtMs(analytics.mean_ms)}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">Llamadas externas</span><span class="an-kpi-val" style="color:var(--adm-brand)">{analytics.external_calls}</span></div>
            <div class="an-kpi"><span class="an-kpi-lbl">Páginas</span><span class="an-kpi-val">{analytics.pages}</span></div>
          </div>

          {#each [
            { title: 'Por resultado', data: analytics.by_status },
            { title: 'Por nivel', data: analytics.by_tier, prefix: 'nivel ' },
            { title: 'Por backend', data: analytics.by_backend },
            { title: 'Por tipo de documento', data: analytics.by_document_type },
          ] as g (g.title)}
            {@const rows = entries(g.data)}
            {@const tot = rows.reduce((a, [, n]) => a + n, 0)}
            <div class="an-break">
              <div class="an-break-title">{g.title}</div>
              {#each rows as [k, n] (k)}
                <div class="an-row">
                  <span class="an-row-key mono" title={k}>{(g.prefix ?? '') + k}</span>
                  <div class="adm-conf-track adm-conf-ok" style="flex:1;height:5px">
                    <div class="adm-conf-fill" style="width:{tot ? (n / tot) * 100 : 0}%"></div>
                  </div>
                  <span class="an-row-val mono">{n}</span>
                </div>
              {:else}
                <div class="an-empty">Sin datos en la ventana.</div>
              {/each}
            </div>
          {/each}

          <div class="an-break an-days">
            <div class="an-break-title">Documentos por día</div>
            {#if analytics.by_day.length}
              <div class="days">
                {#each analytics.by_day as d (d.day)}
                  <div class="day" title="{new Date(d.day * 1000).toLocaleDateString('es-PA', { timeZone: 'UTC' })}: {d.count}">
                    <div class="day-bar" style="height:{(d.count / byDayMax) * 100}%"></div>
                  </div>
                {/each}
              </div>
            {:else}
              <div class="an-empty">Sin datos en la ventana.</div>
            {/if}
          </div>
        </div>
      {:else}
        <div class="an-empty" style="padding:20px">Cargando analítica…</div>
      {/if}
    </div>

    <div class="grid-main">
      <!-- Trabajos -->
      <div class="adm-card">
        <div class="adm-card-head">
          <span>Trabajos</span>
          <span style="font-size:10px;color:var(--adm-t3)">{jobs.length} filas</span>
        </div>
        <div style="overflow-x:auto;max-height:440px;overflow-y:auto">
          <table class="adm-table">
            <thead>
              <tr>
                <th>Job ID</th>
                <th>Archivo</th>
                <th>Tipo</th>
                <th>Estado</th>
                <th>Resultado</th>
                <th>Backend</th>
                <th>Creado</th>
              </tr>
            </thead>
            <tbody>
              {#each jobs as j (j.job_id)}
                <tr class:row-err={j.state === 'failed'} class:row-warn={j.state === 'done' && !!j.needs_review}
                    style="cursor:{j.state === 'done' ? 'pointer' : 'default'}"
                    onclick={() => j.state === 'done' && goto(`${base}/review/${j.job_id}`)}>
                  <td><span class="mono" style="font-size:10px" title={j.job_id}>{j.job_id.slice(0, 10)}…</span></td>
                  <td><span class="truncate" style="display:inline-block;max-width:150px" title={j.filename ?? ''}>{j.filename ?? '—'}</span></td>
                  <td><span class="mono" style="font-size:10px;color:var(--adm-t3)">{j.document_type ?? '—'}</span></td>
                  <td><span class={stateBadge(j.state)} title={j.error ?? ''}>{j.state}</span></td>
                  <td>{#if j.status}<span class={statusBadge(j.status)}>{j.status}</span>{:else}<span style="color:var(--adm-t3)">—</span>{/if}</td>
                  <td><span class="mono" style="font-size:10px;color:var(--adm-t3)">{j.backend ?? '—'}</span></td>
                  <td><span class="mono" style="font-size:10px;color:var(--adm-t3)">{fmtUnix(j.created_at)}</span></td>
                </tr>
              {:else}
                <tr><td colspan="7" style="text-align:center;padding:24px;color:var(--adm-t3)">Sin trabajos registrados todavía.</td></tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>

      <!-- Columna derecha: workers + backends -->
      <div style="display:flex;flex-direction:column;gap:14px;min-width:0">
        <div class="adm-card">
          <div class="adm-card-head">
            <span>Workers y pools</span>
            <span style="font-size:10px;color:var(--adm-t3)">{workers.filter(w => w.alive).length}/{workers.length} vivos</span>
          </div>
          <table class="adm-table">
            <tbody>
              {#each workers as w (w.worker_id)}
                <tr class:row-err={!w.alive}>
                  <td>
                    <span class="adm-dot" class:ok={w.alive} class:err={!w.alive} style="margin-right:6px"></span>
                    <span class="mono" style="font-size:11px;color:var(--adm-t)">{w.name}</span>
                    <div style="font-size:10px;color:var(--adm-t3)">{w.backends.join(', ') || 'sin backends'}{w.device ? ` · ${w.device}` : ''}</div>
                  </td>
                  <td><span class="adm-badge adm-badge-idle">{w.pool}</span></td>
                  <td style="text-align:right">
                    <span class="mono" style="font-size:10px;color:var(--adm-t3)">{w.running ? 'ocupado' : 'libre'} · {w.seconds_since_seen}s</span>
                  </td>
                </tr>
              {:else}
                <tr><td style="text-align:center;padding:16px;color:var(--adm-t3);font-size:11px">
                  Sin workers registrados — el servidor lee con sus backends locales.
                </td></tr>
              {/each}
            </tbody>
          </table>
          {#if pendingByPool.length}
            <div style="padding:8px 12px;font-size:10px;color:var(--adm-t3);border-top:1px solid var(--adm-bd)">
              En cola: {#each pendingByPool as [pool, n], i}{i ? ' · ' : ''}<span class="mono">{pool}</span> {n}{/each}
            </div>
          {/if}
        </div>

        <div class="adm-card">
          <div class="adm-card-head"><span>Backends por nivel</span></div>
          <table class="adm-table">
            <tbody>
              {#each tiers as [tier, list] (tier)}
                <tr>
                  <td style="width:70px"><span class="adm-badge adm-badge-idle">nivel {tier}</span></td>
                  <td>
                    {#each list as b (b.name)}
                      <div style="padding:2px 0">
                        <span class="mono" style="font-size:11px;color:var(--adm-t)">{b.name}</span>
                        {#if caps(b.capabilities)}<span style="font-size:10px;color:var(--adm-t3)"> · {caps(b.capabilities)}</span>{/if}
                      </div>
                    {:else}
                      <span style="font-size:11px;color:var(--adm-t3)">sin backends</span>
                    {/each}
                  </td>
                </tr>
              {:else}
                <tr><td style="text-align:center;padding:16px;color:var(--adm-t3);font-size:11px">Sin datos de backends.</td></tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  </div>
</div>

<style>
  .adm-page {
    display: flex; flex-direction: column;
    height: 100vh;
    background: var(--adm-bg);
  }
  .adm-header {
    display: flex; align-items: center; justify-content: space-between;
    padding: 14px 20px;
    border-bottom: 1px solid var(--adm-bd);
    flex-shrink: 0;
    background: var(--adm-sf);
  }
  .adm-body {
    flex: 1; overflow-y: auto;
    padding: 16px 20px;
    display: flex; flex-direction: column; gap: 14px;
  }

  .svc-row {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(170px, 1fr));
    gap: 10px;
  }
  .metric-row {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
    gap: 10px;
  }

  .key-row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .adm-input {
    background: var(--adm-sf2); border: 1px solid var(--adm-bd2); color: var(--adm-t);
    border-radius: 5px; padding: 6px 10px; font-size: 12px; min-width: 260px; flex: 1; max-width: 420px; outline: none;
  }
  .adm-input:focus { border-color: var(--adm-brand); }

  .active-range { border-color: var(--sem-ok-bd) !important; color: var(--sem-ok) !important; background: var(--sem-ok-dim) !important; }

  .analytics-grid {
    display: grid;
    grid-template-columns: minmax(220px, 1.1fr) repeat(2, minmax(0, 1fr));
    gap: 16px;
    padding: 14px 16px;
  }
  @media (max-width: 1100px) {
    .analytics-grid { grid-template-columns: 1fr; }
  }
  .an-kpis {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 8px;
    grid-row: span 2;
    align-content: start;
  }
  .an-kpi {
    display: flex; flex-direction: column; gap: 2px;
    padding: 8px 10px;
    background: var(--adm-sf2);
    border: 1px solid var(--adm-bd);
    border-radius: 5px;
  }
  .an-kpi-lbl { font-size: 9px; text-transform: uppercase; letter-spacing: .8px; color: var(--adm-t3); }
  .an-kpi-val { font-family: var(--font-mono); font-size: 18px; font-weight: 700; color: var(--adm-t); line-height: 1.1; }

  .an-break { display: flex; flex-direction: column; gap: 5px; min-width: 0; }
  .an-break-title { font-size: 9px; text-transform: uppercase; letter-spacing: 1px; color: var(--adm-t3); font-weight: 600; margin-bottom: 3px; }
  .an-row { display: flex; align-items: center; gap: 8px; }
  .an-row-key { font-size: 10px; color: var(--adm-t2); width: 110px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex-shrink: 0; }
  .an-row-val { font-size: 10px; color: var(--adm-t); width: 34px; text-align: right; flex-shrink: 0; }
  .an-empty { font-size: 11px; color: var(--adm-t3); padding: 6px 0; }

  .an-days { grid-column: 1 / -1; }
  .days { display: flex; align-items: flex-end; gap: 3px; height: 70px; }
  .day { flex: 1; height: 100%; display: flex; align-items: flex-end; min-width: 4px; max-width: 28px; }
  .day-bar { width: 100%; background: var(--sem-ok); opacity: .75; border-radius: 2px 2px 0 0; min-height: 2px; }

  .grid-main {
    display: grid;
    grid-template-columns: minmax(0, 1.6fr) minmax(280px, 1fr);
    gap: 14px;
    align-items: start;
  }
  @media (max-width: 1100px) {
    .grid-main { grid-template-columns: 1fr; }
  }
</style>
