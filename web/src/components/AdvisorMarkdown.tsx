import {
  Children,
  isValidElement,
  useMemo,
  useState,
  type ComponentPropsWithoutRef,
  type ReactNode,
} from 'react';
import { Check, Copy } from 'lucide-react';
import Markdown, { type Components } from 'react-markdown';
import { openExternalUrl } from '../api/client';
import { useI18n } from '../i18n';

type CellAlign = 'left' | 'center' | 'right';

interface ParsedTableBlock {
  kind: 'table';
  headers: string[];
  alignments: CellAlign[];
  rows: string[][];
}

interface MarkdownTextBlock {
  kind: 'markdown';
  content: string;
}

type SegmentBlock = ParsedTableBlock | MarkdownTextBlock;

const TABLE_SEP_RE = /^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$/;
const SINGLE_COL_SEP_RE = /^\s*\|\s*:?-{3,}:?\s*\|\s*$/;

function splitPipeRow(line: string): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith('|')) trimmed = trimmed.slice(1);
  if (trimmed.endsWith('|') && !trimmed.endsWith('\\|')) trimmed = trimmed.slice(0, -1);

  const cells: string[] = [];
  let cur = '';
  let inCode = false;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === '\\' && i + 1 < trimmed.length && trimmed[i + 1] === '|') {
      cur += '|';
      i += 1;
      continue;
    }
    if (ch === '`') {
      inCode = !inCode;
      cur += ch;
      continue;
    }
    if (ch === '|' && !inCode) {
      cells.push(cur.trim());
      cur = '';
      continue;
    }
    cur += ch;
  }
  cells.push(cur.trim());
  return cells;
}

function parseAlignments(sepLine: string): CellAlign[] {
  return splitPipeRow(sepLine).map((cell) => {
    const clean = cell.trim();
    const left = clean.startsWith(':');
    const right = clean.endsWith(':');
    if (left && right) return 'center';
    if (right) return 'right';
    return 'left';
  });
}

function isSeparatorLine(line: string): boolean {
  return TABLE_SEP_RE.test(line) || SINGLE_COL_SEP_RE.test(line);
}

