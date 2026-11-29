import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

const ECPA_SCOPE = '.ecpa-embed-root';
const SKIP_AT_RULE_NAMES = new Set([
  'keyframes',
  '-webkit-keyframes',
  '-moz-keyframes',
  'font-face',
  'property',
  'counter-style',
  'page',
  'font-palette-values',
  'position-try',
]);
const ECPA_LAYER_MAP: Record<string, string> = {
  reset: 'ecpa-reset',
  tokens: 'base',
  primitives: 'ecpa-primitives',
  components: 'components',
  pages: 'ecpa-pages',
  theme: 'ecpa-theme',
};

interface PostcssNodeLike {
  type: string;
  name?: string;
  params?: string;
  selector?: string;
  parent?: PostcssNodeLike;
  nodes?: PostcssNodeLike[];
  source?: { input?: { file?: string } };
  walkAtRules?: (callback: (atRule: PostcssNodeLike) => void) => void;
  walkRules?: (callback: (rule: PostcssNodeLike) => void) => void;
}

function splitSelectorList(selector: string): string[] {
  const parts: string[] = [];
  let current = '';
  let parenDepth = 0;
  let bracketDepth = 0;
  let quote: string | null = null;

  for (let i = 0; i < selector.length; i += 1) {
    const ch = selector[i];
    if (quote) {
      current += ch;
      if (ch === '\\' && i + 1 < selector.length) {
        current += selector[i + 1];
        i += 1;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      current += ch;
      continue;
    }
    if (ch === '(') parenDepth += 1;
    else if (ch === ')') parenDepth = Math.max(0, parenDepth - 1);
    else if (ch === '[') bracketDepth += 1;
    else if (ch === ']') bracketDepth = Math.max(0, bracketDepth - 1);
    else if (ch === ',' && parenDepth === 0 && bracketDepth === 0) {
      const trimmed = current.trim();
      if (trimmed) parts.push(trimmed);
      current = '';
      continue;
    }
    current += ch;
  }
  const tail = current.trim();
  if (tail) parts.push(tail);
  return parts;
}

function scopeSingleSelector(rawSelector: string): string[] {
  const sel = rawSelector.trim();
  if (!sel) return [];
  if (sel.startsWith(ECPA_SCOPE)) return [sel];

  // Handle `:root[data-window-material] :is(body, #root, ...)` cleanly
  const isBodyRootMatch = sel.match(/^(:root(?:\[[^\]]+\]|:[a-zA-Z-]+(?:\([^)]*\))?)*)\s+:is\(([^)]+)\)$/);
  if (isBodyRootMatch) {
    const host = isBodyRootMatch[1].replace(/^:root/, ECPA_SCOPE);
    const items = splitSelectorList(isBodyRootMatch[2]);
    const hasRootRef = items.some((item) => item === 'body' || item === 'html' || item === '#root');
    const rest = items.filter((item) => item !== 'body' && item !== 'html' && item !== '#root');
    const out: string[] = [];
    if (hasRootRef) out.push(host);
    if (rest.length > 0) out.push(`${host} :is(${rest.join(', ')})`);
    return out;
  }

  // Map leading `:root`, `html`, `body`, `#root` to `.ecpa-embed-root`
  const rootMatch = sel.match(/^(?::root|html|body|#root)(?=$|[\s>+~.:[#])/);
  if (rootMatch) {
    let scoped = ECPA_SCOPE + sel.slice(rootMatch[0].length);
    // Collapse redundant descendant `body` / `#root` immediately following `.ecpa-embed-root...`
    scoped = scoped.replace(
      /^(\.ecpa-embed-root(?:[^\s>+~]*))\s+(?:body|#root)(?=$|[\s>+~.:[#])/,
      '$1',
    );
    return [scoped];
  }

  // Map leading `[data-theme...]` / `[data-window-material...]` onto `.ecpa-embed-root[...]`
  if (/^\[data-(?:theme|window-material)/.test(sel)) {
    return [`${ECPA_SCOPE}${sel}`];
  }

  return [`${ECPA_SCOPE} ${sel}`];
}

function isInsideSkippedAtRule(node: PostcssNodeLike): boolean {
  let parent = node.parent;
  while (parent) {
    if (parent.type === 'atrule' && parent.name && SKIP_AT_RULE_NAMES.has(parent.name.toLowerCase())) {
      return true;
    }
    parent = parent.parent;
  }
  return false;
}

function mapEcpaLayerNames(params: string): string {
  return params
    .split(',')
    .map((part) => {
      const trimmed = part.trim();
      return ECPA_LAYER_MAP[trimmed] ?? trimmed;
    })
    .join(', ');
}

function createEcpaPostcssScopePlugin() {
  return {
    postcssPlugin: 'ecpa-scope-css',
    Once(root: PostcssNodeLike) {
      const rawFile = root.source?.input?.file;
      if (!rawFile) return;
      const normalized = rawFile.replace(/\\/g, '/');
      const cleanFile = normalized.split(/[?#]/, 1)[0];
      if (!cleanFile.includes('/src/ecpa/')) return;
      if (/\.module\.(?:css|scss|sass)$/i.test(cleanFile)) return;

      root.walkAtRules?.((atRule) => {
        if (atRule.name === 'layer' && atRule.params) {
          atRule.params = mapEcpaLayerNames(atRule.params);
        }
      });

      root.walkRules?.((rule) => {
        if (!rule.selector) return;
        if (rule.parent && rule.parent.type === 'rule') return;
        if (isInsideSkippedAtRule(rule)) return;

        const scoped: string[] = [];
        const seen = new Set<string>();
        for (const part of splitSelectorList(rule.selector)) {
          for (const next of scopeSingleSelector(part)) {
            if (!seen.has(next)) {
              seen.add(next);
              scoped.push(next);
            }
          }
        }
        if (scoped.length > 0) {
          rule.selector = scoped.join(', ');
        }
      });
    },
  };
}

function ecpaScopedCssPlugin(): Plugin {
  const postcssPlugin = createEcpaPostcssScopePlugin();
  return {
    name: 'ecpa-scoped-css',
    config(userConfig) {
      const existingPostcss =
        userConfig.css?.postcss && typeof userConfig.css.postcss === 'object'
          ? userConfig.css.postcss
          : undefined;
      const existingPlugins = Array.isArray(existingPostcss?.plugins)
        ? existingPostcss.plugins
        : [];
      return {
        css: {
          postcss: {
            ...(existingPostcss ?? {}),
            plugins: [...existingPlugins, postcssPlugin as never],
          },
        },
      };
    },
  };
}

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss(), ecpaScopedCssPlugin()],
  define: {
    'import.meta.env.VITE_TARGET': JSON.stringify(mode === 'relay' ? 'relay' : 'desktop'),
  },
  build: {
    outDir: mode === 'relay' ? 'dist-relay' : 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 2048,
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
          if (normalized.includes('/node_modules/lucide-react/')) {
            return 'vendor-icons';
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
          if (normalized.includes('/node_modules/three/')) {
            return 'vendor-three';
          }
          if (normalized.includes('/node_modules/konva/')) {
            return 'vendor-konva';
          }
          if (normalized.includes('/node_modules/@tauri-apps/')) {
            return 'vendor-tauri';
          }
          if (normalized.includes('/node_modules/@dnd-kit/')) {
            return 'vendor-dnd';
          }
          if (
            normalized.includes('/node_modules/@codemirror/') ||
            normalized.includes('/node_modules/@uiw/react-codemirror/')
          ) {
            return 'vendor-codemirror';
          }
          if (/\/src\/ecpa\/i18n\/(?:locales\/[^/]+|resources|ja|ru|traditional|easyMode|home|authFileList|themeDiy|acp)\.ts$/.test(normalized)) {
            return 'ecpa-translations';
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
}))
