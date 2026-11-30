<script lang="ts">
  import TrainingPanel from '$lib/components/TrainingPanel.svelte';
</script>

<div class="adm-shell page">
  <div class="ph">
    <div>
      <h1 class="ph-title">
        <span style="color:var(--adm-brand)">◈</span> Entrenamiento
      </h1>
      <p class="ph-meta">
        Correcciones validadas por el equipo → dataset → comando de entrenamiento del servidor vlkr.
      </p>
    </div>
  </div>
  <div class="body">
    <TrainingPanel />
  </div>
</div>

<style>
  .page { display: flex; flex-direction: column; height: 100vh; background: var(--adm-bg); }
  .ph {
    padding: 14px 20px;
    border-bottom: 1px solid var(--adm-bd);
    flex-shrink: 0;
    background: var(--adm-sf);
  }
  .ph-title {
    font-size: 15px; font-weight: 600; color: var(--adm-t);
    display: flex; align-items: center; gap: 8px;
  }
  .ph-meta { font-size: 10px; color: var(--adm-t3); margin-top: 2px; font-family: var(--font-mono); }
  .body { flex: 1; overflow-y: auto; padding: 16px 20px; }
</style>
