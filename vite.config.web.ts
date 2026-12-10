// @ts-nocheck
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { resolve } from 'path'
import { pdfjsAssets } from './src/bin/pdfjs-assets.mjs'

export default defineConfig({
  root: resolve(__dirname, 'src/renderer'),
  // Must be root-relative (not './'): the SPA fallback serves index-web.html at
  // deep paths like /chat/<id>, and a relative base would resolve ./assets/...
  // against that path (e.g. /chat/assets/...) instead of the site root, 404ing
  // every script/style and leaving a blank page on direct navigation/refresh.
  base: '/',
  cacheDir: resolve(__dirname, '.vite-web'),
  build: {
    outDir: resolve(__dirname, 'out/web'),
    emptyOutDir: true,
    rolldownOptions: {
      input: {
        index: resolve(__dirname, 'src/renderer/index-web.html')
      },
      output: {
        codeSplitting: {
          groups: [
            {
              name: 'vendor-react',
              test: /node_modules[\\/](?:react|react-dom|scheduler)[\\/]/,
              priority: 30,
            },
            {
              name: 'vendor-markdown',
              test: /node_modules[\\/](?:react-markdown|remark-|rehype-|mdast-|micromark|hast-|unist-|vfile|property-information|decode-named-character-reference|character-entities|comma-separated-tokens|space-separated-tokens|devlop|bail|trough|unified|zwitch|is-plain-obj)/,
              priority: 20,
            },
          ],
        },
      },
    }
  },
  server: {
    port: 9000,
    host: true,
    strictPort: true,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:3000',
        changeOrigin: true,
        ws: true,
      }
    },
    fs: {
      allow: [
        resolve(__dirname)
      ]
    }
  },
  preview: {
    port: 9000,
    host: true,
    strictPort: true,
    allowedHosts: process.env.MINT_TAILSCALE_HOST ? [process.env.MINT_TAILSCALE_HOST] : undefined,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:3000',
        changeOrigin: true,
        ws: true,
      }
    },
  },
  plugins: [
    react(),
    tailwindcss(),
    pdfjsAssets(),
    {
      name: 'rewrite-html',
      configureServer(server) {
        server.middlewares.use((req, res, next) => {
          // Skip Vite's own dev endpoints (/@vite/client, /@react-refresh, /@id/, /@fs/, ...):
          // they have no dot-extension either, so without this check the SPA fallback
          // below would rewrite them to index-web.html, breaking the HMR client and
          // leaving a blank page.
          if (
            req.url &&
            !req.url.startsWith('/api') &&
            !req.url.startsWith('/@') &&
            !/\.[a-zA-Z0-9]+(\?.*)?$/.test(req.url)
          ) {
            req.url = '/index-web.html'
          }
          next()
        })
      },
      configurePreviewServer(server) {
        server.middlewares.use((req, res, next) => {
          if (req.url && !req.url.startsWith('/api') && !/\.[a-zA-Z0-9]+(\?.*)?$/.test(req.url)) {
            req.url = '/index-web.html'
          }
          next()
        })
      }
    }
  ],
  resolve: {
    alias: {
      '@/components/ui': resolve(__dirname, 'src/renderer/shared/components/ui'),
      '@/lib/utils': resolve(__dirname, 'src/renderer/shared/lib/utils'),
      '@': resolve(__dirname, 'src/renderer/src-web'),
      '@shared': resolve(__dirname, 'src/renderer/shared')
    }
  }
})
