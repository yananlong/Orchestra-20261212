/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const target = 'http://127.0.0.1:8000';
const mock = process.env.VITE_MOCK === '1';
// In mock mode nothing is proxied, so /test-pay/:token is served by the SPA.
const proxy = (): Record<string, object> => {
  const opt = { target, changeOrigin: false, bypass: () => (mock ? '/index.html' : undefined) };
  return { '/api': opt, '/health': opt, '/merchant': opt, '/test-pay': opt };
};

export default defineConfig({
  plugins: [react()],
  server: { proxy: proxy() },
  build: { outDir: 'dist', sourcemap: false },
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: ['./src/test/setup.ts'],
    css: false,
  },
});
