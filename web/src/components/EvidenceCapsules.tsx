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
