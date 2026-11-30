import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

// vlkr sirve el build en /studio (VLKR_STUDIO_DIR). BASE_PATH lo cambia
// (p. ej. BASE_PATH= para servirlo en la raíz).
const basePath = process.env.BASE_PATH ?? '/studio';

export default {
  preprocess: vitePreprocess(),
  kit: {
    adapter: adapter({
      pages: 'build',
      assets: 'build',
      fallback: 'index.html',
    }),
    paths: {
      base: basePath === '/' ? '' : basePath.replace(/\/$/, ''),
    },
  },
};
