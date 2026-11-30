<script lang="ts">
  /**
   * TrainingPanel — correcciones acumuladas, disparo de entrenamiento,
   * historial y exportación del dataset. Vive en Administración (tema adm-*).
   *
   * vlkr produce el dataset; el entrenamiento lo ejecuta el comando que el
   * servidor tenga en VLKR_TRAINING_COMMAND. No hay versiones de modelo que
   * activar desde aquí.
   */
  import { onMount } from 'svelte';
  import { triggerTraining, downloadCorrections, errMsg, fmtUnix } from '$lib/api';
  import { trainingStore } from '$lib/stores/app.svelte';

  let triggering = $state(false);
  let triggerStatus = $state('');
  let triggerOk = $state(false);
  let version = $state('');
  let exportMsg = $state('');

  async function load() {
    await Promise.all([trainingStore.loadStats(), trainingStore.loadRuns(20)]);
  }

  async function handleTrigger() {
    triggering = true;
    triggerStatus = '';
    try {
      const run = await triggerTraining(version.trim() || undefined);
      trainingStore.setRuns([run, ...trainingStore.runs.filter((r) => r.id !== run.id)]);
      triggerOk = true;
      triggerStatus = `Entrenamiento ${run.version} iniciado con ${run.samples} muestras.`;
      version = '';
    } catch (e) {
      triggerOk = false;
      triggerStatus = `No se pudo iniciar: ${errMsg(e)}`;
    } finally {
      triggering = false;
    }
  }

  async function handleExport(gold: boolean) {
    exportMsg = '';
    try {
      const n = await downloadCorrections(gold);
      exportMsg = `${n} ${n === 1 ? 'línea descargada' : 'líneas descargadas'}${gold ? ' (solo gold)' : ''}.`;
    } catch (e) {
      exportMsg = `No se pudo exportar: ${errMsg(e)}`;
    }
  }

  function statusColor(state: string) {
    return state === 'succeeded' ? 'var(--sem-ok)'
      : state === 'running' ? 'var(--sem-warn)'
      : state === 'failed' ? 'var(--sem-err)'
      : 'var(--sem-idle)';
  }

  function stateLabel(state: string) {
    return state === 'succeeded' ? 'exitoso' : state === 'running' ? 'en curso' : state === 'failed' ? 'falló' : state;
  }

  const byField = $derived(
    Object.entries(trainingStore.correctionStats?.by_field ?? {}).sort((a, b) => b[1] - a[1]),
  );
  const maxField = $derived(Math.max(1, ...byField.map(([, n]) => n)));

  onMount(() => {
    load();
    const t = setInterval(() => {
      if (trainingStore.isTraining) load();
    }, 5000);
    return () => clearInterval(t);
  });
</script>

