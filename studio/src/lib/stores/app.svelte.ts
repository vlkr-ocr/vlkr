/**
 * Estado compartido de VLKR Studio — Svelte 5 runes.
 *
 * Los trabajos viven en el servidor (`GET /v1/jobs`); aquí se guarda la última
 * lista y se mantiene al día con `/v1/events` (o consultando cada 5 s si hay
 * clave de API). Lo único local es qué trabajos ya revisó este navegador.
 */
import {
  ApiError,
  getCorrectionStats,
  getJob,
  getTrainingRuns,
  listJobs,
  subscribeJobs,
  type CorrectionStats,
  type JobSummary,
  type TrainingRun,
} from '$lib/api';

const REVIEWED_KEY = 'vlkr.reviewed';

function loadReviewed(): string[] {
  try {
    return JSON.parse(localStorage.getItem(REVIEWED_KEY) ?? '[]');
  } catch {
    return [];
  }
}

function summaryOf(j: JobSummary & { result?: unknown }): JobSummary {
  const { result: _r, ...rest } = j;
  return rest;
}

// ── trabajos ────────────────────────────────────────────────────────────────

function createJobStore() {
  let jobs = $state<JobSummary[]>([]);
  let reviewed = $state<string[]>(typeof window !== 'undefined' ? loadReviewed() : []);
  let loaded = $state(false);
  let error = $state('');
  let authError = $state(false);
  let mode = $state<'sse' | 'polling' | 'off'>('off');
  let stop: (() => void) | null = null;

  function setError(e: unknown) {
    authError = e instanceof ApiError && e.unauthorized;
    error = e instanceof Error ? e.message : String(e);
  }

  function upsert(j: JobSummary) {
    const i = jobs.findIndex((x) => x.job_id === j.job_id);
    if (i >= 0) jobs[i] = j;
    else jobs = [j, ...jobs].sort((a, b) => b.created_at - a.created_at);
  }

  async function refresh() {
    try {
      jobs = await listJobs(200);
      error = '';
      authError = false;
    } catch (e) {
      setError(e);
    } finally {
      loaded = true;
    }
  }

  async function refreshOne(id: string) {
    try {
      upsert(summaryOf(await getJob(id)));
    } catch {
      /* el siguiente refresco lo traerá */
    }
  }

  /** Carga la lista y se suscribe a cambios. Se llama una vez desde el layout. */
  function start() {
    if (stop) return;
    refresh();
    stop = subscribeJobs({
      onEvent: (e) => refreshOne(e.job_id),
      onPoll: (list) => { jobs = list; error = ''; authError = false; },
      onError: setError,
      onMode: (m) => (mode = m),
    });
  }

  return {
    get jobs() { return jobs; },
    get loaded() { return loaded; },
    get error() { return error; },
    get authError() { return authError; },
    get mode() { return mode; },

    refresh,
    refreshOne,
    upsert,
    start,

    /** Vuelve a suscribirse (p. ej. tras cambiar la clave de API). */
    restart() {
      stop?.();
      stop = null;
      mode = 'off';
      start();
    },

    isReviewed(id: string) {
      return reviewed.includes(id);
    },

    markReviewed(id: string) {
      if (reviewed.includes(id)) return;
      reviewed = [id, ...reviewed].slice(0, 1000);
      try {
        localStorage.setItem(REVIEWED_KEY, JSON.stringify(reviewed));
      } catch {
        /* sin almacenamiento: solo dura la sesión */
      }
    },

    /** Terminados que el motor marcó para revisión y nadie revisó aquí. */
    get hitlPending() {
      return jobs.filter((j) => j.state === 'done' && j.needs_review && !reviewed.includes(j.job_id));
    },

    get stats() {
      return {
        total: jobs.length,
        ok: jobs.filter((j) => j.state === 'done' && j.status === 'ok').length,
        done: jobs.filter((j) => j.state === 'done').length,
        running: jobs.filter((j) => j.state === 'running').length,
        pending: jobs.filter((j) => j.state === 'pending').length,
        failed: jobs.filter((j) => j.state === 'failed').length,
        review: jobs.filter((j) => j.state === 'done' && j.needs_review).length,
      };
    },
  };
}

// ── entrenamiento ───────────────────────────────────────────────────────────

function createTrainingStore() {
  let correctionStats = $state<CorrectionStats | null>(null);
  let runs = $state<TrainingRun[]>([]);
  let error = $state('');

  return {
    get correctionStats() { return correctionStats; },
    get runs() { return runs; },
    get error() { return error; },

    setRuns(r: TrainingRun[]) { runs = r; },

    async loadStats() {
      try {
        correctionStats = await getCorrectionStats();
        error = '';
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
    },

    async loadRuns(limit = 20) {
      try {
        runs = await getTrainingRuns(limit);
        error = '';
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
    },

    /** Trabajos corregidos / umbral, en %. */
    get progressPct() {
      const s = correctionStats;
      if (!s || !s.training_threshold) return 0;
      return Math.min(100, Math.round((s.jobs_corrected / s.training_threshold) * 100));
    },

    get isTraining() {
      return runs.some((r) => r.state === 'running');
    },
  };
}

export const jobStore = createJobStore();
export const trainingStore = createTrainingStore();
