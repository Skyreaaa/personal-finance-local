import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Read the per-start local Rust API token only in the Node.js Vite proxy.
// This file is never imported into React and must never enter a browser bundle.
const localTokenFile = process.env.PENNYGLIDE_LOCAL_AUTH_FILE ||
  fileURLToPath(new URL('../backend-rust/data/.local-api-token', import.meta.url));
const candidatePort = Number(process.env.PENNYGLIDE_API_PORT || '9998');
const apiPort = Number.isInteger(candidatePort) && candidatePort >= 1024 &&
  candidatePort <= 65535 ? candidatePort : 9998;

export default defineConfig({
  plugins: [react()],
  server: {
    host: '127.0.0.1', port: 9999, strictPort: true,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:' + String(apiPort), changeOrigin: false,
        configure(proxy) {
          proxy.on('proxyReq', (proxyReq) => {
            // Never forward a caller-supplied credential, even if the
            // local secret file is temporarily absent or invalid.
            proxyReq.removeHeader('x-pennyglide-local-token');
            try {
              const token = readFileSync(localTokenFile, 'utf8').trim();
              if (/^[A-Za-z0-9_-]{43}$/.test(token)) {
                // Overwrite any caller-provided token header.
                proxyReq.setHeader('x-pennyglide-local-token', token);
              }
            } catch {
              // Rust may not be running yet. An unauthenticated backend
              // request then fails; no placeholder or hardcoded secret.
              proxyReq.removeHeader('x-pennyglide-local-token');
            }
          });
        },
      },
    },
  },
  preview: { host: '127.0.0.1', port: 9999, strictPort: true },
});
