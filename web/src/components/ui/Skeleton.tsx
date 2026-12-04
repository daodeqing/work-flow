import { clsx } from 'clsx';

export type SkeletonRounded = 'sm' | 'md' | 'lg' | 'xl' | 'full';

export interface SkeletonProps {
  className?: string;
  rounded?: SkeletonRounded;
}

const ROUNDED_CLASSES: Record<SkeletonRounded, string> = {
  sm: 'rounded-sm',
  md: 'rounded-md',
  lg: 'rounded-lg',
  xl: 'rounded-xl',
  full: 'rounded-full',
};

/**
 * Static neutral grey skeleton silhouette block (`.wp-skeleton`).
 * Uses zero infinite CSS animations to satisfy low-overhead guarantees.
 */
export function Skeleton({ className, rounded = 'md' }: SkeletonProps) {
  return (
    <div
      aria-hidden="true"
      className={clsx('wp-skeleton block', ROUNDED_CLASSES[rounded], className)}
    />
  );
}

export interface SkeletonCardProps {
  className?: string;
  lines?: number;
  showHeader?: boolean;
  showFooter?: boolean;
}

export function SkeletonCard({
  className,
  lines = 3,
  showHeader = true,
  showFooter = false,
}: SkeletonCardProps) {
  const lineWidths = ['w-full', 'w-5/6', 'w-2/3', 'w-4/5'];
  return (
    <div className={clsx('surface-card rounded-2xl p-5 space-y-3.5', className)}>
      {showHeader && (
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0 flex-1">
            <Skeleton className="h-9 w-9 shrink-0" rounded="lg" />
            <div className="space-y-1.5 min-w-0 flex-1">
              <Skeleton className="h-4 w-36 max-w-[75%]" rounded="md" />
              <Skeleton className="h-3 w-24 max-w-[55%]" rounded="sm" />
            </div>
          </div>
          <Skeleton className="h-5 w-16 shrink-0" rounded="full" />
        </div>
      )}
      <div className="space-y-2">
        {Array.from({ length: Math.max(1, lines) }).map((_, idx) => (
          <Skeleton
            key={idx}
            className={clsx('h-3', lineWidths[idx % lineWidths.length])}
            rounded="sm"
          />
        ))}
      </div>
      {showFooter && (
        <div className="flex items-center justify-between gap-2 pt-1">
          <Skeleton className="h-5 w-20" rounded="full" />
          <Skeleton className="h-5 w-14" rounded="md" />
        </div>
      )}
    </div>
  );
}

export type ViewSkeletonVariant =
  | 'overview'
  | 'ideas'
  | 'workflows'
  | 'skills'
  | 'connections'
  | 'board'
  | 'advisor'
  | 'settings'
  | 'pipeline'
  | 'mobile'
  | 'list';

export interface ViewSkeletonProps {
  variant: ViewSkeletonVariant;
  label?: string;
  className?: string;
}

function MastheadSkeleton({ withAction = true }: { withAction?: boolean }) {
  return (
    <div className="flex min-h-[40px] flex-wrap items-center justify-between gap-3">
      <div className="flex items-center gap-3 min-w-0">
        <Skeleton className="h-7 w-32 max-w-full" rounded="lg" />
        <Skeleton className="hidden sm:block h-5 w-24" rounded="full" />
      </div>
      {withAction && (
        <div className="flex items-center gap-2 shrink-0">
          <Skeleton className="h-8 w-20" rounded="lg" />
        </div>
      )}
    </div>
  );
}

function ConnectionsSkeletonBody() {
  return (
    <>
      <MastheadSkeleton withAction={false} />
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        {[0, 1].map((idx) => (
          <div key={idx} className="surface-card rounded-2xl p-5 space-y-4">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-3 min-w-0 flex-1">
                <Skeleton className="h-9 w-9 shrink-0" rounded="lg" />
                <div className="space-y-1.5 min-w-0 flex-1">
                  <Skeleton className="h-5 w-36 max-w-[70%]" rounded="md" />
                  <Skeleton className="h-3 w-48 max-w-[85%]" rounded="sm" />
                </div>
              </div>
              <Skeleton className="h-6 w-20 shrink-0" rounded="full" />
            </div>
            <div className="space-y-2.5">
              <Skeleton className="h-11 w-full" rounded="lg" />
              <Skeleton className="h-11 w-full" rounded="lg" />
            </div>
            <div className="flex justify-end gap-2 pt-1">
              <Skeleton className="h-9 w-24" rounded="lg" />
              <Skeleton className="h-9 w-28" rounded="lg" />
            </div>
          </div>
        ))}
      </div>
    </>
  );
}

