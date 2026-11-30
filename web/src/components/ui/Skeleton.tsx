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
 * Uses zero infinite CSS animations to satisfy E07 low-overhead guarantees.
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
  | 'board'
  | 'ideas'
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
        <Skeleton className="h-7 w-36 max-w-full" rounded="lg" />
        <Skeleton className="hidden sm:block h-5 w-28" rounded="full" />
      </div>
      {withAction && (
        <div className="flex items-center gap-2 shrink-0">
          <Skeleton className="h-8 w-24" rounded="lg" />
          <Skeleton className="h-8 w-20" rounded="lg" />
        </div>
      )}
    </div>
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

      {variant === 'overview' && (
        <>
          <MastheadSkeleton />
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
            {[0, 1, 2, 3].map((idx) => (
              <div key={idx} className="surface-card rounded-2xl p-4 space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <Skeleton className="h-3.5 w-24" rounded="sm" />
                  <Skeleton className="h-7 w-7 shrink-0" rounded="lg" />
                </div>
                <Skeleton className="h-7 w-16" rounded="md" />
                <Skeleton className="h-3 w-32 max-w-[85%]" rounded="sm" />
              </div>
            ))}
          </div>
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            <div className="surface-card rounded-2xl p-5 space-y-4 lg:col-span-2">
              <div className="flex items-center justify-between gap-3">
                <Skeleton className="h-4 w-40 max-w-[60%]" rounded="md" />
                <Skeleton className="h-7 w-28" rounded="lg" />
              </div>
              <Skeleton className="h-44 w-full" rounded="xl" />
            </div>
            <div className="surface-card rounded-2xl p-5 space-y-4">
              <Skeleton className="h-4 w-32" rounded="md" />
              <div className="flex items-center justify-center py-3">
                <Skeleton className="h-32 w-32" rounded="full" />
              </div>
              <div className="space-y-2">
                <Skeleton className="h-3 w-full" rounded="sm" />
                <Skeleton className="h-3 w-4/5" rounded="sm" />
              </div>
            </div>
          </div>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {[0, 1, 2].map((idx) => (
              <SkeletonCard key={idx} lines={2} showFooter />
            ))}
          </div>
        </>
      )}

      {variant === 'board' && (
        <>
          <MastheadSkeleton />
          <div className="flex flex-wrap items-center gap-2">
            {[0, 1, 2, 3, 4].map((idx) => (
              <Skeleton key={idx} className="h-8 w-20" rounded="full" />
            ))}
          </div>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {[0, 1, 2, 3, 4, 5].map((idx) => (
              <SkeletonCard key={idx} lines={2} showFooter />
            ))}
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

      {variant === 'advisor' && (
        <>
          <MastheadSkeleton />
          <div className="flex flex-wrap items-center gap-2 border-b border-[#E5E9F0] pb-3">
            {[0, 1, 2, 3].map((idx) => (
              <Skeleton key={idx} className="h-8 w-24" rounded="lg" />
            ))}
          </div>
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
              <Skeleton className="h-28 w-full" rounded="xl" />
              <Skeleton className="h-24 w-full" rounded="xl" />
              <div className="flex justify-end gap-2">
                <Skeleton className="h-9 w-24" rounded="lg" />
                <Skeleton className="h-9 w-28" rounded="lg" />
              </div>
            </div>
          </div>
        </>
      )}

      {variant === 'settings' && (
        <>
          <MastheadSkeleton withAction={false} />
          <div className="space-y-4">
            {[0, 1, 2].map((idx) => (
              <div key={idx} className="surface-card rounded-2xl p-5 space-y-4">
                <div className="flex items-center justify-between gap-3">
                  <Skeleton className="h-5 w-44 max-w-[65%]" rounded="md" />
                  <Skeleton className="h-6 w-20 shrink-0" rounded="full" />
                </div>
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div className="space-y-1.5">
                    <Skeleton className="h-3.5 w-24" rounded="sm" />
                    <Skeleton className="h-10 w-full" rounded="lg" />
                  </div>
                  <div className="space-y-1.5">
                    <Skeleton className="h-3.5 w-28" rounded="sm" />
                    <Skeleton className="h-10 w-full" rounded="lg" />
                  </div>
                </div>
                <div className="flex justify-end">
                  <Skeleton className="h-9 w-28" rounded="lg" />
                </div>
              </div>
            ))}
          </div>
        </>
      )}

      {variant === 'pipeline' && (
        <>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <Skeleton className="h-9 w-56 max-w-full" rounded="lg" />
            <div className="flex items-center gap-2">
              <Skeleton className="h-9 w-24" rounded="lg" />
              <Skeleton className="h-9 w-28" rounded="lg" />
            </div>
          </div>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {[0, 1, 2, 3].map((idx) => (
              <div key={idx} className="surface-card rounded-xl p-3.5 space-y-2">
                <Skeleton className="h-3 w-20" rounded="sm" />
                <Skeleton className="h-6 w-12" rounded="md" />
              </div>
            ))}
          </div>
          <div className="space-y-3">
            {[0, 1, 2].map((idx) => (
              <SkeletonCard key={idx} lines={2} showFooter />
            ))}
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
