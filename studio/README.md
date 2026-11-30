# VLKR Studio

Interfaz de revisión humana (HITL) y entrenamiento para **vlkr**. Habla solo con la
API de vlkr (`/v1/*` y `/health`):

- **Documentos**: subir archivos (`POST /v1/jobs`) y ver la lista de trabajos en vivo
  (`GET /v1/jobs` + `GET /v1/events`).
- **Revisión**: los trabajos con `needs_review`; abre el original con las cajas de campos
  y palabras, permite corregir campos y texto y guarda con `POST /v1/corrections`
  (opción «marcar como gold»).
- **Recetas**: vista de solo lectura de `GET /v1/schemas`.
- **Panel técnico**: salud, clave de API, workers y pools, backends por nivel y analítica.
- **Entrenamiento**: estadísticas de correcciones, disparar entrenamiento, historial y
  exportar el dataset JSONL.

SvelteKit 2 + Svelte 5 + Tailwind 3, compilado como sitio estático (adapter-static, con
`index.html` como fallback de SPA).

## Compilar

```bash
cd studio
npm ci
npm run build      # deja el sitio en studio/build
npm run check      # tipos y Svelte
```

Por defecto se compila para servirse en `/studio`. Para otra ruta base:
`BASE_PATH=/otra npm run build` (o `BASE_PATH= npm run build` para la raíz).

## Servirlo desde vlkr

```bash
VLKR_STUDIO_DIR=studio/build vlkr serve
```

y abrir <http://127.0.0.1:8015/studio/>. Las páginas de `/studio` son públicas; sus
llamadas a `/v1` siguen pidiendo la clave si el servidor tiene `VLKR_API_KEYS`.

## Desarrollo

Con un vlkr corriendo en `http://127.0.0.1:8015`:

```bash
cd studio
npm run dev        # http://localhost:5173/studio/
```

Vite redirige `/v1` y `/health` a ese vlkr. Otro servidor: `VLKR_URL=http://host:puerto npm run dev`.

## Configuración en el navegador

El host puede definir, antes de cargar la app:

```html
<script>
  window.__vlkr_studio_config = {
    apiUrl: '/api/vlkr',   // base de la API; por defecto el mismo origen ('')
    apiKey: '...'          // opcional; se manda como x-api-key en cada /v1
  };
</script>
```

- `apiUrl`: detrás del kon de Kitsuden suele ser `/api/vlkr`. Si solo existe el viejo
  `window.__vekstudio_config.gatewayUrl`, se usa como `apiUrl`.
- `apiKey`: también se puede escribir en **Panel técnico → Clave de API**; esa se guarda
  en `localStorage` (`vlkr.apiKey`) y tiene prioridad sobre la del host.
- `EventSource` no puede mandar cabeceras: con clave, la lista de trabajos se actualiza
  consultando `/v1/jobs` cada 5 s en lugar de usar `/v1/events`.
