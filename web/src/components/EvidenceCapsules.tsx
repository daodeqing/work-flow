import { ChevronDown, ShieldCheck } from '../assets/work-flow-action-icons';
import { useI18n } from '../i18n';
import type { EvidenceCapsuleDto } from '../types/api';

export function EvidenceCapsules({
  capsules,
  defaultOpen = false,
}: {
  capsules: EvidenceCapsuleDto[];
  defaultOpen?: boolean;
}) {
  const { tx } = useI18n();
  if (!capsules || capsules.length === 0) return null;

  return (
    <details
      open={defaultOpen}
      className="group rounded-xl border border-[#E3E8F0] bg-[#F8FAFC] px-3 py-2 text-[12px]"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 font-medium text-[#475569] select-none">
        <span className="inline-flex items-center gap-1.5">
          <ShieldCheck className="h-3.5 w-3.5 text-[#2563EB]" />
          <span>
            {tx(`参考依据（${capsules.length} 项记录）`, `Evidence (${capsules.length})`)}
          </span>
        </span>
        <ChevronDown className="h-3.5 w-3.5 text-[#94A3B8] transition-transform group-open:rotate-180" />
      </summary>
      <div className="mt-2 flex flex-wrap gap-1.5">
        {capsules.map((c, idx) => (
          <div
            key={`${c.kind}-${c.label}-${idx}`}
            className="rounded-lg border border-[#E3E8F0] bg-white px-2.5 py-1.5 text-[11.5px] leading-snug text-[#334155]"
          >
            <span className="font-semibold text-[#0F172A]">{c.label}</span>
            {c.detail ? <span className="ml-1.5 text-[#64748B]">{c.detail}</span> : null}
          </div>
        ))}
      </div>
    </details>
  );
}

export function SkillSparkline({
  values,
  trend,
}: {
  values: number[];
  trend: string;
}) {
  const pts = values && values.length >= 2 ? values : [0, 0];
  const maxVal = Math.max(1, ...pts);
  const w = 84;
  const h = 22;
  const coords = pts.map((v, i) => {
    const x = (i / Math.max(1, pts.length - 1)) * w;
    const y = h - 3 - (v / maxVal) * (h - 6);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const stroke =
    trend === 'rising'
      ? '#059669'
      : trend === 'cooling'
        ? '#D97706'
        : trend === 'unused'
          ? '#94A3B8'
          : '#2563EB';

  return (
    <svg
      width={w}
      height={h}
      viewBox={`0 0 ${w} ${h}`}
      className="shrink-0 overflow-visible"
      aria-hidden="true"
    >
      <polyline
        fill="none"
        stroke={stroke}
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
        points={coords.join(' ')}
      />
    </svg>
  );
}

export function skillTrendBadge(trend: string, tx: (zh: string, en: string) => string) {
  if (trend === 'rising') {
    return {
      text: tx('↑ 升温', '↑ Rising'),
      cls: 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857]',
    };
  }
  if (trend === 'cooling') {
    return {
      text: tx('↓ 降温', '↓ Cooling'),
      cls: 'border-[#FDE68A] bg-[#FFFBEB] text-[#B45309]',
    };
  }
  if (trend === 'unused') {
    return {
      text: tx('长期未用', 'Idle'),
      cls: 'border-[#E2E8F0] bg-[#F8FAFC] text-[#64748B]',
    };
  }
  return {
    text: tx('→ 稳定', '→ Steady'),
    cls: 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8]',
  };
}
