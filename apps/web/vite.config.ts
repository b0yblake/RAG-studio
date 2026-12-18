import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

// Development only: the Vite dev server forwards API calls to a local Hub.
// Production pages are served by rag-hub from `dist`, same origin, no Vite.
const DEV_HUB = 'http://127.0.0.1:8640';

export default defineConfig({
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
  },
  server: {
    host: '127.0.0.1',
    strictPort: true,
    proxy: {
      '/api': DEV_HUB,
      '/healthz': DEV_HUB,
      '/readyz': DEV_HUB,
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.{ts,tsx}'],
  },
});
