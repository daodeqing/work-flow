import type { ReactNode } from 'react';

const drawings = {
  overview: <><rect x="3.25" y="3.25" width="17.5" height="17.5" rx="4" /><path d="M7.75 15.4v-3.15m4.25 3.15v-6.8m4.25 6.8v-4.8" /></>,
  projects: <><path d="M3.5 9V7a2 2 0 0 1 2-2h4.1l2 2H18a2.5 2.5 0 0 1 2.5 2.5v7A2.5 2.5 0 0 1 18 19H6a2.5 2.5 0 0 1-2.5-2.5V9Z" /><path d="M8 11.5h8m-8 3.75h5" /></>,
  ideas: <><path d="M8.4 15.25c0-1.1-.54-1.7-1.24-2.52A6 6 0 1 1 17 12.7c-.72.84-1.4 1.45-1.4 2.55M9 17h6m-4.5 3h3" /><path d="M12 14.5V12l-1.6-1.45" /></>,
  advisor: <><path d="M12 4.5v2.75m-7.5 9H3m18 0h-1.5" /><rect x="5" y="7.25" width="14" height="12.25" rx="4" /><path d="M9 12.4v.8m6-.8v.8m-4.5 3.15h3" /><circle cx="12" cy="3.7" r=".8" /></>,
  proxy: <><rect x="3.25" y="8.25" width="6" height="7.5" rx="1.6" /><rect x="14.75" y="3.5" width="6" height="6" rx="1.5" /><rect x="14.75" y="14.5" width="6" height="6" rx="1.5" /><path d="M9.25 12h2.5m0 0V8.5a2 2 0 0 1 2-2h1m-3 5.5v3.5a2 2 0 0 0 2 2h1" /></>,
  settings: <><path d="M4 6h16M4 12h16M4 18h16" /><circle cx="8" cy="6" r="2.15" fill="var(--wf-nav-glyph-surface, white)" /><circle cx="15.5" cy="12" r="2.15" fill="var(--wf-nav-glyph-surface, white)" /><circle cx="10.5" cy="18" r="2.15" fill="var(--wf-nav-glyph-surface, white)" /></>,
  capture: <><rect x="4" y="4" width="16" height="16" rx="4.1" /><path d="M8.5 12h7m-3.5-3.5v7" /></>,
  search: <><circle cx="10.6" cy="10.5" r="5.65" /><path d="m14.85 14.75 4.5 4.5" /></>,
} satisfies Record<string, ReactNode>;

export type NavigationIcon = keyof typeof drawings;

export function WorkFlowNavigationIcon({ name }: { name: NavigationIcon }) {
  return (
    <svg className="wf-nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor"
      strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"
      focusable="false">
      {drawings[name]}
    </svg>
  );
}
