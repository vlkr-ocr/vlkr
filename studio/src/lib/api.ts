/**
 * VLKR Studio — cliente de la API de vlkr.
 *
 * Base URL: `window.__vlkr_studio_config.apiUrl` (por defecto el mismo origen,
 * es decir ''). Detrás del kon de Kitsuden será algo como `/api/vlkr`.
 * Clave de API: la que el usuario guarda en el panel técnico (localStorage
 * `vlkr.apiKey`) o `window.__vlkr_studio_config.apiKey`. Va como `x-api-key`
 * en toda llamada a /v1 (no en /health).
 *
 * Compatibilidad: si solo existe el viejo `window.__vekstudio_config.gatewayUrl`,
 * se usa como apiUrl.
 */

// ── configuración ───────────────────────────────────────────────────────────

export interface StudioConfig {
  apiUrl?: string;
  apiKey?: string;
}

const KEY_STORAGE = 'vlkr.apiKey';

function hostConfig(): StudioConfig {
  if (typeof window === 'undefined') return {};
  const w = window as any;
  const cfg: StudioConfig = { ...(w.__vlkr_studio_config ?? {}) };
  if (cfg.apiUrl == null && w.__vekstudio_config?.gatewayUrl) {
    cfg.apiUrl = w.__vekstudio_config.gatewayUrl;
  }
  return cfg;
}

export function apiUrl(): string {
  return (hostConfig().apiUrl ?? '').replace(/\/$/, '');
}

function storedKey(): string {
  try {
    return localStorage.getItem(KEY_STORAGE) ?? '';
  } catch {
    return '';
  }
}

/** La clave en uso: la guardada por el usuario o, si no hay, la del host. */
export function getApiKey(): string {
  return storedKey() || hostConfig().apiKey || '';
}

/** De dónde sale la clave en uso. */
export function apiKeySource(): 'usuario' | 'host' | 'ninguna' {
  if (storedKey()) return 'usuario';
  if (hostConfig().apiKey) return 'host';
  return 'ninguna';
}

export function setApiKey(key: string): void {
  try {
    if (key.trim()) localStorage.setItem(KEY_STORAGE, key.trim());
    else localStorage.removeItem(KEY_STORAGE);
  } catch {
    /* almacenamiento bloqueado: la clave no persiste */
  }
}

// ── errores ─────────────────────────────────────────────────────────────────

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
  ) {
    super(message);
  }
  get unauthorized() {
    return this.status === 401;
  }
}

export const AUTH_HINT =
  'Clave de API ausente o inválida. Configúrala en Panel técnico → Clave de API.';

async function toError(r: Response): Promise<ApiError> {
  let code = '';
  let msg = `HTTP ${r.status}`;
  try {
    const body = await r.json();
    code = body?.code ?? '';
    if (body?.error) msg = body.error;
  } catch {
    /* cuerpo no JSON */
  }
  if (r.status === 401) msg = AUTH_HINT;
  return new ApiError(r.status, code, msg);
}

function headers(extra: Record<string, string> = {}): Record<string, string> {
  const h: Record<string, string> = { ...extra };
  const k = getApiKey();
  if (k) h['x-api-key'] = k;
  return h;
}

async function req(path: string, init: RequestInit = {}): Promise<Response> {
  const r = await fetch(`${apiUrl()}${path}`, {
    ...init,
    headers: headers((init.headers as Record<string, string>) ?? {}),
  });
  if (!r.ok) throw await toError(r);
  return r;
}

async function getJson<T>(path: string): Promise<T> {
  return (await req(path)).json();
}

