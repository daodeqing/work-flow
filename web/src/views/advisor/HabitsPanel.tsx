import { useState, type FormEvent } from 'react';
import { Copy, Flame, Pin, Plus, Trash2 } from 'lucide-react';
import { intelligenceApi } from '../../api/intelligence';
import { Button } from '../../components/ui/Button';
import { ClientSourceBadge } from '../../components/StatusBadge';
import { useI18n } from '../../i18n';
import type { WorkModeProfileDto, WorkflowHabitsDto } from '../../types/api';

interface HabitsPanelProps {
  habits: WorkflowHabitsDto | null;
  workModes: WorkModeProfileDto[];
  loading: boolean;
  onRefresh: () => void;
  onNotice: (msg: string) => void;
}

export function HabitsPanel({
  habits,
  workModes,
  loading,
  onRefresh,
  onNotice,
}: HabitsPanelProps) {
  const { tx } = useI18n();
  const [newExpTitle, setNewExpTitle] = useState('');
  const [newExpSummary, setNewExpSummary] = useState('');
  const [newModeName, setNewModeName] = useState('');

  const handleAddExp = async (e: FormEvent) => {
    e.preventDefault();
    if (!newExpTitle.trim() || !newExpSummary.trim()) return;
    await intelligenceApi.createExperience({
      category: 'workflow',
      title: newExpTitle.trim(),
      summary: newExpSummary.trim(),
      source: 'manual',
      pinned: true,
    });
    setNewExpTitle('');
    setNewExpSummary('');
    onRefresh();
    onNotice(tx('经验卡已添加', 'Experience card added'));
  };

  const handleAddMode = async (e: FormEvent) => {
    e.preventDefault();
    if (!newModeName.trim()) return;
    await intelligenceApi.upsertWorkMode({ name: newModeName.trim(), is_active: true });
    setNewModeName('');
    onRefresh();
    onNotice(tx('工作模式已保存', 'Work mode saved'));
  };

  if (loading && !habits) {
    return (
      <div className="surface-card rounded-2xl border border-[#E3E8F0] p-6 text-[13px] text-[#64748B]">
        {tx('正在分析习惯与模型矩阵…', 'Analyzing workflow habits & model ROI...')}
      </div>
    );
  }

  if (!habits) return null;

  return (
    <div className="space-y-4">
      {/* Health Score & Pillars */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-[14px] font-semibold text-[#0F172A]">
              {tx('工作流健康分', 'Workflow Health')} · {habits.health_score.overall}/100
            </h2>
            <p className="text-[12px] text-[#64748B]">
              {tx(
                `近 ${habits.window_days} 天共 ${habits.total_sessions_analyzed} 次会话 · 深夜占比 ${habits.late_night_share_pct.toFixed(0)}% · 日均切换 ${habits.context_switch_avg_projects_per_day.toFixed(1)} 项目`,
                `${habits.total_sessions_analyzed} sessions (${habits.window_days}d) · Late-night ${habits.late_night_share_pct.toFixed(0)}% · ${habits.context_switch_avg_projects_per_day.toFixed(1)} proj/day`,
              )}
            </p>
          </div>
          {habits.dominant_model && (
            <span className="rounded-full border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-0.5 text-[11.5px] font-semibold text-[#1D4ED8]">
              {tx('主力模型', 'Top Model')}: {habits.dominant_model}
            </span>
          )}
        </div>

        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          {habits.health_score.pillars.map((pillar) => (
            <div key={pillar.key} className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3">
              <div className="flex items-center justify-between text-[12px] font-semibold text-[#0F172A]">
                <span>{pillar.label}</span>
                <span className="tabular-nums text-[#2563EB]">{pillar.score}</span>
              </div>
              <div className="mt-1 text-[11.5px] text-[#64748B] line-clamp-2">{pillar.detail}</div>
            </div>
          ))}
        </div>
      </section>

      {/* Client Boot Tax & Profile */}
      <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
        <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
          {tx('客户端偏好与启动税 (Boot Tax)', 'Client Habits & Boot Tax')}
        </h3>
        <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2 lg:grid-cols-3">
          {habits.boot_taxes.map((bt) => {
            const prof = habits.client_profiles.find((p) => p.client === bt.client);
            return (
              <div key={bt.client} className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-3 space-y-1.5">
                <div className="flex items-center justify-between gap-2">
                  <ClientSourceBadge source={bt.client} />
                  {bt.antigravity_cap_pct !== null && (
                    <span
                      className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold tabular-nums ${
                        bt.antigravity_cap_pct >= 85
                          ? 'bg-[#FFF1F2] text-[#BE123C]'
                          : 'bg-[#ECFDF5] text-[#047857]'
                      }`}
                    >
                      24KB {bt.antigravity_cap_pct}%
                    </span>
                  )}
                </div>
                <div className="text-[11.5px] text-[#475569] tabular-nums">
                  {tx('启动估算', 'Boot')}: ~{bt.total_boot_tokens} tok ({bt.skill_count} skills)
                </div>
                {prof && (
                  <div className="text-[11.5px] text-[#64748B] truncate">
                    {prof.sessions_window} {tx('会话', 'sessions')} · {prof.share_pct.toFixed(0)}%
                    {prof.top_models[0] ? ` · ${prof.top_models[0]}` : ''}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </section>

      {/* Project x Model Matrix & Model ROI */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 overflow-x-auto">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('项目 × 模型分布矩阵', 'Project × Model Matrix')}
          </h3>
          {habits.project_model_matrix.length === 0 ? (
            <p className="text-[12px] text-[#64748B]">{tx('暂无模型使用记录', 'No session models indexed yet')}</p>
          ) : (
            <table className="w-full text-left text-[12px]">
              <thead className="text-[#64748B] border-b border-[#E3E8F0]">
                <tr>
                  <th className="py-1.5 pr-2 font-medium">{tx('项目', 'Project')}</th>
                  <th className="py-1.5 pr-2 font-medium">{tx('主力模型', 'Top Model')}</th>
                  <th className="py-1.5 font-medium text-right">{tx('会话', 'Sessions')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#EEF2F7]">
                {habits.project_model_matrix.slice(0, 8).map((row) => (
                  <tr key={row.project_id}>
                    <td className="py-1.5 pr-2 font-medium text-[#0F172A] truncate max-w-[140px]">
                      {row.project_name}
                    </td>
                    <td className="py-1.5 pr-2 font-mono text-[11.5px] text-[#2563EB] truncate max-w-[160px]">
                      {row.dominant_model || '—'}
                    </td>
                    <td className="py-1.5 text-right tabular-nums text-[#475569]">
                      {row.total_sessions}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-2.5 overflow-x-auto">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('模型 ROI 与体感反馈', 'Model ROI & Feedback')}
          </h3>
          {habits.model_roi.length === 0 ? (
            <p className="text-[12px] text-[#64748B]">{tx('暂无 ECPA / 会话模型统计', 'No model metrics yet')}</p>
          ) : (
            <table className="w-full text-left text-[12px]">
              <thead className="text-[#64748B] border-b border-[#E3E8F0]">
                <tr>
                  <th className="py-1.5 pr-2 font-medium">{tx('模型', 'Model')}</th>
                  <th className="py-1.5 pr-2 font-medium text-right">{tx('成功率', 'OK%')}</th>
                  <th className="py-1.5 pr-2 font-medium text-right">TTFT</th>
                  <th className="py-1.5 font-medium text-right">{tx('反馈', 'Tags')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#EEF2F7]">
                {habits.model_roi.slice(0, 8).map((r) => (
                  <tr key={r.model}>
                    <td className="py-1.5 pr-2 font-mono text-[11.5px] text-[#0F172A] truncate max-w-[150px]">
                      {r.model}
                    </td>
                    <td className="py-1.5 pr-2 text-right tabular-nums">{r.success_rate_pct.toFixed(0)}%</td>
                    <td className="py-1.5 pr-2 text-right tabular-nums text-[#64748B]">
                      {r.avg_ttft_ms > 0 ? `${r.avg_ttft_ms}ms` : '—'}
                    </td>
                    <td className="py-1.5 text-right tabular-nums text-[11px]">
                      {r.smooth_tags}/{r.tweaked_tags}/{r.off_track_tags}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      </div>

      {/* Burn Spikes */}
      {habits.burn_spikes.length > 0 && (
        <section className="surface-card rounded-2xl border border-[#FDE68A] bg-[#FFFBEB]/60 p-4 space-y-2">
          <div className="flex items-center gap-1.5 text-[13px] font-semibold text-[#B45309]">
            <Flame className="h-4 w-4" />
            <span>{tx('异常高消耗 / 长对话预警', 'High-Burn / Long Session Alerts')}</span>
          </div>
          <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
            {habits.burn_spikes.slice(0, 4).map((b) => (
              <div key={b.session_id} className="rounded-lg border border-[#FDE68A] bg-white px-3 py-2 text-[12px]">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-[#0F172A] truncate">{b.title}</span>
                  <span className="shrink-0 font-mono text-[11px] text-[#B45309] tabular-nums">
                    {b.message_count} msgs · ~{b.token_estimate} tok
                  </span>
                </div>
                <div className="text-[11px] text-[#64748B]">
                  {b.project_name || b.client} · {b.primary_model || 'unknown'}
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {/* Experience Cards & Work Modes */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('个人工作流经验卡', 'Personal Experience Cards')}
          </h3>
          <form onSubmit={(e) => void handleAddExp(e)} className="flex flex-wrap gap-2">
            <input
              type="text"
              value={newExpTitle}
              onChange={(e) => setNewExpTitle(e.target.value)}
              placeholder={tx('经验标题', 'Title')}
              className="w-36 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <input
              type="text"
              value={newExpSummary}
              onChange={(e) => setNewExpSummary(e.target.value)}
              placeholder={tx('做法与结论', 'Summary / rule')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <Button type="submit" size="xs" variant="primary" leadingIcon={<Plus className="h-3 w-3" />}>
              {tx('添加', 'Add')}
            </Button>
          </form>
          <div className="space-y-2">
            {habits.experiences.map((exp) => (
              <div key={exp.id} className="rounded-xl border border-[#E3E8F0] bg-[#FAFBFD] p-2.5 space-y-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                    {exp.title}
                  </span>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="xs"
                      variant={exp.pinned ? 'primary' : 'ghost'}
                      onClick={() =>
                        void intelligenceApi
                          .patchExperience(exp.id, { pinned: !exp.pinned })
                          .then(onRefresh)
                      }
                    >
                      <Pin className="h-3 w-3" />
                    </Button>
                    {exp.suggested_rule_text && (
                      <Button
                        size="xs"
                        variant="ghost"
                        onClick={() =>
                          void navigator.clipboard
                            ?.writeText(exp.suggested_rule_text ?? '')
                            .then(() => onNotice(tx('已复制规则', 'Copied rule')))
                        }
                      >
                        <Copy className="h-3 w-3" />
                      </Button>
                    )}
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() =>
                        void intelligenceApi.deleteExperience(exp.id).then(onRefresh)
                      }
                    >
                      <Trash2 className="h-3 w-3 text-[#BE123C]" />
                    </Button>
                  </div>
                </div>
                <div className="text-[12px] text-[#475569]">{exp.summary}</div>
              </div>
            ))}
          </div>
        </section>

        <section className="surface-card rounded-2xl border border-[#E3E8F0] p-4 space-y-3">
          <h3 className="text-[13.5px] font-semibold text-[#0F172A]">
            {tx('工作模式 Profiles', 'Work Modes')}
          </h3>
          <form onSubmit={(e) => void handleAddMode(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={newModeName}
              onChange={(e) => setNewModeName(e.target.value)}
              placeholder={tx('如：Rust 后端冲刺 / 前端重构', 'e.g. Deep Refactor')}
              className="min-w-0 flex-1 rounded-lg border border-[#D6DCE6] px-2.5 py-1 text-[12px]"
            />
            <Button type="submit" size="xs" variant="primary" leadingIcon={<Plus className="h-3 w-3" />}>
              {tx('保存模式', 'Save')}
            </Button>
          </form>
          <div className="space-y-1.5">
            {workModes.length === 0 ? (
              <p className="text-[12px] text-[#64748B]">{tx('暂无自定义工作模式', 'No work modes yet')}</p>
            ) : (
              workModes.map((m) => (
                <div
                  key={m.id}
                  className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 ${
                    m.is_active ? 'border-[#2563EB] bg-[#EFF6FF]/60' : 'border-[#E3E8F0] bg-[#FAFBFD]'
                  }`}
                >
                  <div className="text-[12.5px] font-medium text-[#0F172A] truncate">
                    {m.icon} {m.name}
                  </div>
                  <div className="flex items-center gap-1 shrink-0">
                    {!m.is_active && (
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => void intelligenceApi.activateWorkMode(m.id).then(onRefresh)}
                      >
                        {tx('激活', 'Activate')}
                      </Button>
                    )}
                    <Button
                      size="xs"
                      variant="ghost"
                      onClick={() => void intelligenceApi.deleteWorkMode(m.id).then(onRefresh)}
                    >
                      <Trash2 className="h-3 w-3 text-[#BE123C]" />
                    </Button>
                  </div>
                </div>
              ))
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
