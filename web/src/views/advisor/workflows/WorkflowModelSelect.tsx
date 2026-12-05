import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { Check, ChevronDown, Search } from '../../../assets/work-flow-action-icons';
import { Button } from '../../../components/ui/Button';
import { EmptyState } from '../../../components/ui/EmptyState';
import { useI18n } from '../../../i18n';
import type { WorkflowModelOption } from './workflowHelpers';

interface WorkflowModelSelectProps {
  value: string;
  options: WorkflowModelOption[];
  onChange: (modelId: string) => void;
  dataTestId: string;
  label: string;
  compact?: boolean;
  emptyHint?: string;
}

export function WorkflowModelSelect({
  value,
  options,
  onChange,
  dataTestId,
  label,
  compact = false,
  emptyHint,
}: WorkflowModelSelectProps) {
  const { tx } = useI18n();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const listId = useId();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const optionsRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) {
      setQuery('');
      return;
    }
    searchInputRef.current?.focus();

    const handleMouseDown = (event: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener('mousedown', handleMouseDown);
    return () => {
      document.removeEventListener('mousedown', handleMouseDown);
    };
  }, [open]);

  const trimmedQuery = query.trim().toLowerCase();
  const filteredOptions = useMemo(() => {
    if (!trimmedQuery) return options;
    return options.filter(
      (opt) =>
        opt.id.toLowerCase().includes(trimmedQuery) ||
        opt.provider.toLowerCase().includes(trimmedQuery) ||
        opt.sourceLabel.toLowerCase().includes(trimmedQuery),
    );
  }, [options, trimmedQuery]);

  const trimmedValue = value.trim();
  const triggerLabel = trimmedValue
    ? trimmedValue
    : tx('跟随客户端默认模型', 'Follow client default');

  const selectValue = (next: string) => {
    onChange(next);
    setOpen(false);
    triggerRef.current?.focus();
  };

  const handleNavigation = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape' && open) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      triggerRef.current?.focus();
      return;
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    if (!open) {
      setOpen(true);
      return;
    }
    const items = Array.from(
      optionsRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [],
    );
    if (!items.length) return;
    const current = items.indexOf(event.target as HTMLButtonElement);
    const direction = event.key === 'ArrowDown' ? 1 : -1;
    const next = current < 0 && direction < 0
      ? items.length - 1
      : Math.min(current + direction, items.length - 1);
    if (next < 0) searchInputRef.current?.focus();
    else items[next]?.focus();
  };

  return (
    <div
      ref={containerRef}
      className="relative min-w-0"
      onKeyDown={handleNavigation}
      onBlur={(event) => {
        if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) setOpen(false);
      }}
    >
      <Button
        ref={triggerRef}
        size={compact ? 'xs' : 'sm'}
        variant="secondary"
        data-testid={dataTestId}
        aria-label={tx(`${label}：${triggerLabel}`, `${label}: ${triggerLabel}`)}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        title={triggerLabel}
        onClick={() => setOpen((prev) => !prev)}
        className="w-full justify-between gap-1.5 text-left"
      >
        <span className={`truncate ${trimmedValue ? 'font-mono' : 'font-medium'}`}>
          {triggerLabel}
        </span>
        <ChevronDown
          aria-hidden="true"
          className={`h-3.5 w-3.5 shrink-0 transition-transform motion-reduce:transition-none ${open ? 'rotate-180' : ''}`}
        />
      </Button>

      {open && (
        <div
          data-testid={`${dataTestId}-popover`}
          className="absolute inset-x-0 top-full z-40 mt-1.5 rounded-xl border border-[var(--wf-control-edge)] bg-[var(--wf-control-fill)] p-2 shadow-lg md:left-auto md:w-72"
        >
          <div className="wf-field-icon mb-1.5">
            <Search aria-hidden="true" />
            <input
              ref={searchInputRef}
              type="search"
              data-testid={`${dataTestId}-search`}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              aria-label={tx('搜索已启用的模型', 'Search enabled models')}
              placeholder={tx('搜索已启用模型（按名称/厂商）...', 'Search enabled models...')}
              className="wf-input"
            />
          </div>

          <div
            id={listId}
            role="listbox"
            aria-label={label}
            ref={optionsRef}
            className="max-h-60 space-y-0.5 overflow-y-auto px-1 py-1"
          >
            {(!trimmedQuery || '默认 default'.includes(trimmedQuery)) && (
              <Button
                variant="ghost"
                size="xs"
                role="option"
                tabIndex={-1}
                aria-selected={!trimmedValue}
                data-testid={`${dataTestId}-opt-default`}
                onClick={() => selectValue('')}
                className="w-full justify-between text-left aria-selected:bg-[var(--wf-control-selected)] aria-selected:text-[var(--wf-control-selected-ink)]"
              >
                <span className="truncate">
                  {tx('跟随客户端默认模型', 'Follow client default')}
                </span>
                {!trimmedValue && <Check aria-hidden="true" className="size-3.5 shrink-0" />}
              </Button>
            )}

            {filteredOptions.map((opt) => {
              const selected = trimmedValue === opt.id;
              return (
                <Button
                  key={opt.id}
                  variant="ghost"
                  size="xs"
                  role="option"
                  tabIndex={-1}
                  aria-selected={selected}
                  data-testid={`${dataTestId}-opt-${opt.id}`}
                  onClick={() => selectValue(opt.id)}
                  className="w-full justify-between py-1.5 text-left aria-selected:bg-[var(--wf-control-selected)] aria-selected:text-[var(--wf-control-selected-ink)]"
                >
                  <span className="min-w-0 flex-1">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <span className="truncate font-mono text-[12px] font-medium">
                        {opt.displayName && opt.displayName !== opt.id
                          ? `${opt.displayName} (${opt.id})`
                          : opt.id}
                      </span>
                      {opt.recommended && (
                        <span className="shrink-0 rounded bg-[#ECFDF5] px-1.5 py-0.5 text-[10px] font-medium text-[#047857]">
                          {tx('当前可用', 'Available')}
                        </span>
                      )}
                    </span>
                    <span className="block truncate text-[10.5px] font-normal text-[var(--ink-muted)]">
                      {opt.provider} · {opt.sourceLabel}
                    </span>
                  </span>
                  {selected && <Check aria-hidden="true" className="size-3.5 shrink-0" />}
                </Button>
              );
            })}
          </div>
          {filteredOptions.length === 0 && (
            <EmptyState
              title={options.length === 0 ? tx('暂无已启用模型', 'No enabled models') : tx('没有匹配的模型', 'No matching models')}
              description={emptyHint || (options.length === 0
                ? tx('点击「刷新探测」加载本地客户端模型。', 'Click Refresh to discover local client models.')
                : tx('请更换搜索关键词。', 'Try a different search term.'))}
              icon={<Search size={18} />}
            />
          )}
        </div>
      )}
    </div>
  );
}