export function ViewSkeleton({ variant, label, className }: ViewSkeletonProps) {
  const ariaLabel = label ?? 'Loading';

  return (
    <div
      role="status"
      aria-live="polite"
      aria-busy="true"
      aria-label={ariaLabel}
      data-testid={`view-skeleton-${variant}`}
      data-skeleton="true"
      className={clsx('w-full space-y-5', className)}
    >
      <span className="sr-only">{ariaLabel}</span>

      {/* Pure Workspace Flow Map geometry: slim masthead + 3-column topology card (zero KPI cards, zero charts) */}
      {variant === 'overview' && (
        <>
          <MastheadSkeleton />
          <div className="surface-card rounded-2xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <Skeleton className="h-5 w-32" rounded="md" />
              <div className="flex flex-wrap items-center gap-2">
                <Skeleton className="h-8 w-20" rounded="lg" />
                <Skeleton className="h-8 w-20" rounded="lg" />
                <Skeleton className="h-8 w-20" rounded="lg" />
              </div>
            </div>
            <div className="rounded-xl border border-[#E5E9F0] bg-[#F4F6FA] p-4">
              <div className="grid grid-cols-1 gap-4 lg:grid-cols-[196px_minmax(0,1fr)_220px] lg:gap-x-10 items-start">
                <div className="space-y-2">
                  <Skeleton className="h-4 w-20" rounded="sm" />
                  {[0, 1, 2, 3].map((idx) => (
                    <Skeleton key={idx} className="h-10 w-full" rounded="xl" />
                  ))}
                </div>
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <Skeleton className="h-4 w-28" rounded="sm" />
                    <Skeleton className="h-6 w-28" rounded="lg" />
                  </div>
                  {[0, 1, 2, 3].map((idx) => (
                    <Skeleton key={idx} className="h-14 w-full" rounded="xl" />
                  ))}
                </div>
                <div className="space-y-2">
                  <Skeleton className="h-4 w-24" rounded="sm" />
                  {[0, 1, 2].map((idx) => (
                    <Skeleton key={idx} className="h-14 w-full" rounded="xl" />
                  ))}
                </div>
              </div>
            </div>
            <Skeleton className="h-4 w-72 max-w-full" rounded="sm" />
          </div>
        </>
      )}

      {variant === 'ideas' && (
        <>
          <MastheadSkeleton />
          <div className="surface-card rounded-2xl p-4 space-y-3">
            <div className="flex flex-col sm:flex-row gap-2.5">
              <Skeleton className="h-10 flex-1" rounded="lg" />
              <Skeleton className="h-10 w-28 shrink-0" rounded="lg" />
            </div>
            <div className="flex flex-wrap gap-2">
              <Skeleton className="h-7 w-20" rounded="full" />
              <Skeleton className="h-7 w-24" rounded="full" />
              <Skeleton className="h-7 w-16" rounded="full" />
            </div>
          </div>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            {[0, 1, 2, 3].map((idx) => (
              <SkeletonCard key={idx} lines={2} showFooter />
            ))}
          </div>
        </>
      )}

      {(variant === 'workflows' || variant === 'pipeline') && (
        <>
          <MastheadSkeleton />
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
            <div className="space-y-3 lg:col-span-4">
              {[0, 1, 2, 3].map((idx) => (
                <div key={idx} className="surface-card rounded-xl p-3.5 space-y-2">
                  <Skeleton className="h-4 w-40 max-w-[80%]" rounded="md" />
                  <Skeleton className="h-3 w-28 max-w-[60%]" rounded="sm" />
                </div>
              ))}
            </div>
            <div className="surface-card rounded-2xl p-5 space-y-4 lg:col-span-8">
              <div className="flex items-center justify-between gap-3">
                <Skeleton className="h-5 w-48 max-w-[65%]" rounded="md" />
                <Skeleton className="h-8 w-24 shrink-0" rounded="lg" />
              </div>
              <Skeleton className="h-24 w-full" rounded="xl" />
              <Skeleton className="h-24 w-full" rounded="xl" />
              <div className="flex justify-end gap-2">
                <Skeleton className="h-9 w-24" rounded="lg" />
                <Skeleton className="h-9 w-28" rounded="lg" />
              </div>
            </div>
          </div>
        </>
      )}

      {variant === 'skills' && (
        <>
          <MastheadSkeleton />
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {[0, 1, 2, 3].map((idx) => (
              <div key={idx} className="surface-card rounded-xl p-3.5 space-y-2">
                <Skeleton className="h-3 w-20" rounded="sm" />
                <Skeleton className="h-6 w-12" rounded="md" />
              </div>
            ))}
          </div>
          <div className="surface-card rounded-2xl divide-y divide-[#EEF2F7]">
            {[0, 1, 2, 3, 4].map((idx) => (
              <div key={idx} className="flex items-center justify-between gap-3 p-4">
                <div className="space-y-1.5 min-w-0 flex-1">
                  <Skeleton className="h-4 w-44 max-w-[70%]" rounded="md" />
                  <Skeleton className="h-3 w-64 max-w-[85%]" rounded="sm" />
                </div>
                <Skeleton className="h-6 w-20 shrink-0" rounded="full" />
              </div>
            ))}
          </div>
        </>
      )}

      {(variant === 'connections' || variant === 'settings') && <ConnectionsSkeletonBody />}

      {variant === 'board' && (
        <>
          <MastheadSkeleton />
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {[0, 1, 2, 3, 4, 5].map((idx) => (
              <SkeletonCard key={idx} lines={2} showFooter />
            ))}
          </div>
        </>
      )}

      {variant === 'advisor' && (
        <>
          <MastheadSkeleton />
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
            <div className="space-y-3 lg:col-span-4">
              {[0, 1, 2].map((idx) => (
                <SkeletonCard key={idx} lines={2} />
              ))}
            </div>
            <div className="surface-card rounded-2xl p-5 space-y-4 lg:col-span-8">
              <Skeleton className="h-5 w-48" rounded="md" />
              <Skeleton className="h-32 w-full" rounded="xl" />
            </div>
          </div>
        </>
      )}

      {variant === 'mobile' && (
        <>
          <div className="flex items-center justify-between gap-3">
            <Skeleton className="h-6 w-32" rounded="lg" />
            <Skeleton className="h-8 w-20" rounded="lg" />
          </div>
          <div className="grid grid-cols-2 gap-2.5">
            {[0, 1, 2, 3].map((idx) => (
              <div key={idx} className="surface-card rounded-xl p-3 space-y-2">
                <Skeleton className="h-3 w-16" rounded="sm" />
                <Skeleton className="h-6 w-12" rounded="md" />
              </div>
            ))}
          </div>
          <div className="space-y-2.5">
            {[0, 1, 2].map((idx) => (
              <SkeletonCard key={idx} lines={2} showHeader />
            ))}
          </div>
        </>
      )}

      {variant === 'list' && (
        <>
          <MastheadSkeleton />
          <div className="surface-card rounded-2xl divide-y divide-[#EEF2F7]">
            {[0, 1, 2, 3].map((idx) => (
              <div key={idx} className="flex items-center justify-between gap-3 p-4">
                <div className="flex items-center gap-3 min-w-0 flex-1">
                  <Skeleton className="h-9 w-9 shrink-0" rounded="lg" />
                  <div className="space-y-1.5 min-w-0 flex-1">
                    <Skeleton className="h-4 w-48 max-w-[75%]" rounded="md" />
                    <Skeleton className="h-3 w-32 max-w-[55%]" rounded="sm" />
                  </div>
                </div>
                <Skeleton className="h-6 w-16 shrink-0" rounded="full" />
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
