import {defineConfig} from '@playwright/test'
export default defineConfig({
  testDir: 'tests',
  testMatch: ['*.test.ts', '*.spec.ts'],
  use: {
    baseURL:'http://127.0.0.1:1421',
    viewport:{width:630,height:497},
    deviceScaleFactor:1.5,
  },
  webServer: process.argv.includes('watchlist.test.ts') ? undefined : {
    command: 'npx vite --host 127.0.0.1 --port 1421 --strictPort',
    url:'http://127.0.0.1:1421'
  }
})
