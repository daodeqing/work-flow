import { useMemo, useState, type FormEvent } from 'react';
import { createPortal } from 'react-dom';
import { ArrowRightLeft, Check, Plus, ShieldCheck, X } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { hubApi } from '../api/client';
import { useI18n } from '../i18n';
import type { ClientInstructionDto, PrimaryClient } from '../types/api';
import { PRIMARY_CLIENT_IDS } from '../utils/projects';
import { CLIENT_BRAND_THEMES } from './StatusBadge';
import { Button } from './ui/Button';
import { useModalLayer } from './ui/modalStack';
import { FAST_EXIT_TRANSITION, SPRING_MODAL_ENTER } from './ui/motion';

export interface InstructionSyncModalProps {
  open: boolean;
  clients: ClientInstructionDto[];
  initialSource?: PrimaryClient;
  customDraftContent?: string;
  dark?: boolean;
  onClose: () => void;
  onSynced: () => Promise<void> | void;
  onNotice: (msg: string) => void;
}

export function InstructionSyncModal({
  open,
  clients,
  initialSource = 'codex',
  customDraftContent,
  dark = false,
  onClose,
  onSynced,
  onNotice,
}: InstructionSyncModalProps) {
  return createPortal(
    <AnimatePresence>
      {open && (
        <InstructionSyncDialog
          key="instruction-sync-dialog"
          clients={clients}
          initialSource={initialSource}
          customDraftContent={customDraftContent}
          dark={dark}
          onClose={onClose}
          onSynced={onSynced}
          onNotice={onNotice}
        />
      )}
    </AnimatePresence>,
    document.body,
  );
}

