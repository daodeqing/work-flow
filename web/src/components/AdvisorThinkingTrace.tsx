import { useEffect, useId, useRef, useState } from 'react';
import { Brain, ChevronDown, ChevronRight, Eye, Terminal } from '../assets/work-flow-action-icons';
import { useI18n } from '../i18n';
import { truncateLabel } from '../lib/advisorPrefs';
import { Button } from './ui/Button';

export interface AdvisorThinkingTraceProps {
  reasoning?: string;
  tools?: string[];
  isStreaming?: boolean;
  elapsedSec?: number;
  mode?: string;
  compact?: boolean;
}

export function AdvisorThinkingTrace({
  reasoning,
  tools,
  isStreaming = false,
  elapsedSec,
  mode,
  compact = false,
}: AdvisorThinkingTraceProps) {
  const traceId = useId();
  const { tx } = useI18n();
  const cleanReasoning = (reasoning ?? '').trim();
  const toolList = (tools ?? []).filter((t) => t.trim().length > 0);
  const hasContent = cleanReasoning.length > 0 || toolList.length > 0;

  const [expanded, setExpanded] = useState<boolean>(isStreaming);
  const userToggledRef = useRef(false);
  const wasStreamingRef = useRef(isStreaming);

  // Auto-expand when streaming starts; auto-collapse once answer finishes
  useEffect(() => {
    if (isStreaming && !wasStreamingRef.current) {
      userToggledRef.current = false;
      setExpanded(true);
    } else if (!isStreaming && wasStreamingRef.current) {
      if (!userToggledRef.current) {
        setExpanded(false);
      }
    }
    wasStreamingRef.current = isStreaming;
  }, [isStreaming]);

  if (!isStreaming && !hasContent) return null;

  const formattedSec =
    typeof elapsedSec === 'number' && Number.isFinite(elapsedSec) && elapsedSec >= 0
      ? `${elapsedSec.toFixed(1)}s`
      : null;

  let summaryText: string;
  if (isStreaming) {
    if (toolList.length > 0) {
      summaryText = formattedSec
        ? tx(`只读调研中 ${formattedSec} · ${toolList.length} 步`, `Inspecting ${formattedSec} · ${toolList.length}`)
        : tx(`只读调研中 · ${toolList.length} 步`, `Inspecting · ${toolList.length}`);
    } else {
      summaryText = formattedSec
        ? tx(`思考中 ${formattedSec}`, `Thinking ${formattedSec}`)
        : mode === 'cli'
          ? tx('只读调研中…', 'Inspecting...')
          : tx('思考中…', 'Thinking...');
    }
  } else if (toolList.length > 0 && cleanReasoning) {
    summaryText = formattedSec
      ? tx(`思考 ${formattedSec} · ${toolList.length} 步调研`, `Thought ${formattedSec} · ${toolList.length} steps`)
      : tx(`思考过程 · ${toolList.length} 步调研`, `Trace · ${toolList.length} steps`);
  } else if (toolList.length > 0) {
    summaryText = formattedSec
      ? tx(`只读调研 ${formattedSec} · ${toolList.length} 步`, `Inspected ${formattedSec} · ${toolList.length}`)
      : tx(`只读调研 · ${toolList.length} 步`, `Read-only · ${toolList.length} steps`);
  } else {
    summaryText = formattedSec
      ? tx(`已思考 ${formattedSec}`, `Thought ${formattedSec}`)
      : tx('思考过程', 'Thinking trace');
  }

  return (
    <div
      data-testid="advisor-thinking-trace"
      className={`rounded-xl border ${
        isStreaming
          ? 'border-[#BFDBFE] bg-[#F5F9FF]'
          : 'border-[#E2E8F0] bg-[#F8FAFC]'
      } overflow-hidden`}
    >
      <Button
        variant="ghost"
        size="xs"
        aria-expanded={expanded}
        aria-controls={expanded ? traceId : undefined}
        onClick={() => {
          userToggledRef.current = true;
          setExpanded((v) => !v);
        }}
        className="w-full justify-between rounded-none px-3 text-left"
      >
        <span className="inline-flex items-center gap-1.5 min-w-0">
          {toolList.length > 0 && !cleanReasoning ? (
            <Eye className="h-3.5 w-3.5 shrink-0 text-[#2563EB]" />
          ) : (
            <Brain
              className={`h-3.5 w-3.5 shrink-0 ${
                isStreaming ? 'text-[#2563EB]' : 'text-[#64748B]'
              }`}
            />
          )}
          <span className="truncate font-semibold text-[#1E293B]">{summaryText}</span>
        </span>
        <span className="inline-flex items-center gap-1 shrink-0 text-[11px] text-[#64748B]">
          {expanded ? (
            <ChevronDown className="h-3.5 w-3.5" />
          ) : (
            <ChevronRight className="h-3.5 w-3.5" />
          )}
        </span>
      </Button>

      {expanded && (
        <div
          id={traceId}
          className={`border-t border-[#E2E8F0] px-3 py-2 space-y-2 ${
            compact ? 'max-h-[180px]' : 'max-h-[240px]'
          } overflow-y-auto`}
        >
          {toolList.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {toolList.map((step, idx) => (
                <span
                  key={`tool-${idx}`}
                  title={step}
                  className="inline-flex items-center gap-1 rounded-md border border-[#DCE4F0] bg-white px-2 py-0.5 font-mono text-[11px] text-[#334155] max-w-full"
                >
                  <Terminal className="h-3 w-3 shrink-0 text-[#0891B2]" />
                  <span className="truncate">{truncateLabel(step, 56)}</span>
                </span>
              ))}
            </div>
          )}

          {cleanReasoning ? (
            <pre className="m-0 whitespace-pre-wrap break-words font-mono text-[11.5px] leading-relaxed text-[#475569]">
              {cleanReasoning}
            </pre>
          ) : isStreaming && toolList.length === 0 ? (
            <div className="text-[11.5px] text-[#64748B]">
              {mode === 'cli'
                ? tx('正在只读沙箱中检查项目状态与上下文…', 'Inspecting project state in read-only sandbox...')
                : tx('正在分析本地上下文并组织推理链…', 'Analyzing local context and reasoning...')}
            </div>
          ) : null}
        </div>
      )}
    </div>
  );
}
