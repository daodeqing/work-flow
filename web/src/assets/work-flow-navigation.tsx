import type { ReactNode } from 'react';

const drawings = {
  overview: (
    <>
      <rect x="3.25" y="4.25" width="5.25" height="5.25" rx="1.5" />
      <rect x="3.25" y="14.5" width="5.25" height="5.25" rx="1.5" />
      <rect x="15.5" y="9.35" width="5.25" height="5.25" rx="1.5" />
      <path d="M8.5 6.85h2.25a2 2 0 0 1 2 2v3.15h2.75M8.5 17.15h2.25a2 2 0 0 0 2-2V12" />
    </>
  ),
  ideas: (
    <>
      <path d="M8.4 15.25c0-1.1-.54-1.7-1.24-2.52A6 6 0 1 1 17 12.7c-.72.84-1.4 1.45-1.4 2.55M9 17h6m-4.5 3h3" />
      <path d="M12 14.5V12l-1.6-1.45" />
    </>
  ),
  workflows: (
    <>
      <circle cx="6.25" cy="6.5" r="2.25" />
      <circle cx="17.75" cy="6.5" r="2.25" />
      <circle cx="12" cy="17.5" r="2.25" />
      <path d="M8.5 6.5h7M7.3 8.5l3.55 6.95M16.7 8.5l-3.55 6.95" />
    </>
  ),
  skills: (
    <>
      <path d="M12 3.25 19.25 6.2v5.35c0 4.65-3.05 8.15-7.25 9.45-4.2-1.3-7.25-4.8-7.25-9.45V6.2L12 3.25Z" />
      <path d="m9.15 12.1 2 2 3.85-4.1" />
    </>
  ),
  connections: (
    <>
      <path d="M9.75 14.25 14.25 9.75" />
      <path d="m11.2 7.25 1.85-1.85a3.7 3.7 0 0 1 5.23 5.23l-1.85 1.85" />
      <path d="m12.8 16.75-1.85 1.85a3.7 3.7 0 0 1-5.23-5.23l1.85-1.85" />
    </>
  ),
  capture: (
    <>
      <rect x="4" y="4" width="16" height="16" rx="4.1" />
      <path d="M8.5 12h7m-3.5-3.5v7" />
    </>
  ),
  search: (
    <>
      <circle cx="10.6" cy="10.5" r="5.65" />
      <path d="m14.85 14.75 4.5 4.5" />
    </>
  ),
} satisfies Record<string, ReactNode>;

export type NavigationIcon = keyof typeof drawings;

export function WorkFlowNavigationIcon({ name }: { name: NavigationIcon }) {
  return (
    <svg
      className="wf-nav-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {drawings[name]}
    </svg>
  );
}
