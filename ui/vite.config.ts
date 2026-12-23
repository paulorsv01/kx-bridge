import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { viteSingleFile } from 'vite-plugin-singlefile'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  // OrcaSlicer's Device tab loads one document and no other file.
  plugins: [react(), tailwindcss(), viteSingleFile()],
  build: { target: 'chrome111' },
  server: { proxy: { '/api': 'http://127.0.0.1:7125' } },
  test: { environment: 'jsdom', setupFiles: 'src/test/setup.ts', restoreMocks: true },
})
