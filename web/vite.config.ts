import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import path from 'node:path'
import { rdriveI18nPlugin } from './tools/i18n-vite-plugin'

export default defineConfig({
  plugins: [rdriveI18nPlugin(), react(), tailwindcss()],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:2778',
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: true,
  },
})