function isTableRowCandidate(line: string): boolean {
  const t = line.trim();
  if (!t || !t.includes('|')) return false;
  if (/^(#{1,6}\s|>\s|```|~~~)/.test(t)) return false;
  return true;
}

function segmentMarkdownWithTables(raw: string): SegmentBlock[] {
  const lines = raw.split(/\r?\n/);
  const blocks: SegmentBlock[] = [];
  let mdBuf: string[] = [];
  let activeFence: string | null = null;

  const flushMd = () => {
    if (mdBuf.length > 0) {
      blocks.push({ kind: 'markdown', content: mdBuf.join('\n') });
      mdBuf = [];
    }
  };

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fenceMatch = line.trim().match(/^(`{3,}|~{3,})/);
    if (fenceMatch) {
      const marker = fenceMatch[1][0];
      if (!activeFence) {
        activeFence = marker;
      } else if (activeFence === marker) {
        activeFence = null;
      }
      mdBuf.push(line);
      i += 1;
      continue;
    }

    if (
      !activeFence &&
      i + 1 < lines.length &&
      isTableRowCandidate(line) &&
      isSeparatorLine(lines[i + 1])
    ) {
      const headers = splitPipeRow(line);
      const alignments = parseAlignments(lines[i + 1]);
      if (headers.length >= 1 && alignments.length >= 1) {
        flushMd();
        const colCount = Math.max(headers.length, alignments.length);
        const normHeaders = Array.from({ length: colCount }, (_, idx) => headers[idx] ?? '');
        const normAligns: CellAlign[] = Array.from(
          { length: colCount },
          (_, idx) => alignments[idx] ?? 'left',
        );
        const rows: string[][] = [];
        i += 2;
        while (i < lines.length && isTableRowCandidate(lines[i]) && !isSeparatorLine(lines[i])) {
          const parsed = splitPipeRow(lines[i]);
          rows.push(Array.from({ length: colCount }, (_, idx) => parsed[idx] ?? ''));
          i += 1;
        }
        blocks.push({
          kind: 'table',
          headers: normHeaders,
          alignments: normAligns,
          rows,
        });
        continue;
      }
    }

    mdBuf.push(line);
    i += 1;
  }

  flushMd();
  return blocks;
}

function extractPlainText(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(extractPlainText).join('');
  if (isValidElement<{ children?: ReactNode }>(node)) {
    return extractPlainText(node.props.children);
  }
  return '';
}

function stripLeadingTaskPrefix(
  nodes: ReactNode,
): { checked: boolean; cleaned: ReactNode } | null {
  const arr = Children.toArray(nodes);
  if (arr.length === 0) return null;

  const first = arr[0];
  if (typeof first === 'string') {
    const match = first.match(/^\[([ xX])\]\s+([\s\S]*)$/);
    if (match) {
      const checked = match[1].toLowerCase() === 'x';
      const rest = match[2];
      return {
        checked,
        cleaned: [rest, ...arr.slice(1)],
      };
    }
  } else if (isValidElement<{ children?: ReactNode }>(first) && first.type === 'p') {
    const inner = stripLeadingTaskPrefix(first.props.children);
    if (inner) {
      return {
        checked: inner.checked,
        cleaned: [
          <span key="task-p" className="inline">
            {inner.cleaned}
          </span>,
          ...arr.slice(1),
        ],
      };
    }
  }
  return null;
}

function CodeBlockFrame({
  language,
  codeText,
  onCopied,
}: {
  language: string;
  codeText: string;
  onCopied?: (msg: string) => void;
}) {
  const { tx } = useI18n();
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(codeText).then(() => {
      setCopied(true);
      onCopied?.(tx('已复制代码', 'Code copied'));
      window.setTimeout(() => setCopied(false), 1600);
    });
  };

  return (
    <div className="my-2 overflow-hidden rounded-xl border border-[#1E293B] bg-[#0F172A] text-[#E2E8F0]">
      <div className="flex items-center justify-between gap-2 border-b border-[#1E293B] bg-[#162033] px-3 py-1.5 text-[11px]">
        <span className="font-mono font-medium uppercase tracking-wide text-[#94A3B8]">
          {language || 'text'}
        </span>
        <button
          type="button"
          onClick={handleCopy}
          className="tactile-press inline-flex items-center gap-1 rounded-md border border-[#334155] bg-[#1E293B] px-2 py-0.5 text-[11px] font-medium text-[#E2E8F0] hover:border-[#60A5FA] hover:text-white"
        >
          {copied ? (
            <Check className="h-3 w-3 text-[#34D399]" />
          ) : (
            <Copy className="h-3 w-3 text-[#94A3B8]" />
          )}
          <span>{copied ? tx('已复制', 'Copied') : tx('复制', 'Copy')}</span>
        </button>
      </div>
      <pre className="overflow-x-auto px-3 py-2.5 text-[12px] leading-relaxed font-mono text-[#E2E8F0] m-0">
        <code>{codeText}</code>
      </pre>
    </div>
  );
}

export interface AdvisorMarkdownProps {
  content: string;
  compact?: boolean;
  onCopied?: (msg: string) => void;
}

export function AdvisorMarkdown({ content, compact = false, onCopied }: AdvisorMarkdownProps) {
  const blocks = useMemo(() => segmentMarkdownWithTables(content || ''), [content]);

  const inlineCellComponents: Components = useMemo(
    () => ({
      p: ({ children }) => <>{children}</>,
      code: ({ children }) => (
        <code className="rounded border border-[#E2E8F0] bg-[#F1F5F9] px-1 py-0.5 font-mono text-[11px] text-[#0F172A]">
          {children}
        </code>
      ),
      a: ({ href, children }) => (
        <a
          href={href}
          target="_blank"
          rel="noreferrer"
          onClick={(e) => {
            if (href && /^https?:\/\//i.test(href)) {
              e.preventDefault();
              void openExternalUrl(href);
            }
          }}
          className="text-[#2563EB] underline decoration-[#93C5FD] underline-offset-2 hover:text-[#1D4ED8]"
        >
          {children}
        </a>
      ),
    }),
    [],
  );

  const components: Components = useMemo(
    () => ({
      h1: ({ children }) => (
        <h3 className="mt-3 mb-1.5 text-[15px] font-bold tracking-[-0.015em] text-[#0F172A] first:mt-0">
          {children}
        </h3>
      ),
      h2: ({ children }) => (
        <h3 className="mt-3 mb-1.5 text-[14px] font-bold tracking-[-0.01em] text-[#0F172A] first:mt-0">
          {children}
        </h3>
      ),
      h3: ({ children }) => (
        <h4 className="mt-2.5 mb-1 text-[13px] font-semibold text-[#0F172A] first:mt-0">
          {children}
        </h4>
      ),
      h4: ({ children }) => (
        <h5 className="mt-2 mb-1 text-[12.5px] font-semibold text-[#1E293B] first:mt-0">
          {children}
        </h5>
      ),
      p: ({ children }) => (
        <p className={`${compact ? 'my-1.5 text-[12.5px]' : 'my-2 text-[13px]'} leading-relaxed text-[#0F172A] first:mt-0 last:mb-0 break-words`}>
          {children}
        </p>
      ),
      ul: ({ children }) => (
        <ul className="my-1.5 list-disc pl-5 space-y-1 text-[#1E293B] marker:text-[#64748B]">
          {children}
        </ul>
      ),
      ol: ({ children }) => (
        <ol className="my-1.5 list-decimal pl-5 space-y-1 text-[#1E293B] marker:text-[#64748B] marker:font-medium">
          {children}
        </ol>
      ),
      li: ({ children }) => {
        const task = stripLeadingTaskPrefix(children);
        if (task) {
          return (
            <li className="list-none -ml-5 flex items-start gap-2 leading-relaxed">
              <span
                aria-hidden="true"
                className={`mt-1 inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border ${
                  task.checked
                    ? 'border-[#059669] bg-[#059669] text-white'
                    : 'border-[#CBD5E1] bg-white'
                }`}
              >
                {task.checked && <Check className="h-2.5 w-2.5 stroke-[3]" />}
              </span>
              <span className={task.checked ? 'text-[#64748B] line-through' : 'text-[#0F172A]'}>
                {task.cleaned}
              </span>
            </li>
          );
        }
        return <li className="leading-relaxed break-words">{children}</li>;
      },
      blockquote: ({ children }) => (
        <blockquote className="my-2 rounded-r-lg border-l-[3px] border-[#3B82F6] bg-[#F8FAFC] px-3 py-1.5 text-[#334155]">
          {children}
        </blockquote>
      ),
      hr: () => <hr className="my-3 border-[#E2E8F0]" />,
      strong: ({ children }) => (
        <strong className="font-semibold text-[#0F172A]">{children}</strong>
      ),
      a: ({ href, children }) => (
        <a
          href={href}
          target="_blank"
          rel="noreferrer"
          onClick={(e) => {
            if (href && /^https?:\/\//i.test(href)) {
              e.preventDefault();
              void openExternalUrl(href);
            }
          }}
          className="text-[#2563EB] underline decoration-[#93C5FD] underline-offset-2 hover:text-[#1D4ED8] break-all"
        >
          {children}
        </a>
      ),
      pre: ({ children }) => {
        const child = Children.toArray(children)[0];
        if (isValidElement<ComponentPropsWithoutRef<'code'>>(child)) {
          const cls = typeof child.props.className === 'string' ? child.props.className : '';
          const langMatch = cls.match(/language-([A-Za-z0-9_+#.-]+)/);
          const lang = langMatch?.[1] ?? 'text';
          const rawCode = extractPlainText(child.props.children).replace(/\n$/, '');
          return <CodeBlockFrame language={lang} codeText={rawCode} onCopied={onCopied} />;
        }
        const rawCode = extractPlainText(children).replace(/\n$/, '');
        return <CodeBlockFrame language="text" codeText={rawCode} onCopied={onCopied} />;
      },
      code: ({ className, children }) => {
        const isBlock = typeof className === 'string' && /language-/.test(className);
        if (isBlock) {
          return <code className={className}>{children}</code>;
        }
        return (
          <code className="rounded border border-[#E2E8F0] bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[11.5px] text-[#0F172A] break-words">
            {children}
          </code>
        );
      },
    }),
    [compact, onCopied],
  );

  const alignClass = (align: CellAlign) =>
    align === 'center' ? 'text-center' : align === 'right' ? 'text-right' : 'text-left';

  return (
    <div className={`min-w-0 max-w-none ${compact ? 'text-[12.5px]' : 'text-[13px]'} leading-relaxed text-[#0F172A]`}>
      {blocks.map((block, idx) => {
        if (block.kind === 'table') {
          return (
            <div
              key={`tbl-${idx}`}
              className="my-2.5 overflow-x-auto rounded-xl border border-[#DCE4F0] bg-white"
            >
              <table className="w-full border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-[#DCE4F0] bg-[#F8FAFC]">
                    {block.headers.map((header, hIdx) => (
                      <th
                        key={`h-${hIdx}`}
                        className={`px-3 py-2 font-semibold text-[#0F172A] whitespace-nowrap ${alignClass(
                          block.alignments[hIdx] ?? 'left',
                        )}`}
                      >
                        <Markdown components={inlineCellComponents}>{header}</Markdown>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-[#EEF2F7]">
                  {block.rows.map((row, rIdx) => (
                    <tr key={`r-${rIdx}`} className="hover:bg-[#F8FAFC]">
                      {row.map((cell, cIdx) => (
                        <td
                          key={`c-${cIdx}`}
                          className={`px-3 py-1.5 text-[#334155] align-top ${alignClass(
                            block.alignments[cIdx] ?? 'left',
                          )}`}
                        >
                          <Markdown components={inlineCellComponents}>{cell}</Markdown>
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          );
        }

        if (!block.content.trim()) return null;
        return (
          <Markdown key={`md-${idx}`} components={components}>
            {block.content}
          </Markdown>
        );
      })}
    </div>
  );
}
