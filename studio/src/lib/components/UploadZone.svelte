<script lang="ts">
  let { compact = false, onfiles }: { compact?: boolean; onfiles: (files: File[]) => void } = $props();

  let dragging = $state(false);
  let fileInput: HTMLInputElement;

  function onDrop(e: DragEvent) {
    e.preventDefault();
    dragging = false;
    const files = Array.from(e.dataTransfer?.files || []);
    if (files.length) onfiles(files);
  }

  function onInput(e: Event) {
    const files = Array.from((e.target as HTMLInputElement).files || []);
    if (files.length) onfiles(files);
    fileInput.value = '';
  }

  function onDragOver(e: DragEvent) { e.preventDefault(); dragging = true; }
  function onDragLeave() { dragging = false; }
</script>

<div
  class="zone"
  class:dragging
  class:compact
  ondragover={onDragOver}
  ondragleave={onDragLeave}
  ondrop={onDrop}
  onclick={() => fileInput.click()}
  role="button"
  tabindex="0"
  onkeydown={(e) => e.key === 'Enter' && fileInput.click()}
>
  <input bind:this={fileInput} type="file" accept=".pdf,.png,.jpg,.jpeg,.tif,.tiff,.webp,.txt" multiple hidden onchange={onInput}>
  <div class="icon">
    <svg width={compact ? 22 : 30} height={compact ? 22 : 30} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/>
      <polyline points="17 8 12 3 7 8"/>
      <line x1="12" y1="3" x2="12" y2="15"/>
    </svg>
  </div>
  <div class="text">Arrastra tus documentos aquí o <span class="link">explora archivos</span></div>
  <div class="sub">PDF · PNG · JPG · TIFF · WEBP · TXT</div>
</div>

<style>
.zone {
  text-align: center;
  cursor: pointer;
  user-select: none;
  padding: 10px;
  border-radius: var(--r-lg);
  transition: all var(--t-base) var(--ease-out);
}
.icon {
  display: flex;
  justify-content: center;
  margin-bottom: 10px;
  color: var(--cr-400);
  filter: drop-shadow(0 2px 6px rgba(193,18,31,0.25));
  transition: transform var(--t-base) var(--ease-out);
}
.zone.dragging .icon, .zone:hover .icon { transform: translateY(-2px); }
.text { font-size: 14px; color: var(--studio-text-2); font-weight: 500; }
.link { color: var(--cr-500); text-decoration: underline; text-underline-offset: 3px; }
.sub {
  font-size: 11px;
  color: var(--studio-text-muted);
  margin-top: 5px;
  font-family: var(--font-mono);
  letter-spacing: .5px;
}
.zone.compact { padding: 4px; }
.zone.compact .icon { margin-bottom: 5px; }
.zone.compact .text { font-size: 12px; }
.zone.compact .sub { font-size: 10px; margin-top: 2px; }
</style>
