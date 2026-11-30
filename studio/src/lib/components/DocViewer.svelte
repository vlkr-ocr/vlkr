<script lang="ts" module>
  import type { BBox } from '$lib/api';

  export interface OverlayBox {
    id: string;
    bbox: BBox;
    kind: 'field' | 'word';
    label: string;
    valid?: boolean;
    confidence?: number;
  }
</script>

<script lang="ts">
  /**
   * DocViewer — el documento original con las cajas de vlkr encima.
   * Las bboxes son [x, y, w, h] en píxeles de la página renderizada; el SVG usa
   * el tamaño natural de la imagen como viewBox, así escalan con la vista.
   * PDF: visor nativo del navegador, sin cajas (se corrige desde la lista).
   * Texto plano: se muestra el texto tal cual.
   */
  let {
    src = '',
    mime = '',
    text = undefined,
    boxes = [],
    selectedId = null,
    onselect,
  }: {
    src?: string;
    mime?: string;
    text?: string;
    boxes?: OverlayBox[];
    selectedId?: string | null;
    onselect?: (id: string) => void;
  } = $props();

  let naturalW = $state(0);
  let naturalH = $state(0);

  const isPdf = $derived(mime === 'application/pdf');
  const isImage = $derived(mime.startsWith('image/'));

  function onImgLoad(e: Event) {
    const img = e.target as HTMLImageElement;
    naturalW = img.naturalWidth;
    naturalH = img.naturalHeight;
  }

  function stroke(b: OverlayBox): string {
    if (b.kind === 'field') {
      if (b.valid === false) return '#c1121f';
      if (b.valid === true) return '#389e0d';
      return '#d48806';
    }
    const c = b.confidence;
    if (c == null) return '#a0506a';
    if (c >= 0.85) return '#d48806';
    if (c >= 0.7) return '#fa8c16';
    return '#c1121f';
  }
</script>

<div class="viewer glass">
  {#if src && isPdf}
    <object data={src} type="application/pdf" title="documento" class="pdf-frame">
      <div class="empty">
        No se pudo previsualizar el PDF en este navegador.
        <a href={src} target="_blank" rel="noopener">Abrir en una pestaña nueva ↗</a>
      </div>
    </object>
    <div class="note">Vista del PDF original — corrige los campos desde la lista de la derecha.</div>
  {:else if src && isImage}
    <div class="img-wrap">
      <img {src} alt="documento" onload={onImgLoad} />
      {#if naturalW > 0}
        <svg class="bbox-overlay" viewBox="0 0 {naturalW} {naturalH}" preserveAspectRatio="none">
          {#each boxes as b (b.id)}
            {@const sel = b.id === selectedId}
            {@const col = stroke(b)}
            <rect
              x={b.bbox[0]} y={b.bbox[1]} width={b.bbox[2]} height={b.bbox[3]}
              fill={col + (sel ? '40' : b.kind === 'field' ? '22' : '12')}
              stroke={col}
              stroke-width={sel ? 3 : b.kind === 'field' ? 2 : 0.8}
              vector-effect="non-scaling-stroke"
              rx="2" style="cursor:pointer"
              role="button" tabindex="0"
              aria-label={b.label}
              onclick={() => onselect?.(b.id)}
              onkeydown={(e) => e.key === 'Enter' && onselect?.(b.id)}
            ><title>{b.label}</title></rect>
          {/each}
        </svg>
      {/if}
    </div>
  {:else if text != null}
    <pre class="text-doc">{text || 'El archivo está vacío.'}</pre>
    <div class="note">Archivo de texto — no hay posiciones que marcar.</div>
  {:else if src}
    <div class="empty">
      Este tipo de archivo ({mime || 'desconocido'}) no se puede previsualizar.
      <a href={src} target="_blank" rel="noopener">Abrir ↗</a>
    </div>
  {:else}
    <div class="empty">Cargando el documento…</div>
  {/if}
</div>

<style>
.viewer {
  position: relative; width: 100%;
  overflow: hidden;
  display: flex; flex-direction: column;
  min-height: 200px;
}
.img-wrap { position: relative; width: 100%; line-height: 0; }
.img-wrap img { width: 100%; height: auto; display: block; }
.bbox-overlay { position: absolute; inset: 0; width: 100%; height: 100%; }
.pdf-frame { width: 100%; flex: 1; min-height: 60vh; border: none; }
.note {
  padding: 7px 12px;
  font-size: 11px;
  color: var(--studio-text-3);
  border-top: 1px solid rgba(193,18,31,0.08);
  background: rgba(255,255,255,0.55);
}
.text-doc {
  margin: 0; padding: 16px 18px;
  font-family: var(--font-mono); font-size: 12.5px; line-height: 1.7;
  color: var(--studio-text); white-space: pre-wrap; word-break: break-word;
}
.empty { padding: 60px 20px; text-align: center; color: var(--studio-text-muted); font-size: 13px; }
.empty a { color: var(--cr-500); }
</style>
