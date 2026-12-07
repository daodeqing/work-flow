import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Edit3,
  Folder,
  Plus,
  RefreshCw,
  RotateCcw,
} from '../../assets/work-flow-action-icons';
import { hubApi } from '../../api/client';
import { Button } from '../ui/Button';
import { useI18n } from '../../i18n';
import type {
  ClientDiagnosticAdapterDto,
  ClientDiagnosticWarningDto,
  ClientDiagnosticsOverviewDto,
} from '../../types/api';

const CustomClientPathModal = lazy(() =>
  import('../../views/advisor/workflows/CustomClientPathModal').then((m) => ({
    default: m.CustomClientPathModal,
  })),
);

export function ClientDiagnosticsCard() {
  const { tx } = useI18n();
  const [diag, setDiag] = useState<ClientDiagnosticsOverviewDto | null>(null);
  const [loading, setLoading] = useState(true);
  const [rescanning, setRescanning] = useState(false);
  const [showDismissed, setShowDismissed] = useState(false);
  const [showUndetected, setShowUndetected] = useState(false);

  const [modalOpen, setModalOpen] = useState(false);
  const [targetBuiltinId, setTargetBuiltinId] = useState<string | null>(null);
  const [targetBuiltinName, setTargetBuiltinName] = useState<string | null>(null);

  const loadDiagnostics = useCallback(async () => {
    try {
      const data = await hubApi.getClientDiagnostics();
      setDiag(data);
    } catch {
      // non-blocking
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadDiagnostics();
  }, [loadDiagnostics]);

  const handleRescan = async () => {
    setRescanning(true);
    try {
      await hubApi.triggerAutoSync();
      await loadDiagnostics();
      toast.success(tx('已完成全端会话与路径扫描', 'Completed full client scan'));
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('重新扫描失败', 'Rescan failed'));
    } finally {
      setRescanning(false);
    }
  };

  const handleDismiss = async (w: ClientDiagnosticWarningDto) => {
    try {
      const next = await hubApi.dismissClientDiagnostic(w.clientId, w.code);
      setDiag(next);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('操作失败', 'Dismiss failed'));
    }
  };

  const handleRestore = async (w: ClientDiagnosticWarningDto) => {
    try {
      const next = await hubApi.restoreClientDiagnostic(w.clientId, w.code);
      setDiag(next);
    } catch (err) {
      toast.error(err instanceof Error ? err.message : tx('操作失败', 'Restore failed'));
    }
  };

  const openPathModalFor = (clientId: string | null, name: string | null) => {
    setTargetBuiltinId(clientId);
    setTargetBuiltinName(name);
    setModalOpen(true);
  };

  const activeWarnings = useMemo(
    () => (diag?.warnings ?? []).filter((w) => !w.dismissed),
    [diag],
  );
  const dismissedWarnings = useMemo(
    () => (diag?.warnings ?? []).filter((w) => w.dismissed),
    [diag],
  );
  const visibleClients = useMemo(
    () =>
      (diag?.clients ?? []).filter(
        (c) => c.detected || c.isPrimary || c.isCustom || c.scannedSessions > 0,
      ),
    [diag],
  );
  const undetectedClients = useMemo(
    () =>
      (diag?.clients ?? []).filter(
        (c) => !(c.detected || c.isPrimary || c.isCustom || c.scannedSessions > 0),
      ),
    [diag],
  );

  const severityCls = (severity: string) => {
    if (severity === 'error') {
      return 'border-[#FECDD3] bg-[#FFF1F2] text-[#9F1239]';
    }
    if (severity === 'warn') {
      return 'border-[#FCD34D] bg-[#FFFBEB] text-[#92400E]';
    }
    return 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]';
  };

  return (
    <section
      data-testid="settings-client-diagnostics-card"
      className="stagger-card surface-card space-y-4 rounded-2xl p-4 sm:p-6"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <Folder className="h-4.5 w-4.5 text-[#2563EB]" />
          <h2 className="text-[15.5px] font-semibold text-[#0F172A]">
            {tx('AI 客户端发现与漏扫诊断', 'AI Client Discovery & Scan Diagnostics')}
          </h2>
          {diag && diag.activeWarningCount > 0 ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-[#FCD34D] bg-[#FFFBEB] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#92400E]">
              <AlertTriangle className="h-3.5 w-3.5" />
              <span>
                {tx(`${diag.activeWarningCount} 条待检查`, `${diag.activeWarningCount} warnings`)}
              </span>
            </span>
          ) : (
            !loading && (
              <span className="inline-flex items-center gap-1 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#047857]">
                <CheckCircle2 className="h-3.5 w-3.5" />
                <span>{tx('全端扫描正常', 'All Healthy')}</span>
              </span>
            )
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="xs"
            variant="secondary"
            leadingIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => openPathModalFor(null, null)}
            data-testid="diagnostics-add-custom-client-btn"
          >
            {tx('添加自定义端 / 路径', 'Add Custom / Path')}
          </Button>
          <Button
            size="xs"
            variant="secondary"
            loading={rescanning}
            leadingIcon={<RefreshCw className="h-3.5 w-3.5" />}
            onClick={() => void handleRescan()}
            data-testid="diagnostics-rescan-btn"
          >
            {tx('立即全端扫描', 'Rescan All')}
          </Button>
        </div>
      </div>

      {/* Active Diagnostic Warnings */}
      {activeWarnings.length > 0 && (
        <div className="space-y-2" data-testid="client-diagnostics-warnings">
          {activeWarnings.map((w) => (
            <div
              key={`${w.clientId}:${w.code}`}
              className={`rounded-xl border px-3.5 py-2.5 space-y-1.5 text-[12px] ${severityCls(w.severity)}`}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 font-semibold">
                  <AlertTriangle className="h-4 w-4 shrink-0" />
                  <span>{w.title}</span>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <button
                    type="button"
                    onClick={() => openPathModalFor(w.clientId, w.clientName)}
                    className="cursor-pointer rounded-md border border-current/25 bg-white/80 px-2 py-0.5 text-[11px] font-medium hover:bg-white"
                  >
                    {tx('配置自定义路径', 'Configure Path')}
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleDismiss(w)}
                    className="cursor-pointer rounded-md px-1.5 py-0.5 text-[11px] opacity-80 hover:opacity-100 underline"
                  >
                    {tx('忽略', 'Dismiss')}
                  </button>
                </div>
              </div>
              <p className="text-[11.5px] opacity-90">{w.detail}</p>
              {w.inspectedPaths.length > 0 && (
                <div className="flex flex-wrap gap-1 pt-0.5">
                  {w.inspectedPaths.slice(0, 4).map((p) => (
                    <span
                      key={p}
                      className="rounded bg-white/70 px-1.5 py-0.5 font-mono text-[10px]"
                    >
                      {p}
                    </span>
                  ))}
                </div>
              )}
            </div>
          ))}
        </div>
      )}

      {/* Client Adapters Matrix */}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2.5">
        {visibleClients.map((c: ClientDiagnosticAdapterDto) => (
          <div
            key={c.clientId}
            data-testid={`diag-client-card-${c.clientId}`}
            className="rounded-xl border border-[#E2E8F0] bg-[#FAFBFD] p-3 space-y-1.5 min-w-0"
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 min-w-0">
                <span
                  className="h-2.5 w-2.5 rounded-full shrink-0"
                  style={{
                    backgroundColor: c.detected ? c.colorHint || '#10B981' : '#CBD5E1',
                  }}
                />
                <span className="truncate text-[13px] font-semibold text-[#0F172A]">
                  {c.name}
                </span>
                {(c.isCustom || c.hasOverride) && (
                  <span className="rounded bg-[#F5F3FF] px-1.5 py-0 text-[10px] font-medium text-[#6D28D9]">
                    {c.hasOverride ? tx('已覆写', 'Override') : tx('自定义', 'Custom')}
                  </span>
                )}
              </div>
              <button
                type="button"
                onClick={() => openPathModalFor(c.clientId, c.name)}
                title={tx('修改路径 / 覆写', 'Configure path')}
                className="cursor-pointer rounded p-1 text-[#64748B] hover:bg-white hover:text-[#2563EB]"
              >
                <Edit3 className="h-3.5 w-3.5" />
              </button>
            </div>

            <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-[#475569] tabular-nums">
              <span>
                {tx(
                  c.detected ? '已检测到' : '未检测到',
                  c.detected ? 'Detected' : 'Not detected',
                )}
              </span>
              {c.supportsLocalSessions && (
                <span>· {tx(`会话 ${c.scannedSessions}`, `${c.scannedSessions} sessions`)}</span>
              )}
            </div>

            {(c.sessionsDir || c.skillsDir || c.ruleFilePath) && (
              <div
                className="truncate font-mono text-[10px] text-[#64748B]"
                title={c.sessionsDir || c.skillsDir || c.ruleFilePath || undefined}
              >
                {c.sessionsDir || c.skillsDir || c.ruleFilePath}
              </div>
            )}
          </div>
        ))}
      </div>

      {/* Collapsible Undetected Catalog & Dismissed Warnings */}
      <div className="flex flex-wrap items-center gap-4 border-t border-[#EEF2F7] pt-2.5 text-[11.5px] text-[#64748B]">
        {undetectedClients.length > 0 && (
          <button
            type="button"
            onClick={() => setShowUndetected((v) => !v)}
            className="inline-flex cursor-pointer items-center gap-1 hover:text-[#0F172A]"
          >
            {showUndetected ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
            <span>
              {tx(
                `其余内置客户端 (${undetectedClients.length} 未安装)`,
                `Other built-ins (${undetectedClients.length} not detected)`,
              )}
            </span>
          </button>
        )}

        {dismissedWarnings.length > 0 && (
          <button
            type="button"
            onClick={() => setShowDismissed((v) => !v)}
            className="inline-flex cursor-pointer items-center gap-1 hover:text-[#0F172A]"
          >
            {showDismissed ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
            <span>
              {tx(
                `已忽略的提醒 (${dismissedWarnings.length})`,
                `Dismissed warnings (${dismissedWarnings.length})`,
              )}
            </span>
          </button>
        )}
      </div>

      {showUndetected && undetectedClients.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {undetectedClients.map((c) => (
            <button
              key={c.clientId}
              type="button"
              onClick={() => openPathModalFor(c.clientId, c.name)}
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-2.5 py-1 text-[11px] text-[#475569] hover:border-[#2563EB] hover:text-[#2563EB]"
            >
              <span>{c.name}</span>
              <span className="text-[10px] opacity-75">+ {tx('指定路径', 'Set path')}</span>
            </button>
          ))}
        </div>
      )}

      {showDismissed && dismissedWarnings.length > 0 && (
        <div className="space-y-1.5">
          {dismissedWarnings.map((w) => (
            <div
              key={`${w.clientId}:${w.code}`}
              className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[#E2E8F0] bg-[#FAFBFD] px-3 py-2 text-[11.5px] text-[#475569]"
            >
              <span>{w.title}</span>
              <button
                type="button"
                onClick={() => void handleRestore(w)}
                className="inline-flex cursor-pointer items-center gap-1 text-[#2563EB] hover:underline"
              >
                <RotateCcw className="h-3 w-3" />
                <span>{tx('恢复提醒', 'Restore')}</span>
              </button>
            </div>
          ))}
        </div>
      )}

      {modalOpen && (
        <Suspense fallback={null}>
          <CustomClientPathModal
            open={modalOpen}
            overrideBuiltinId={targetBuiltinId}
            overrideBuiltinName={targetBuiltinName}
            onClose={() => setModalOpen(false)}
            onSaved={() => {
              void loadDiagnostics();
            }}
          />
        </Suspense>
      )}
    </section>
  );
}