<div class="panel">
  {#if trainingStore.error}
    <div class="adm-card err-card">{trainingStore.error}</div>
  {/if}

  <!-- Sección 1: correcciones acumuladas -->
  <section class="adm-card">
    <div class="adm-card-head">
      <span>Correcciones acumuladas</span>
      <button class="adm-btn" onclick={load}>↻ Refrescar</button>
    </div>
    <div class="card-body">
      {#if trainingStore.correctionStats}
        {@const s = trainingStore.correctionStats}
        <div class="progress-row">
          <div class="adm-conf-track adm-conf-ok" style="flex:1;height:6px">
            <div class="adm-conf-fill" style="width:{trainingStore.progressPct}%"></div>
          </div>
          <span class="progress-label mono">{s.jobs_corrected} / {s.training_threshold}</span>
        </div>
        <p class="hint">
          {#if s.ready_for_training}
            Hay suficientes documentos corregidos para entrenar.
          {:else}
            Faltan {Math.max(0, s.training_threshold - s.jobs_corrected)} documentos corregidos para llegar al umbral.
          {/if}
        </p>
        <div class="kpis">
          <div class="kpi"><span class="kpi-l">Correcciones</span><span class="kpi-v mono">{s.total}</span></div>
          <div class="kpi"><span class="kpi-l">Gold</span><span class="kpi-v mono">{s.gold}</span></div>
          <div class="kpi"><span class="kpi-l">Documentos corregidos</span><span class="kpi-v mono">{s.jobs_corrected}</span></div>
          <div class="kpi">
            <span class="kpi-l">Comando de entrenamiento</span>
            <span class="kpi-v" style="font-size:12px;color:{s.training_configured ? 'var(--sem-ok)' : 'var(--sem-warn)'}">
              {s.training_configured ? 'configurado' : 'sin configurar'}
            </span>
          </div>
        </div>
        {#if byField.length}
          <div class="by-field">
            <div class="sub-title">Campos más corregidos</div>
            {#each byField as [name, n] (name)}
              <div class="bf-row">
                <span class="bf-k mono" title={name}>{name}</span>
                <div class="adm-conf-track adm-conf-warn" style="flex:1;height:5px">
                  <div class="adm-conf-fill" style="width:{(n / maxField) * 100}%"></div>
                </div>
                <span class="bf-v mono">{n}</span>
              </div>
            {/each}
          </div>
        {/if}
      {:else}
        <div class="skeleton"></div>
      {/if}
    </div>
  </section>

  <!-- Sección 2: disparo manual -->
  <section class="adm-card">
    <div class="adm-card-head"><span>Entrenar</span></div>
    <div class="card-body">
      <p class="hint" style="margin-bottom:10px">
        Arma el dataset con la última corrección de cada documento y ejecuta el comando de entrenamiento del servidor.
      </p>
      <div class="trigger-row">
        <input class="adm-input mono" placeholder="versión (opcional, p. ej. v3)" bind:value={version} maxlength="64" />
        <button
          class="adm-btn"
          disabled={triggering || trainingStore.isTraining || trainingStore.correctionStats?.training_configured === false}
          onclick={handleTrigger}
        >
          {triggering ? 'Iniciando…' : '▶ Entrenar ahora'}
        </button>
      </div>
      {#if trainingStore.correctionStats?.training_configured === false}
        <p class="hint">El servidor no tiene <span class="mono">VLKR_TRAINING_COMMAND</span>: exporta el dataset y entrena fuera.</p>
      {/if}
      {#if triggerStatus}
        <p class="status-msg" class:ok={triggerOk} class:err={!triggerOk}>{triggerStatus}</p>
      {/if}
      {#if trainingStore.isTraining}
        <div class="training-active"><span class="sp"></span> Hay un entrenamiento en curso</div>
      {/if}
    </div>
  </section>

  <!-- Sección 3: exportar -->
  <section class="adm-card">
    <div class="adm-card-head"><span>Exportar dataset (JSONL)</span></div>
    <div class="card-body">
      <p class="hint" style="margin-bottom:10px">
        El formato que lee <span class="mono">vlkr eval run --dataset</span>: archivo, tipo, texto, campos y pares OCR/correcto.
      </p>
      <div class="trigger-row">
        <button class="adm-btn" onclick={() => handleExport(false)}>⬇ Todas las correcciones</button>
        <button class="adm-btn" onclick={() => handleExport(true)}>⬇ Solo gold</button>
      </div>
      {#if exportMsg}<p class="status-msg">{exportMsg}</p>{/if}
    </div>
  </section>

  <!-- Sección 4: historial -->
  <section class="adm-card">
    <div class="adm-card-head"><span>Historial de entrenamientos</span></div>
    {#if trainingStore.runs.length === 0}
      <p class="hint" style="padding:12px 14px">Sin entrenamientos registrados.</p>
    {:else}
      <div class="card-body" style="padding-top:4px">
        {#each trainingStore.runs as run (run.id)}
          <div class="job-row">
            <div class="job-line">
              <div class="job-meta">
                <span class="mono" style="font-size:12px;color:var(--adm-t)">{run.version}</span>
                <span class="job-source">{run.samples} muestras</span>
              </div>
              <div class="job-right">
                <span class="status-dot" style="background:{statusColor(run.state)}"></span>
                <span class="job-status">{stateLabel(run.state)}</span>
                {#if run.exit_code != null}<span class="job-date mono">código {run.exit_code}</span>{/if}
                <span class="job-date mono">{fmtUnix(run.started_at)}{run.finished_at ? ` → ${fmtUnix(run.finished_at)}` : ''}</span>
              </div>
            </div>
            {#if run.log_tail}
              <details class="log">
                <summary>Ver registro</summary>
                <pre>{run.log_tail}</pre>
              </details>
            {/if}
            <div class="dataset mono" title={run.dataset}>{run.dataset}</div>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>

<style>
  .panel { display: flex; flex-direction: column; gap: 14px; max-width: 860px; }
  .card-body { padding: 12px 14px; }
  .hint { font-size: 11px; color: var(--adm-t3); }
  .skeleton { height: 8px; background: var(--adm-bd); border-radius: 4px; animation: pulse 1.5s infinite; }
  @keyframes pulse { 0%,100%{opacity:1} 50%{opacity:.4} }
  .err-card { padding: 10px 14px; font-size: 12px; color: var(--sem-err); }

  .progress-row { display: flex; align-items: center; gap: 10px; margin-bottom: 6px; }
  .progress-label { font-size: 12px; color: var(--adm-t2); white-space: nowrap; }

  .kpis { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 8px; margin-top: 12px; }
  .kpi {
    display: flex; flex-direction: column; gap: 2px;
    padding: 8px 10px; background: var(--adm-sf2);
    border: 1px solid var(--adm-bd); border-radius: 5px;
  }
  .kpi-l { font-size: 9px; text-transform: uppercase; letter-spacing: .8px; color: var(--adm-t3); }
  .kpi-v { font-size: 17px; font-weight: 700; color: var(--adm-t); line-height: 1.2; }

  .by-field { margin-top: 14px; display: flex; flex-direction: column; gap: 5px; }
  .sub-title { font-size: 9px; text-transform: uppercase; letter-spacing: 1px; color: var(--adm-t3); font-weight: 600; margin-bottom: 3px; }
  .bf-row { display: flex; align-items: center; gap: 8px; }
  .bf-k { font-size: 10px; color: var(--adm-t2); width: 130px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bf-v { font-size: 10px; color: var(--adm-t); width: 34px; text-align: right; }

  .trigger-row { display: flex; gap: 8px; flex-wrap: wrap; margin-bottom: 8px; align-items: center; }
  .adm-input {
    background: var(--adm-sf2); border: 1px solid var(--adm-bd2); color: var(--adm-t);
    border-radius: 5px; padding: 6px 10px; font-size: 12px; min-width: 220px; outline: none;
  }
  .adm-input:focus { border-color: var(--adm-brand); }

  .status-msg { font-size: 11px; color: var(--adm-t3); margin-top: 4px; }
  .status-msg.ok { color: var(--sem-ok); }
  .status-msg.err { color: var(--sem-err); }
  .training-active { display: flex; align-items: center; gap: 8px; font-size: 12px; color: var(--sem-warn); margin-top: 8px; }
  .sp {
    display: inline-block; width: 12px; height: 12px;
    border: 2px solid var(--adm-bd2); border-top-color: var(--sem-warn);
    border-radius: 50%; animation: spin .6s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }

  .status-dot { display: inline-block; width: 6px; height: 6px; border-radius: 50%; margin-right: 5px; }

  .job-row { padding: 8px 0; border-bottom: 1px solid rgba(255,255,255,.04); font-size: 12px; }
  .job-row:last-child { border-bottom: none; }
  .job-line { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
  .job-meta { display: flex; gap: 8px; align-items: center; }
  .job-source { color: var(--adm-t3); font-size: 11px; }
  .job-right { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .job-status { color: var(--adm-t2); }
  .job-date { color: var(--adm-t3); font-size: 10px; }
  .dataset { font-size: 9px; color: var(--adm-t3); margin-top: 3px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .log summary { cursor: pointer; font-size: 11px; color: var(--adm-t2); margin-top: 6px; }
  .log pre {
    margin-top: 6px; padding: 8px 10px; max-height: 260px; overflow: auto;
    background: var(--adm-sf2); border: 1px solid var(--adm-bd); border-radius: 5px;
    font-family: var(--font-mono); font-size: 10.5px; color: var(--adm-t2); white-space: pre-wrap; word-break: break-word;
  }
</style>
