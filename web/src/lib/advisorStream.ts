import { advisorApi } from '../api/advisor';
import type { AdvisorContextBundleDto } from '../types/api';

function splitCompactMarkdownLines(raw: string, maxChars = 240): string[] {
  const out: string[] = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) {
      out.push('');
      continue;
    }
    if (trimmed.length <= maxChars || trimmed.startsWith('#') || trimmed.startsWith('|')) {
      out.push(trimmed);
      continue;
    }
    const isBullet = /^[-*•]\s+/.test(trimmed);
    const body = isBullet ? trimmed.replace(/^[-*•]\s+/, '') : trimmed;
    let cursor = 0;
    while (cursor < body.length) {
      const slice = body.slice(cursor, cursor + maxChars).trim();
      if (slice) out.push(`- ${slice}`);
      cursor += maxChars;
    }
  }
  return out;
}

export interface DeterministicBriefOptions {
  ctx: AdvisorContextBundleDto | null;
  prompt: string;
  tx: (zh: string, en: string) => string;
  priorityActions?: string[];
  compact?: boolean;
}

export function buildDeterministicLocalBrief({
  ctx,
  prompt,
  tx,
  priorityActions = [],
  compact = false,
}: DeterministicBriefOptions): string {
  const lines: string[] = [];
  lines.push(
    `### ${
      compact
        ? tx('本地确定性答复', 'Local Deterministic Brief')
        : tx('本地确定性只读简报', 'Local Deterministic Brief')
    }`,
  );
  if (prompt.trim()) {
    lines.push(
      compact
        ? `> ${prompt.trim().slice(0, 120)}`
        : `> ${tx('聚焦问题', 'Focus')}: ${prompt.trim().slice(0, 140)}`,
    );
  }

  if (priorityActions.length > 0) {
    lines.push('');
    lines.push(`#### ${tx('优先行动', 'Priority Actions')}`);
    for (const step of priorityActions.slice(0, 4)) {
      lines.push(`- ${step.slice(0, 200)}`);
    }
  }

  const capsules = ctx?.evidence_capsules ?? [];
  if (capsules.length > 0) {
    lines.push('');
    lines.push(
      `#### ${
        compact ? tx('本地证据', 'Local Evidence') : tx('关键证据快照', 'Evidence Snapshot')
      }`,
    );
    for (const c of capsules.slice(0, compact ? 6 : 8)) {
      const detail = c.detail ? (compact ? `: ${c.detail.slice(0, 160)}` : ` — ${c.detail.slice(0, 180)}`) : '';
      lines.push(`- **${c.label}**${detail}`);
    }
  }

  const rawMd = (ctx?.context_markdown ?? '').trim();
  if (rawMd) {
    lines.push('');
    lines.push(
      `#### ${
        compact ? tx('上下文摘录', 'Context Digest') : tx('本地态势摘录', 'Local Telemetry Digest')
      }`,
    );
    if (compact) {
      for (const line of rawMd.split(/\r?\n/).slice(0, 24)) {
        const clean = line.trim();
        if (!clean) continue;
        lines.push(clean.length <= 220 ? clean : `- ${clean.slice(0, 219)}…`);
      }
    } else {
      lines.push(...splitCompactMarkdownLines(rawMd, 230).slice(0, 46));
    }
  } else if (capsules.length === 0 && !compact) {
    lines.push('');
    lines.push(
      `- ${tx('当前工作区尚无足够本地会话与项目遥测记录，可先同步项目后重试。', 'No local session or project telemetry yet; sync projects and retry.')}`,
    );
  }

  return lines.join('\n').trim();
}

export interface StartAdvisorStreamParams {
  backendId: string;
  modelId: string;
  ctx: AdvisorContextBundleDto | null;
  messages: Array<{ role: 'user' | 'assistant' | 'system'; content: string }>;
  maxTokens: number;
  reasoningEffort: string;
  cwd: string | null;
  scopePaths: string[];
  onAnswerUpdate: (accumulated: string) => void;
  onThinkingUpdate: (accumulated: string) => void;
  onToolsUpdate: (tools: string[]) => void;
  onDone: (result: { answer: string; reasoning: string; tools: string[] }) => void | Promise<void>;
  onError: (result: { message: string; answer: string }) => void | Promise<void>;
}

export async function startAdvisorStream(params: StartAdvisorStreamParams): Promise<{
  streamId: string;
  dispose: () => void;
}> {
  let answerBuf = '';
  let reasoningBuf = '';
  const toolsBuf: string[] = [];
  let session: { streamId: string; dispose: () => void } | null = null;
  let disposedEarly = false;

  const disposeSession = () => {
    if (session) {
      session.dispose();
    } else {
      disposedEarly = true;
    }
  };

  session = await advisorApi.streamChat(
    {
      backendId: params.backendId,
      modelId: params.modelId,
      systemPrompt: `${params.ctx?.system_prompt ?? ''}\n\n${params.ctx?.context_markdown ?? ''}`,
      messages: params.messages,
      maxTokens: params.maxTokens,
      reasoningEffort: params.reasoningEffort || 'auto',
      cwd: params.cwd,
      scopePaths: params.scopePaths,
    },
    (ev) => {
      if (ev.kind === 'delta') {
        answerBuf += ev.text;
        params.onAnswerUpdate(answerBuf);
      } else if (ev.kind === 'reasoning') {
        reasoningBuf += ev.text;
        params.onThinkingUpdate(reasoningBuf);
      } else if (ev.kind === 'tool') {
        const stepText = (ev.text || '').trim();
        if (stepText && toolsBuf[toolsBuf.length - 1] !== stepText) {
          toolsBuf.push(stepText);
          params.onToolsUpdate([...toolsBuf]);
        }
      } else if (ev.kind === 'done') {
        disposeSession();
        void params.onDone({
          answer: answerBuf,
          reasoning: reasoningBuf,
          tools: [...toolsBuf],
        });
      } else if (ev.kind === 'error') {
        disposeSession();
        void params.onError({
          message: ev.text || '',
          answer: answerBuf,
        });
      }
    },
  );

  if (disposedEarly) {
    session.dispose();
  }

  return session;
}
