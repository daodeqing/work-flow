import type { ReactNode } from 'react';

interface EmptyStateProps {
  title: string;
  description?: string;
  icon: ReactNode;
}

export function EmptyState({ title, description, icon }: EmptyStateProps) {
  return (
    <div className="wf-empty-state" role="status">
      <span className="wf-empty-state__icon" aria-hidden="true">
        {icon}
      </span>
      <p className="wf-empty-state__heading">{title}</p>
      {description && <p className="wf-empty-state__detail">{description}</p>}
    </div>
  );
}
