import { defineConfig } from 'vite'
// WebView2 is always a recent Chromium. No inline assets: the page's content policy allows files only.
export default defineConfig({ build: { target: 'chrome120', assetsInlineLimit: 0, modulePreload: { polyfill: false } } })
