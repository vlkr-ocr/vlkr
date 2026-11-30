import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

// En desarrollo, /v1 y /health van a un vlkr corriendo (VLKR_URL).
const target = process.env.VLKR_URL || 'http://127.0.0.1:8015';

export default defineConfig({
  plugins: [sveltekit()],
  server: {
    proxy: {
      '/v1': { target, changeOrigin: true },
      '/health': { target, changeOrigin: true },
    },
  },
});
