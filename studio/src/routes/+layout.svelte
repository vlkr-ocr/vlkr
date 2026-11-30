<script lang="ts">
  import '../app.css';
  import { page } from '$app/stores';
  import { base } from '$app/paths';
  import { jobStore, trainingStore } from '$lib/stores/app.svelte';
  import { getHealth } from '$lib/api';
  import { onMount } from 'svelte';

  const { children } = $props();

  let healthStatus = $state<'ok' | 'error' | 'connecting'>('connecting');
  let version = $state('');

  onMount(() => {
    jobStore.start();
    const check = async () => {
      const h = await getHealth();
      healthStatus = h.status === 'ok' ? 'ok' : 'error';
      version = h.version ?? '';
    };
    check();
    const t = setInterval(check, 15000);
    return () => clearInterval(t);
  });

  const currentPath = $derived($page.url.pathname);
  const isAdmin = $derived(currentPath.includes('/admin') || currentPath.includes('/training'));
  const hitlCount = $derived(jobStore.hitlPending.length);
  const isTraining = $derived(trainingStore.isTraining);
  const stats = $derived(jobStore.stats);

  const healthColor = $derived(
    jobStore.authError ? 'var(--sem-warn)'
    : healthStatus === 'ok' ? 'var(--sem-ok)'
    : healthStatus === 'error' ? 'var(--sem-err)'
    : 'var(--sem-idle)'
  );
  const healthLabel = $derived(
    jobStore.authError ? 'Falta la clave de API'
    : healthStatus === 'ok' ? `vlkr ${version ? 'v' + version : ''} OK`
    : healthStatus === 'error' ? 'Sin conexión'
    : 'Conectando…'
  );
</script>

<div class="shell" class:admin-mode={isAdmin}>
  <!-- SIDEBAR -->
  <aside class="sb" class:sidebar-studio={!isAdmin} class:adm-sidebar={isAdmin}>

    <!-- Logo -->
    <div class="sb-logo" style="border-bottom:1px solid {isAdmin ? 'var(--adm-bd)' : 'rgba(193,18,31,0.10)'}">
      <div style="display:flex;align-items:center;gap:10px">
        <div class="logo-mark">V</div>
        <div>
          <div class="logo-name" style="color:{isAdmin ? 'var(--cr-300)' : 'var(--cr-600)'}">VLKR</div>
          <div class="logo-sub" style="color:{isAdmin ? 'var(--adm-t3)' : 'var(--studio-text-muted)'}">
            {isAdmin ? 'panel técnico' : 'studio'}
          </div>
        </div>
      </div>
    </div>

    <nav style="padding:10px 0;flex:1">
      <!-- ── PORTAL (usuario final) ── -->
      <div class="nav-section" class:dark={isAdmin}>Portal</div>

      <a href="{base}/" class:nav-link={!isAdmin} class:adm-nav-item={isAdmin}
         class:active={currentPath === base || currentPath === `${base}/`}>
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/></svg>
        <span style="flex:1">Documentos</span>
        {#if stats.running + stats.pending > 0}
          <span class="badge badge-running">{stats.running + stats.pending}</span>
        {/if}
      </a>

      <a href="{base}/review" class:nav-link={!isAdmin} class:adm-nav-item={isAdmin}
         class:active={currentPath.startsWith(`${base}/review`)}>
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/></svg>
        <span style="flex:1">Revisión</span>
        {#if hitlCount > 0}
          <span class="badge badge-warning">{hitlCount}</span>
        {/if}
      </a>

      <a href="{base}/recetas" class:nav-link={!isAdmin} class:adm-nav-item={isAdmin}
         class:active={currentPath.startsWith(`${base}/recetas`)}>
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18M9 21V9"/></svg>
        <span style="flex:1">Recetas</span>
      </a>

      <!-- ── ADMINISTRACIÓN ── -->
      <div class="nav-section" class:dark={isAdmin} style="margin-top:14px">Administración</div>

      <a href="{base}/admin" class:nav-link={!isAdmin} class:adm-nav-item={isAdmin}
         class:active={currentPath.startsWith(`${base}/admin`)}>
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/></svg>
        <span style="flex:1">Panel técnico</span>
      </a>

      <a href="{base}/training" class:nav-link={!isAdmin} class:adm-nav-item={isAdmin}
         class:active={currentPath.startsWith(`${base}/training`)}>
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/></svg>
        <span style="flex:1">Entrenamiento</span>
        {#if isTraining}
          <span class="badge badge-running">●</span>
        {/if}
      </a>
    </nav>

    <!-- Footer status -->
    <div class="sb-foot" style="border-top:1px solid {isAdmin ? 'var(--adm-bd)' : 'rgba(193,18,31,0.10)'}">
      <div style="display:flex;align-items:center;gap:7px;margin-bottom:4px">
        <span class="health-dot" style="background:{healthColor};color:{healthColor}"></span>
        <span style="font-size:12px;color:{isAdmin ? 'var(--adm-t2)' : 'var(--studio-text-2)'}">{healthLabel}</span>
      </div>
      <div style="font-size:10px;color:{isAdmin ? 'var(--adm-t3)' : 'var(--studio-text-muted)'}">
        {stats.total} docs · {hitlCount} por revisar
      </div>
    </div>
  </aside>

  <!-- MAIN -->
  <main style="overflow:hidden;min-height:100vh;display:flex;flex-direction:column">
    {#if jobStore.authError}
      <div class="auth-banner">
        {jobStore.error}
        <a href="{base}/admin#clave">Configurar clave</a>
      </div>
    {/if}
    <div style="flex:1;min-height:0">
      {@render children()}
    </div>
  </main>
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 216px 1fr;
    min-height: 100vh;
  }
  .shell.admin-mode { background: var(--adm-bg); }

  .sb { display: flex; flex-direction: column; min-height: 100vh; width: 216px; }

  .sb-logo { padding: 20px 20px 16px; }
  .logo-mark {
    width: 32px; height: 32px;
    background: linear-gradient(145deg, var(--cr-400), var(--cr-600));
    border-radius: 50% 50% 45% 45%;
    display: flex; align-items: center; justify-content: center;
    box-shadow: 0 3px 10px rgba(193,18,31,0.30), inset 0 1px 0 rgba(255,255,255,0.20);
    font-family: var(--font-mono);
    font-size: 15px; font-weight: 700; line-height: 1; color: #fff;
  }
  .logo-name {
    font-family: var(--font-mono);
    font-size: 15px; font-weight: 600;
    letter-spacing: -0.3px;
  }
  .logo-sub {
    font-size: 9px;
    text-transform: uppercase;
    letter-spacing: 1.2px;
    margin-top: 1px;
  }

  .nav-section {
    font-size: 9px;
    text-transform: uppercase;
    letter-spacing: 1.4px;
    font-weight: 600;
    color: var(--studio-text-muted);
    padding: 4px 18px 6px;
  }
  .nav-section.dark { color: var(--adm-t3); }

  .sb-foot { padding: 14px 16px; }

  .auth-banner {
    display: flex; align-items: center; gap: 12px; flex-wrap: wrap;
    padding: 8px 20px; font-size: 12px;
    background: rgba(250,140,22,0.12); color: #ad4e00;
    border-bottom: 1px solid rgba(250,140,22,0.35);
  }
  .auth-banner a { color: var(--cr-600); font-weight: 600; }
</style>