function InstructionSyncDialog({
  clients,
  initialSource,
  customDraftContent,
  dark,
  onClose,
  onSynced,
  onNotice,
}: Omit<InstructionSyncModalProps, 'open'> & { dark: boolean }) {
  const { tx, clientLabel } = useI18n();

  const defaultSource = useMemo<PrimaryClient>(() => {
    if (initialSource) return initialSource;
    const nonEmpty = clients.find(
      (c) =>
        PRIMARY_CLIENT_IDS.includes(c.client as PrimaryClient) &&
        (c.user_content ?? '').trim().length > 0,
    );
    return (nonEmpty?.client as PrimaryClient) || 'codex';
  }, [clients, initialSource]);

  const [sourceClient, setSourceClient] = useState<PrimaryClient>(defaultSource);
  const [targets, setTargets] = useState<PrimaryClient[]>(() =>
    PRIMARY_CLIENT_IDS.filter((c) => c !== defaultSource),
  );
  const [strategy, setStrategy] = useState<
    'replace_user_section' | 'append' | 'overwrite_full'
  >('replace_user_section');
  const [submitting, setSubmitting] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useModalLayer('instruction-sync-modal', onClose);

  const sourceDto = useMemo(
    () => clients.find((c) => c.client === sourceClient) ?? null,
    [clients, sourceClient],
  );

  const previewText = useMemo(() => {
    if (sourceClient === initialSource && customDraftContent !== undefined) {
      return customDraftContent;
    }
    return sourceDto?.user_content ?? '';
  }, [customDraftContent, initialSource, sourceClient, sourceDto]);

  const handleSelectSource = (next: PrimaryClient) => {
    setSourceClient(next);
    setTargets((prev) => {
      const cleaned = prev.filter((c) => c !== next);
      return cleaned.length > 0
        ? cleaned
        : PRIMARY_CLIENT_IDS.filter((c) => c !== next);
    });
  };

  const toggleTarget = (client: PrimaryClient) => {
    if (client === sourceClient) return;
    setTargets((prev) =>
      prev.includes(client) ? prev.filter((c) => c !== client) : [...prev, client],
    );
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (targets.length === 0) {
      setErrorMsg(tx('请至少选择一个目标客户端', 'Select at least one target client'));
      return;
    }
    if (!previewText.trim()) {
      setErrorMsg(
        tx('源客户端当前没有可同步的指令内容', 'Source client instruction content is empty'),
      );
      return;
    }

    setSubmitting(true);
    setErrorMsg(null);
    try {
      await hubApi.syncInstructions({
        source_client: sourceClient,
        content: previewText,
        target_clients: targets,
        strategy,
      });
      onNotice(
        tx(
          `已将 ${clientLabel(sourceClient)} 个人指令同步至 ${targets.map((c) => clientLabel(c)).join(' / ')}`,
          `Synced ${clientLabel(sourceClient)} instructions to ${targets.length} client(s)`,
        ),
      );
      await onSynced();
      onClose();
    } catch (err) {
      setErrorMsg(
        err instanceof Error ? err.message : tx('同步个人指令失败', 'Failed to sync instructions'),
      );
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1, transition: { duration: 0.14 } }}
      exit={{ opacity: 0, transition: FAST_EXIT_TRANSITION }}
      className={`fixed inset-0 z-[1050] flex items-center justify-center bg-[#0F172A]/45 px-3 py-4 sm:px-6 ${dark ? 'wf-embedded-dark' : ''}`}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <motion.div
        data-testid="instruction-sync-modal"
        role="dialog"
        aria-modal="true"
        aria-label={tx('同步个人指令', 'Sync Instructions')}
        initial={{ opacity: 0, scale: 0.96, y: 10 }}
        animate={{ opacity: 1, scale: 1, y: 0, transition: SPRING_MODAL_ENTER }}
        exit={{ opacity: 0, scale: 0.97, y: 4, transition: FAST_EXIT_TRANSITION }}
        className="relative flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-[#CBD5E1] bg-white shadow-[0_24px_64px_-16px_rgb(15_23_42/0.26)]"
      >
        <div className="flex items-center justify-between gap-2 border-b border-[#E3E8F0] bg-[#FAFBFD] px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-[#059669] text-white shadow-xs">
              <ArrowRightLeft className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-[16px] font-semibold text-[#0F172A]">
                {tx('同步个人指令', 'Sync Instructions')}
              </h2>
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label={tx('关闭', 'Close')}
            className="tactile-press rounded-lg p-1.5 text-[#526074] hover:bg-[#F1F4F9] hover:text-[#0F172A]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <form onSubmit={handleSubmit} className="flex-1 min-h-0 overflow-y-auto p-5 space-y-4">
          {/* Source Client Picker */}
          <div className="space-y-1.5">
            <div className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('1. 来源客户端', '1. Source')}
            </div>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {PRIMARY_CLIENT_IDS.map((c) => {
                const dto = clients.find((item) => item.client === c);
                const active = sourceClient === c;
                const brand = CLIENT_BRAND_THEMES[c];
                return (
                  <button
                    key={c}
                    type="button"
                    onClick={() => handleSelectSource(c)}
                    className={`tactile-press rounded-xl border p-2.5 text-left ${
                      active
                        ? 'border-[#2563EB] bg-[#EFF6FF] ring-1 ring-[#2563EB]/25'
                        : 'border-[#DCE4F0] bg-white hover:border-[#94A3B8]'
                    }`}
                  >
                    <div className="flex items-center gap-1.5">
                      <span className={`h-2 w-2 rounded-full ${brand.dotCls}`} />
                      <span className="text-[12.5px] font-bold text-[#0F172A] truncate">
                        {clientLabel(c)}
                      </span>
                    </div>
                    <div className="mt-1 text-[11px] text-[#64748B] tabular-nums">
                      {dto ? `${dto.char_count} ${tx('字符', 'chars')}` : '0'}
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Source Content Preview */}
          <div className="space-y-1">
            <div className="flex items-center justify-between gap-2 text-[12px] text-[#475569]">
              <span className="shrink-0 whitespace-nowrap font-semibold text-[#0F172A]">
                {tx('内容预览', 'Preview')}
              </span>
              <span
                title={sourceDto?.file_path || ''}
                className="min-w-0 truncate font-mono text-[11px] text-[#64748B]"
              >
                {sourceDto?.file_path || ''}
              </span>
            </div>
            <pre className="max-h-36 overflow-y-auto rounded-xl border border-[#DCE4F0] bg-[#F8FAFD] p-3 text-[12px] leading-relaxed text-[#0F172A] whitespace-pre-wrap break-words">
              {previewText.trim() || tx('暂无内容', '(Empty)')}
            </pre>
          </div>

          {/* Target Clients Multi-select */}
          <div className="space-y-1.5">
            <div className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('2. 目标客户端', '2. Targets')}
            </div>
            <div className="flex flex-wrap gap-2">
              {PRIMARY_CLIENT_IDS.filter((c) => c !== sourceClient).map((c) => {
                const checked = targets.includes(c);
                const brand = CLIENT_BRAND_THEMES[c];
                return (
                  <button
                    key={c}
                    type="button"
                    onClick={() => toggleTarget(c)}
                    className={`tactile-press inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-[12.5px] font-semibold ${
                      checked
                        ? brand.pillCls
                        : 'border-[#DCE4F0] bg-white text-[#94A3B8] hover:text-[#475569]'
                    }`}
                  >
                    {checked ? <Check className="h-3.5 w-3.5" /> : <Plus className="h-3.5 w-3.5" />}
                    <span>{clientLabel(c)}</span>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Sync Strategy */}
          <div className="space-y-1.5">
            <div className="text-[12.5px] font-semibold text-[#0F172A]">
              {tx('3. 写入方式', '3. Write Mode')}
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              {(
                [
                  {
                    id: 'replace_user_section',
                    zh: '替换用户段落',
                    en: 'Replace Section',
                  },
                  {
                    id: 'append',
                    zh: '追加末尾',
                    en: 'Append',
                  },
                  {
                    id: 'overwrite_full',
                    zh: '覆盖全文',
                    en: 'Overwrite',
                  },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setStrategy(opt.id)}
                  className={`tactile-press rounded-xl border px-3 py-2 text-left text-[12px] font-semibold ${
                    strategy === opt.id
                      ? 'border-[#2563EB] bg-[#EFF6FF] text-[#1D4ED8]'
                      : 'border-[#DCE4F0] bg-white text-[#475569]'
                  }`}
                >
                  {tx(opt.zh, opt.en)}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center gap-1.5 rounded-lg bg-[#ECFDF5]/80 border border-[#A7F3D0] px-3 py-2 text-[12px] text-[#047857]">
            <ShieldCheck className="h-4 w-4 shrink-0" />
            <span>
              {tx(
                '写入前自动备份原文件',
                'Auto-backup before writing',
              )}
            </span>
          </div>

          {errorMsg && (
            <div className="rounded-xl border border-[#FECDD3] bg-[#FFF1F2] px-3.5 py-2 text-[12.5px] text-[#BE123C]">
              {errorMsg}
            </div>
          )}

          <div className="flex items-center justify-end gap-2 border-t border-[#E6EDF7] pt-3">
            <Button variant="secondary" size="sm" onClick={onClose}>
              {tx('取消', 'Cancel')}
            </Button>
            <Button
              type="submit"
              data-testid="confirm-instruction-sync-btn"
              variant="primary"
              size="sm"
              loading={submitting}
              disabled={targets.length === 0 || !previewText.trim()}
            >
              {tx(`同步 (${targets.length})`, `Sync (${targets.length})`)}
            </Button>
          </div>
        </form>
      </motion.div>
    </motion.div>
  );
}
