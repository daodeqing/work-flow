import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss()],
  define: {
    'import.meta.env.VITE_TARGET': JSON.stringify(mode === 'relay' ? 'relay' : 'desktop'),
  },
  build: {
    outDir: mode === 'relay' ? 'dist-relay' : 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1024,
    rollupOptions: {
      output: {
        manualChunks(id) {
          const normalized = id.replace(/\\/g, '/');
          if (
            normalized.includes('/node_modules/react/') ||
            normalized.includes('/node_modules/react-dom/') ||
            normalized.includes('/node_modules/scheduler/')
          ) {
            return 'vendor-react';
          }
          if (
            normalized.includes('/node_modules/animejs/') ||
            normalized.includes('/node_modules/motion/') ||
            normalized.includes('/node_modules/framer-motion/') ||
            normalized.includes('/node_modules/ola/') ||
            normalized.includes('/node_modules/shifty/')
          ) {
            return 'vendor-motion';
          }
          if (normalized.includes('/node_modules/lottie-web/')) {
            return 'vendor-lottie';
          }
          if (normalized.includes('/node_modules/@tauri-apps/')) {
            return 'vendor-tauri';
          }
          if (normalized.includes('/node_modules/@dnd-kit/')) {
            return 'vendor-dnd';
          }
          if (
            normalized.includes('/src/views/OverviewView') ||
            normalized.includes('/src/components/visuals/WorkflowFlowMap')
          ) {
            return 'views-overview';
          }
          if (normalized.includes('/src/views/IdeasView')) {
            return 'views-ideas';
          }
          if (
            normalized.includes('/src/views/WorkflowsView') ||
            normalized.includes('/src/views/advisor/PipelinePanel')
          ) {
            return 'views-workflows';
          }
          if (
            normalized.includes('/src/views/SkillAuditView') ||
            normalized.includes('/src/views/advisor/SkillAuditPanel')
          ) {
            return 'views-skills';
          }
          if (
            normalized.includes('/src/views/SettingsView') ||
            normalized.includes('/src/components/settings/')
          ) {
            return 'views-connections';
          }
        },
      },
    },
  },
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:18420',
      '/mcp': 'http://127.0.0.1:18420',
      '/sse': 'http://127.0.0.1:18420',
    },
  },
}));