async function postJson<T>(path: string, body: unknown): Promise<T> {
  const r = await req(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  return r.json();
}

// ── tipos ───────────────────────────────────────────────────────────────────

export type JobState = 'pending' | 'running' | 'done' | 'failed';
export type ReadStatus = 'ok' | 'review' | 'unreadable';
export type Route = 'cascade' | 'cpu-only' | 'direct-gpu' | 'cpu-then-api' | 'api-only';
export const ROUTES: Route[] = ['cascade', 'cpu-only', 'direct-gpu', 'cpu-then-api', 'api-only'];

/** [x, y, w, h] en píxeles de la página renderizada. */
export type BBox = [number, number, number, number];

export interface JobSummary {
  job_id: string;
  state: JobState;
  status: ReadStatus | null;
  filename: string | null;
  document_type: string | null;
  created_at: number;
  updated_at: number;
  needs_review: boolean | null;
  backend: string | null;
  error: string | null;
  /** Alguien lo corrigió (servidores que no lo informan: ausente). */
  reviewed?: boolean;
}

export interface FieldValue {
  value: string;
  confidence?: number;
  valid?: boolean;
  bbox?: BBox;
  page?: number;
}

export interface Word {
  text: string;
  confidence?: number;
  bbox?: BBox;
  page: number;
}

export interface ReadResult {
  status: ReadStatus;
  document_type?: string;
  fields: Record<string, FieldValue>;
  text: string;
  markdown?: string;
  tables?: Array<{ page: number; rows: string[][] }>;
  words?: Word[];
  confidence?: number;
  needs_review: boolean;
  review_reasons?: string[];
  warnings?: string[];
  route: {
    route: string;
    tiers_tried: number[];
    backends_tried: string[];
    backend: string;
    tier: number;
    escalated: boolean;
  };
  cost: { external_calls: number; left_server: boolean; pages: number };
  timing_ms: number;
  source: { filename?: string; mime: string; size_bytes: number; sha256: string };
}

/** Las correcciones humanas acumuladas sobre un trabajo. */
export interface JobReview {
  fields: Record<string, string>;
  text?: string;
  reviewer?: string;
  gold: boolean;
  at: number;
  corrections: number;
}

export interface JobDetail extends JobSummary {
  result: ReadResult | null;
  /** Correcciones acumuladas (null si nadie lo corrigió). */
  review?: JobReview | null;
  /** Lo leído con las correcciones encima. */
  fields_final?: Record<string, string>;
}

export interface CorrectionStats {
  total: number;
  gold: number;
  jobs_corrected: number;
  by_field: Record<string, number>;
  training_threshold: number;
  ready_for_training: boolean;
  training_configured: boolean;
}

export interface TrainingRun {
  id: string;
  version: string;
  state: 'running' | 'succeeded' | 'failed';
  started_at: number;
  finished_at?: number | null;
  exit_code?: number | null;
  samples: number;
  dataset: string;
  log_tail: string;
}

export interface AnalyticsSummary {
  days: number;
  total: number;
  failed: number;
  by_status: Record<string, number>;
  by_tier: Record<string, number>;
  by_backend: Record<string, number>;
  by_document_type: Record<string, number>;
  by_day: Array<{ day: number; count: number }>;
  review_rate: number;
  escalation_rate: number;
  mean_ms: number;
  external_calls: number;
  pages: number;
}

export interface FieldSpec {
  pattern?: string | null;
  labels?: string[];
  validator?: string | null;
  required?: boolean;
  normalize?: string | null;
}

export interface Schema {
  document_type: string | null;
  route: string;
  min_confidence: number;
  required_fields: string[];
  fields: Record<string, FieldSpec>;
  validators: Record<string, string>;
}

export interface Schemas {
  defaults: Schema;
  types: Schema[];
}

export interface ModelsInfo {
  tiers: Record<string, Array<{ name: string; capabilities: unknown }>>;
}

export interface WorkerState {
  worker_id: string;
  name: string;
  pool: string;
  backends: string[];
  device?: string | null;
  version?: string | null;
  seconds_since_seen: number;
  alive: boolean;
  running?: string | null;
}

export interface PoolsInfo {
  workers: WorkerState[];
  pending: Record<string, number>;
}

export interface Health {
  status: string;
  version?: string;
  workers_alive?: number;
}

// ── trabajos ────────────────────────────────────────────────────────────────

export interface SubmitOptions {
  document_type?: string;
  route?: Route | '';
  language?: string;
  max_pages?: number;
  min_confidence?: number;
  idempotencyKey?: string;
}

function formFor(file: File, o: SubmitOptions): FormData {
  const fd = new FormData();
  fd.append('file', file);
  if (o.document_type) fd.append('document_type', o.document_type);
  if (o.route) fd.append('route', o.route);
  if (o.language) fd.append('language', o.language);
  if (o.max_pages != null) fd.append('max_pages', String(o.max_pages));
  if (o.min_confidence != null) fd.append('min_confidence', String(o.min_confidence));
  return fd;
}

/** POST /v1/jobs: encola y responde 202 con el id. */
export async function submitJob(
  file: File,
  o: SubmitOptions = {},
): Promise<{ job_id: string; state: JobState; idempotent_replay: boolean; result_url: string }> {
  const h: Record<string, string> = {};
  if (o.idempotencyKey) h['Idempotency-Key'] = o.idempotencyKey;
  const r = await req('/v1/jobs', { method: 'POST', body: formFor(file, o), headers: h });
  return r.json();
}

/** POST /v1/read: espera hasta ~25 s. 200 = resultado; 202 = sigue en curso. */
export async function readNow(
  file: File,
  o: SubmitOptions = {},
): Promise<(ReadResult & { job_id: string }) | { job_id: string; state: 'running' }> {
  const r = await req('/v1/read', { method: 'POST', body: formFor(file, o) });
  return r.json();
}

export async function listJobs(limit = 100): Promise<JobSummary[]> {
  const d = await getJson<{ data: JobSummary[] }>(`/v1/jobs?limit=${limit}`);
  return d.data ?? [];
}

export function getJob(id: string): Promise<JobDetail> {
  return getJson(`/v1/jobs/${encodeURIComponent(id)}`);
}

export function getJobLlm(id: string): Promise<{
  status: ReadStatus;
  document_type?: string;
  markdown: string;
  fields: Record<string, string>;
  needs_review: boolean;
  review_reasons: string[];
}> {
  return getJson(`/v1/jobs/${encodeURIComponent(id)}/llm`);
}

/**
 * El archivo original como object URL (un <img src> no puede mandar la clave).
 * Quien llama debe liberar la URL con `URL.revokeObjectURL`.
 */
export async function fetchJobInput(id: string): Promise<{ url: string; mime: string; text?: string }> {
  const r = await req(`/v1/jobs/${encodeURIComponent(id)}/input`);
  const blob = await r.blob();
  const mime = (r.headers.get('content-type') ?? blob.type ?? '').split(';')[0].trim();
  const text = mime.startsWith('text/') ? await blob.text() : undefined;
  return { url: URL.createObjectURL(blob), mime, text };
}

// ── eventos ─────────────────────────────────────────────────────────────────

export interface JobEvent {
  job_id: string;
  state: JobState;
  status: ReadStatus | null;
  at: number;
}

/**
 * Cambios de trabajos en vivo. Con SSE (`/v1/events`) cuando no hay clave;
 * EventSource no puede mandar cabeceras, así que con clave se cae a
 * consultar `/v1/jobs` cada 5 s. `onPoll` recibe esa lista.
 */
export function subscribeJobs(handlers: {
  onEvent?: (e: JobEvent) => void;
  onPoll?: (jobs: JobSummary[]) => void;
  onError?: (e: unknown) => void;
  onMode?: (mode: 'sse' | 'polling') => void;
}): () => void {
  let closed = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  let es: EventSource | null = null;

  const startPolling = () => {
    if (closed || timer) return;
    handlers.onMode?.('polling');
    const tick = async () => {
      try {
        handlers.onPoll?.(await listJobs(200));
      } catch (e) {
        handlers.onError?.(e);
        // Sin clave válida, repetir solo llena la consola de 401: se para hasta
        // que se guarde una clave (eso reinicia la suscripción).
        if (e instanceof ApiError && e.unauthorized && timer) {
          clearInterval(timer);
          timer = null;
        }
      }
    };
    timer = setInterval(tick, 5000);
  };

  if (getApiKey() || typeof EventSource === 'undefined') {
    startPolling();
  } else {
    try {
      es = new EventSource(`${apiUrl()}/v1/events`);
      es.onopen = () => handlers.onMode?.('sse');
      es.addEventListener('job', (ev) => {
        try {
          handlers.onEvent?.(JSON.parse((ev as MessageEvent).data));
        } catch {
          /* evento malformado */
        }
      });
      es.onerror = () => {
        // Sin SSE (p. ej. un proxy que lo corta o un 401): cerrar y consultar.
        if (es && es.readyState === EventSource.CLOSED) {
          es.close();
          es = null;
          startPolling();
        }
      };
    } catch {
      startPolling();
    }
  }

  return () => {
    closed = true;
    es?.close();
    if (timer) clearInterval(timer);
  };
}

// ── revisión humana y entrenamiento ─────────────────────────────────────────

export function postCorrection(c: {
  job_id: string;
  fields?: Record<string, string>;
  text?: string;
  reviewer?: string;
  gold?: boolean;
}): Promise<{ saved: boolean }> {
  return postJson('/v1/corrections', c);
}

export function getCorrectionStats(): Promise<CorrectionStats> {
  return getJson('/v1/corrections/stats');
}

/** Descarga el dataset JSONL (con la clave en la cabecera, por eso no es un <a href>). */
export async function downloadCorrections(goldOnly: boolean): Promise<number> {
  const r = await req(`/v1/corrections/export${goldOnly ? '?gold=true' : ''}`);
  const text = await r.text();
  const blob = new Blob([text], { type: 'application/x-ndjson' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = goldOnly ? 'vlkr-correcciones-gold.jsonl' : 'vlkr-correcciones.jsonl';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  return text.split('\n').filter((l) => l.trim()).length;
}

export function triggerTraining(version?: string): Promise<TrainingRun> {
  return postJson('/v1/training/trigger', version ? { version } : {});
}

export async function getTrainingRuns(limit = 20): Promise<TrainingRun[]> {
  const d = await getJson<{ data: TrainingRun[] }>(`/v1/training/jobs?limit=${limit}`);
  return d.data ?? [];
}

// ── analítica e introspección ───────────────────────────────────────────────

export function getAnalytics(days = 7): Promise<AnalyticsSummary> {
  return getJson(`/v1/analytics/summary?days=${days}`);
}

export function getSchemas(): Promise<Schemas> {
  return getJson('/v1/schemas');
}

export function getModels(): Promise<ModelsInfo> {
  return getJson('/v1/models');
}

export function getPools(): Promise<PoolsInfo> {
  return getJson('/v1/pools');
}

/** GET /health, sin clave. Nunca lanza. */
export async function getHealth(): Promise<Health> {
  try {
    const r = await fetch(`${apiUrl()}/health`, { signal: AbortSignal.timeout(5000) });
    if (!r.ok) return { status: 'error' };
    return await r.json();
  } catch {
    return { status: 'error' };
  }
}

// ── formato compartido ──────────────────────────────────────────────────────

export function errMsg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function fmtUnix(s?: number | null): string {
  if (!s) return '—';
  return new Date(s * 1000).toLocaleString('es-PA', { dateStyle: 'short', timeStyle: 'short' });
}

export function fmtAgo(s?: number | null): string {
  if (!s) return '—';
  const d = Math.max(0, Date.now() / 1000 - s);
  if (d < 60) return 'hace un momento';
  if (d < 3600) return `hace ${Math.floor(d / 60)} min`;
  if (d < 86400) return `hace ${Math.floor(d / 3600)} h`;
  return fmtUnix(s);
}

export function fmtMs(ms?: number | null): string {
  if (ms == null) return '—';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(1)} s`;
}

export function fmtPct(v?: number | null): string {
  return v == null ? '—' : `${(v * 100).toFixed(1)}%`;
}

/** Etiqueta y clase visual de un trabajo para la UI de usuario. */
export function jobBadge(j: Pick<JobSummary, 'state' | 'status'>): { label: string; cls: string } {
  switch (j.state) {
    case 'pending':
      return { label: '⏳ En espera', cls: 'badge badge-neutral' };
    case 'running':
      return { label: '⟳ Leyendo…', cls: 'badge badge-running' };
    case 'failed':
      return { label: '✗ Falló', cls: 'badge badge-error' };
  }
  switch (j.status) {
    case 'ok':
      return { label: '✓ Listo', cls: 'badge badge-success' };
    case 'review':
      return { label: '✎ Por revisar', cls: 'badge badge-warning' };
    case 'unreadable':
      return { label: '⚠ Ilegible', cls: 'badge badge-error' };
    default:
      return { label: 'Terminado', cls: 'badge badge-neutral' };
  }
}
