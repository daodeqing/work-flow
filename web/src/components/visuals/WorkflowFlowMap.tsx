import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  GitPullRequest,
  Lightbulb,
  Radar,
  Sparkles,
} from 'lucide-react';
import { useI18n } from '../../i18n';
import type {
  ClientActivityCount,
  GlobalAchievementItemDto,
  GlobalShippedPulseDto,
  PrimaryClient,
  ProjectDto,
  ProjectHoverTagDto,
  ProjectStatus,
} from '../../types/api';
import {
  PRIMARY_CLIENT_IDS,
  filterPrimaryProjectSources,
  isPrimaryClient,
  sortProjects,
  sumRecent7dChats,
} from '../../utils/projects';
import { CLIENT_BRAND_THEMES, PROJECT_STATUS_THEMES } from '../StatusBadge';
import { prefersReducedMotion } from '../ui/motion';

type OutputNodeId = 'open_pr' | 'shipped' | 'attention';

type ActiveFlowNode =
  | { kind: 'client'; id: PrimaryClient }
  | { kind: 'project'; id: string }
  | { kind: 'output'; id: OutputNodeId };

interface Point {
  x: number;
  y: number;
}

interface FlowEdge {
  id: string;
  kind: 'client-project' | 'project-output';
  clientId?: PrimaryClient;
  projectId: string;
  outputId?: OutputNodeId;
  color: string;
  dashed: boolean;
  animated: boolean;
}

export interface WorkflowFlowMapProps {
  projects: ProjectDto[];
  disambiguationMap: Map<string, string>;
  projectTags?: Record<string, ProjectHoverTagDto>;
  statusCounts: Record<ProjectStatus, number>;
  inboxIdeas: number;
  stalledProjects: number;
  stalledList: ProjectDto[];
  clientItems: ClientActivityCount[];
  clientRange: '14d' | 'all';
  shippedPulse?: GlobalShippedPulseDto | null;
  openPrItems: GlobalAchievementItemDto[];
  openPrCount: number;
  statusFilter: 'all' | ProjectStatus;
  refreshPulseKey: number;
  onSelectStatus: (status: 'all' | ProjectStatus) => void;
  onOpenProject: (project: ProjectDto) => void;
  onHoverProjectNode?: (projectId: string) => void;
  onGoBoard: () => void;
  onGoIdeas?: () => void;
  onOpenDiscovery: () => void;
  onFocusOpenPrs: () => void;
  onFocusShipped: () => void;
}

const OUTPUT_TONES: Record<OutputNodeId, string> = {
  open_pr: '#059669',
  shipped: '#2563EB',
  attention: '#D97706',
};

function evalCubicBezier(p0: Point, cp1: Point, cp2: Point, p3: Point, t: number): Point {
  const u = 1 - t;
  const tt = t * t;
  const uu = u * u;
  const uuu = uu * u;
  const ttt = tt * t;
  return {
    x: uuu * p0.x + 3 * uu * t * cp1.x + 3 * u * tt * cp2.x + ttt * p3.x,
    y: uuu * p0.y + 3 * uu * t * cp1.y + 3 * u * tt * cp2.y + ttt * p3.y,
  };
}

function sameActiveNode(a: ActiveFlowNode | null, b: ActiveFlowNode | null): boolean {
  if (!a || !b) return a === b;
  return a.kind === b.kind && a.id === b.id;
}

export function WorkflowFlowMap({
  projects,
  disambiguationMap,
  projectTags,
  statusCounts,
  inboxIdeas,
  stalledProjects,
  stalledList,
  clientItems,
  clientRange,
  shippedPulse,
  openPrItems,
  openPrCount,
  statusFilter,
  refreshPulseKey,
  onSelectStatus,
  onOpenProject,
  onHoverProjectNode,
  onGoBoard,
  onGoIdeas,
  onOpenDiscovery,
  onFocusOpenPrs,
  onFocusShipped,
}: WorkflowFlowMapProps) {
  const { tx, clientLabel, statusLabel } = useI18n();
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const portsRef = useRef<Record<string, Point>>({});
  const pulseBoostRef = useRef(0);

  const [hoveredNode, setHoveredNode] = useState<ActiveFlowNode | null>(null);
  const [pinnedNode, setPinnedNode] = useState<ActiveFlowNode | null>(null);
  const [stageSize, setStageSize] = useState({ width: 0, height: 0 });
  const [reduced, setReduced] = useState(() => prefersReducedMotion());

  const activeNode = hoveredNode ?? pinnedNode;

  useEffect(() => {
    if (refreshPulseKey > 0) {
      pulseBoostRef.current = 1;
    }
  }, [refreshPulseKey]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onChange = () => setReduced(mq.matches);
    mq.addEventListener?.('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, []);

  const clientCountMap = useMemo(() => {
    const map = new Map<PrimaryClient, number>();
    for (const id of PRIMARY_CLIENT_IDS) {
      map.set(id, 0);
    }
    for (const row of clientItems) {
      if (isPrimaryClient(row.client_source)) {
        const val = row.sessions > 0 ? row.sessions : row.total;
        map.set(row.client_source, (map.get(row.client_source) ?? 0) + Math.max(0, val));
      }
    }
    return map;
  }, [clientItems]);

  const topActiveClient = useMemo<PrimaryClient>(() => {
    let best: PrimaryClient = 'antigravity';
    let bestCount = -1;
    for (const id of PRIMARY_CLIENT_IDS) {
      const c = clientCountMap.get(id) ?? 0;
      if (c > bestCount) {
        bestCount = c;
        best = id;
      }
    }
    return best;
  }, [clientCountMap]);

  const openPrByProject = useMemo(() => {
    const counts = new Map<string, number>();
    for (const row of openPrItems) {
      counts.set(row.project_id, (counts.get(row.project_id) ?? 0) + 1);
    }
    if (shippedPulse?.project_summaries) {
      for (const [projectId, summary] of Object.entries(shippedPulse.project_summaries)) {
        const count = summary?.open_prs_count ?? 0;
        if (count > (counts.get(projectId) ?? 0)) {
          counts.set(projectId, count);
        }
      }
    }
    return counts;
  }, [openPrItems, shippedPulse?.project_summaries]);

  const focusProjects = useMemo(() => {
    if (projects.length === 0) return [];
    const smartOrder = sortProjects(projects, 'smart');
    const smartRank = new Map<string, number>();
    smartOrder.forEach((p, idx) => smartRank.set(p.id, idx));

    const ranked = [...smartOrder].sort((a, b) => {
      const aPr = (openPrByProject.get(a.id) ?? 0) > 0 ? 1 : 0;
      const bPr = (openPrByProject.get(b.id) ?? 0) > 0 ? 1 : 0;
      if (bPr !== aPr) return bPr - aPr;
      return (smartRank.get(a.id) ?? 0) - (smartRank.get(b.id) ?? 0);
    });

    const picked = ranked.slice(0, 4);
    // Guarantee at least one stalled project appears when stalled alert > 0
    if (stalledProjects > 0 && !picked.some((p) => p.stalled)) {
      const topStalled = stalledList.find((s) => ranked.some((r) => r.id === s.id));
      if (topStalled && picked.length > 0) {
        const hasOpenPrInLast = (openPrByProject.get(picked[picked.length - 1].id) ?? 0) > 0;
        if (!hasOpenPrInLast || picked.length < 4) {
          picked[picked.length - 1] = topStalled;
        }
      }
    }
    return picked;
  }, [openPrByProject, projects, stalledList, stalledProjects]);

  const focusProjectClients = useMemo(() => {
    const map = new Map<string, { clients: PrimaryClient[]; inferred: boolean }>();
    for (const p of focusProjects) {
      const filtered = filterPrimaryProjectSources(p.client_sources, p.latest_client_source);
      const primaries = filtered.filter((s): s is PrimaryClient => isPrimaryClient(s));
      if (primaries.length > 0) {
        map.set(p.id, { clients: primaries, inferred: false });
      } else {
        map.set(p.id, { clients: [topActiveClient], inferred: true });
      }
    }
    return map;
  }, [focusProjects, topActiveClient]);

  const focusProjectOutputs = useMemo(() => {
    const map = new Map<string, OutputNodeId[]>();
    for (const p of focusProjects) {
      const targets: OutputNodeId[] = [];
      const summary = shippedPulse?.project_summaries?.[p.id];
      const hasOpenPr = (openPrByProject.get(p.id) ?? 0) > 0;
      const hasShipped =
        Boolean(summary?.latest_achievement && summary.latest_achievement.kind !== 'pr_open') ||
        p.status === 'completed' ||
        (summary?.git?.commits_14d ?? 0) > 0;

      if (hasOpenPr) targets.push('open_pr');
      if (hasShipped) targets.push('shipped');
      if (p.stalled || targets.length === 0) targets.push('attention');
      map.set(p.id, targets);
    }
    return map;
  }, [focusProjects, openPrByProject, shippedPulse?.project_summaries]);

  const clientLinkedCounts = useMemo(() => {
    const counts = new Map<PrimaryClient, number>();
    for (const id of PRIMARY_CLIENT_IDS) counts.set(id, 0);
    for (const p of focusProjects) {
      const entry = focusProjectClients.get(p.id);
      if (!entry || entry.inferred) continue;
      for (const c of entry.clients) {
        counts.set(c, (counts.get(c) ?? 0) + 1);
      }
    }
    return counts;
  }, [focusProjectClients, focusProjects]);

  const edges = useMemo<FlowEdge[]>(() => {
    if (focusProjects.length === 0) {
      return [
        {
          id: `empty-c:${topActiveClient}`,
          kind: 'client-project',
          clientId: topActiveClient,
          projectId: 'empty',
          color: CLIENT_BRAND_THEMES[topActiveClient].hex,
          dashed: true,
          animated: false,
        },
        {
          id: 'empty-o:shipped',
          kind: 'project-output',
          projectId: 'empty',
          outputId: 'shipped',
          color: OUTPUT_TONES.shipped,
          dashed: true,
          animated: false,
        },
        {
          id: 'empty-o:attention',
          kind: 'project-output',
          projectId: 'empty',
          outputId: 'attention',
          color: OUTPUT_TONES.attention,
          dashed: true,
          animated: false,
        },
      ];
    }

    const list: FlowEdge[] = [];
    for (const p of focusProjects) {
      const cEntry = focusProjectClients.get(p.id);
      if (cEntry) {
        for (const cId of cEntry.clients) {
          list.push({
            id: `cp:${cId}:${p.id}`,
            kind: 'client-project',
            clientId: cId,
            projectId: p.id,
            color: CLIENT_BRAND_THEMES[cId].hex,
            dashed: cEntry.inferred,
            animated: p.status === 'in_progress' && !cEntry.inferred,
          });
        }
      }

      const outs = focusProjectOutputs.get(p.id) ?? [];
      for (const outId of outs) {
        const outColor =
          outId === 'attention' && stalledProjects > 0 ? '#E11D48' : OUTPUT_TONES[outId];
        list.push({
          id: `po:${p.id}:${outId}`,
          kind: 'project-output',
          projectId: p.id,
          outputId: outId,
          color: outColor,
          dashed: p.status !== 'in_progress' && outId !== 'open_pr' && !p.stalled,
          animated: outId === 'open_pr' || (p.status === 'in_progress' && outId === 'shipped'),
        });
      }
    }
    return list;
  }, [
    focusProjectClients,
    focusProjectOutputs,
    focusProjects,
    stalledProjects,
    topActiveClient,
  ]);

  const highlightSets = useMemo(() => {
    const activeEdges = new Set<string>();
    const activeClients = new Set<PrimaryClient>();
    const activeProjects = new Set<string>();
    const activeOutputs = new Set<OutputNodeId>();

    if (!activeNode) {
      return {
        filtering: false,
        activeEdges,
        activeClients,
        activeProjects,
        activeOutputs,
      };
    }

    if (activeNode.kind === 'client') {
      activeClients.add(activeNode.id);
      for (const e of edges) {
        if (e.kind === 'client-project' && e.clientId === activeNode.id) {
          activeEdges.add(e.id);
          activeProjects.add(e.projectId);
        }
      }
      for (const e of edges) {
        if (e.kind === 'project-output' && activeProjects.has(e.projectId) && e.outputId) {
          activeEdges.add(e.id);
          activeOutputs.add(e.outputId);
        }
      }
    } else if (activeNode.kind === 'project') {
      activeProjects.add(activeNode.id);
      for (const e of edges) {
        if (e.projectId !== activeNode.id) continue;
        activeEdges.add(e.id);
        if (e.kind === 'client-project' && e.clientId) activeClients.add(e.clientId);
        if (e.kind === 'project-output' && e.outputId) activeOutputs.add(e.outputId);
      }
    } else {
      activeOutputs.add(activeNode.id);
      for (const e of edges) {
        if (e.kind === 'project-output' && e.outputId === activeNode.id) {
          activeEdges.add(e.id);
          activeProjects.add(e.projectId);
        }
      }
      for (const e of edges) {
        if (e.kind === 'client-project' && activeProjects.has(e.projectId) && e.clientId) {
          activeEdges.add(e.id);
          activeClients.add(e.clientId);
        }
      }
    }

    return {
      filtering: true,
      activeEdges,
      activeClients,
      activeProjects,
      activeOutputs,
    };
  }, [activeNode, edges]);

  const measurePorts = useCallback(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const stageRect = stage.getBoundingClientRect();
    const w = Math.max(1, Math.round(stageRect.width));
    const h = Math.max(1, Math.round(stageRect.height));

    const nextPorts: Record<string, Point> = {};
    const portEls = stage.querySelectorAll<HTMLElement>('[data-flow-port]');
    portEls.forEach((el) => {
      const key = el.getAttribute('data-flow-port');
      if (!key) return;
      const r = el.getBoundingClientRect();
      if (r.width === 0 && r.height === 0) return;
      nextPorts[key] = {
        x: r.left - stageRect.left + r.width / 2,
        y: r.top - stageRect.top + r.height / 2,
      };
    });
    portsRef.current = nextPorts;
    setStageSize((prev) => (prev.width === w && prev.height === h ? prev : { width: w, height: h }));
  }, []);

  useIsomorphicMeasure(measurePorts, stageRef, focusProjects, clientItems, openPrCount, stalledProjects);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || stageSize.width < 4 || stageSize.height < 4) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(stageSize.width * dpr);
    canvas.height = Math.round(stageSize.height * dpr);

    let disposed = false;
    let rafId = 0;
    let phase = 0;
    let lastTime = performance.now();
    // Only animate particles during active pointer hover or a finite refresh pulse burst.
    // At rest (no hover and no refresh pulse), render once statically for strictly 0.0% idle GPU/CPU!
    const shouldAnimateNow = () =>
      !reduced &&
      !document.hidden &&
      (hoveredNode !== null || pulseBoostRef.current > 0.01);

    const drawFrame = (now: number, animatedFrame: boolean) => {
      if (disposed) return;
      const dt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
      lastTime = now;

      if (animatedFrame) {
        phase = (phase + dt * 0.42) % 1000;
        pulseBoostRef.current = Math.max(0, pulseBoostRef.current - dt * 1.4);
      }

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, stageSize.width, stageSize.height);

      const ports = portsRef.current;
      const isHorizontalDesktop = stageSize.width >= 700 && Object.keys(ports).length >= 3;

      if (!isHorizontalDesktop) {
        // Mobile / stacked layout fallback: subtle vertical spine guiding the eye top-to-bottom
        const sx = 24;
        const grad = ctx.createLinearGradient(sx, 16, sx, stageSize.height - 16);
        grad.addColorStop(0, 'rgba(37, 99, 235, 0.25)');
        grad.addColorStop(0.5, 'rgba(124, 58, 237, 0.22)');
        grad.addColorStop(1, 'rgba(5, 150, 105, 0.25)');
        ctx.strokeStyle = grad;
        ctx.lineWidth = 1.5;
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(sx, 16);
        ctx.lineTo(sx, Math.max(24, stageSize.height - 16));
        ctx.stroke();
        ctx.setLineDash([]);
      } else {
        edges.forEach((edge, idx) => {
          const fromKey =
            edge.kind === 'client-project'
              ? `client-out:${edge.clientId}`
              : `proj-out:${edge.projectId}`;
          const toKey =
            edge.kind === 'client-project'
              ? `proj-in:${edge.projectId}`
              : `out-in:${edge.outputId}`;
          const p0 = ports[fromKey];
          const p3 = ports[toKey];
          if (!p0 || !p3) return;

          const dx = Math.max(24, Math.abs(p3.x - p0.x) * 0.48);
          const cp1: Point = { x: p0.x + dx, y: p0.y };
          const cp2: Point = { x: p3.x - dx, y: p3.y };

          const highlighted = highlightSets.filtering && highlightSets.activeEdges.has(edge.id);
          const dimmed = highlightSets.filtering && !highlighted;

          ctx.save();
          if (edge.dashed && !highlighted) {
            ctx.setLineDash([4, 4]);
          } else {
            ctx.setLineDash([]);
          }

          if (highlighted) {
            ctx.globalAlpha = 0.24;
            ctx.strokeStyle = edge.color;
            ctx.lineWidth = 5;
            ctx.beginPath();
            ctx.moveTo(p0.x, p0.y);
            ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y);
            ctx.stroke();
          }

          ctx.globalAlpha = dimmed ? 0.08 : highlighted ? 0.92 : edge.dashed ? 0.22 : 0.42;
          ctx.strokeStyle = edge.color;
          ctx.lineWidth = highlighted ? 2.1 : edge.dashed ? 1.1 : 1.45;
          ctx.beginPath();
          ctx.moveTo(p0.x, p0.y);
          ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y);
          ctx.stroke();

          // Moving luminous particle ONLY during active hover or finite refresh burst
          if (animatedFrame && (highlighted || (!dimmed && edge.animated))) {
            const t = (phase + idx * 0.19) % 1;
            const pt = evalCubicBezier(p0, cp1, cp2, p3, t);
            const r = highlighted ? 3.2 : 2.3 + pulseBoostRef.current * 1.1;
            ctx.setLineDash([]);
            ctx.globalAlpha = highlighted ? 0.95 : 0.72;
            ctx.fillStyle = edge.color;
            ctx.beginPath();
            ctx.arc(pt.x, pt.y, r, 0, Math.PI * 2);
            ctx.fill();
          }

          ctx.restore();
        });
      }

      ctx.restore();
    };

    const tick = (now: number) => {
      rafId = 0;
      if (disposed) return;
      const animateThisFrame = shouldAnimateNow();
      drawFrame(now, animateThisFrame);
      if (shouldAnimateNow()) {
        rafId = window.requestAnimationFrame(tick);
      } else if (animateThisFrame) {
        // Settle cleanly onto crisp static topology without lingering particles
        drawFrame(now, false);
      }
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
        return;
      }
      lastTime = performance.now();
      if (!rafId) {
        tick(lastTime);
      }
    };

    document.addEventListener('visibilitychange', onVisibilityChange);
    tick(lastTime);
    return () => {
      disposed = true;
      document.removeEventListener('visibilitychange', onVisibilityChange);
      if (rafId) window.cancelAnimationFrame(rafId);
    };
  }, [edges, highlightSets, hoveredNode, reduced, refreshPulseKey, stageSize.height, stageSize.width]);

  const shippedStats = shippedPulse?.stats;
  const shippedTotal =
    (shippedStats?.merged_prs_14d ?? 0) +
    (shippedStats?.releases_14d ?? 0) +
    (shippedStats?.milestones_done_14d ?? 0);
  const featureCommits14d = shippedStats?.feature_commits_14d ?? 0;

  const latestOpenPr = openPrItems[0];
  const primaryStalled = stalledList[0];

  const activeReadout = useMemo(() => {
    if (!activeNode) {
      return tx('悬停节点追踪脉络 · 点击打开对应视图', 'Hover a node to trace flow · Click to open');
    }
    if (activeNode.kind === 'client') {
      const count = clientCountMap.get(activeNode.id) ?? 0;
      const linked = clientLinkedCounts.get(activeNode.id) ?? 0;
      return tx(
        `${clientLabel(activeNode.id)}：${count} 次会话 · 关联 ${linked} 个焦点项目`,
        `${clientLabel(activeNode.id)}: ${count} sessions · ${linked} focus project(s)`,
      );
    }
    if (activeNode.kind === 'project') {
      const p = focusProjects.find((x) => x.id === activeNode.id);
      if (!p) return tx('点击打开项目详情', 'Click to open project');
      const summary = shippedPulse?.project_summaries?.[p.id];
      const tag = projectTags?.[p.id];
      const nextStep = p.next_action?.trim() || summary?.latest_achievement?.title || p.latest_handoff_summary;
      const prs = openPrByProject.get(p.id) ?? 0;
      const parts = [p.name, statusLabel(p.status)];
      if (tag?.dominant_model) parts.push(tag.dominant_model);
      if (tag?.top_skill) parts.push(`Skill: ${tag.top_skill}`);
      if (prs > 0) parts.push(tx(`${prs} 个待合并 PR`, `${prs} open PR`));
      if (nextStep) parts.push(nextStep);
      return parts.join(' · ');
    }
    if (activeNode.id === 'open_pr') {
      return latestOpenPr
        ? tx(
            `待合并 PR（${openPrCount}）：${latestOpenPr.project_name} · ${latestOpenPr.item.title}`,
            `Open PRs (${openPrCount}): ${latestOpenPr.project_name} · ${latestOpenPr.item.title}`,
          )
        : tx('当前没有待合并 PR', 'No open pull requests');
    }
    if (activeNode.id === 'shipped') {
      return tx(
        `近 14 天交付：已合并 PR ${shippedStats?.merged_prs_14d ?? 0} · 版本 ${shippedStats?.releases_14d ?? 0} · 里程碑 ${shippedStats?.milestones_done_14d ?? 0}`,
        `14d Shipped: ${shippedStats?.merged_prs_14d ?? 0} PRs · ${shippedStats?.releases_14d ?? 0} releases · ${shippedStats?.milestones_done_14d ?? 0} milestones`,
      );
    }
    return stalledProjects > 0 && primaryStalled
      ? tx(
          `停滞预警：${primaryStalled.name} 已 ${primaryStalled.stale_days} 天未更新`,
          `Stalled alert: ${primaryStalled.name} inactive ${primaryStalled.stale_days}d`,
        )
      : tx(
          `推进顺畅：${inboxIdeas} 条灵感待孵化 · ${statusCounts.completed} 个项目已完成`,
          `On track: ${inboxIdeas} inbox ideas · ${statusCounts.completed} completed`,
        );
  }, [
    activeNode,
    clientCountMap,
    clientLabel,
    clientLinkedCounts,
    focusProjects,
    inboxIdeas,
    latestOpenPr,
    openPrByProject,
    openPrCount,
    primaryStalled,
    projectTags,
    shippedPulse?.project_summaries,
    shippedStats?.merged_prs_14d,
    shippedStats?.milestones_done_14d,
    shippedStats?.releases_14d,
    stalledProjects,
    statusCounts.completed,
    statusLabel,
    tx,
  ]);

  const togglePin = (node: ActiveFlowNode) => {
    setPinnedNode((prev) => (sameActiveNode(prev, node) ? null : node));
  };

  return (
    <section
      data-testid="overview-workflow-map"
      className="stagger-card surface-card overflow-hidden rounded-2xl border border-[#E3E8F0] p-4 sm:p-5"
    >
      {/* Header + Clickable Pipeline Funnel */}
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          <span className="h-2 w-2 shrink-0 rounded-full bg-[#2563EB]" aria-hidden="true" />
          <h2 className="text-[14px] font-semibold tracking-[-0.01em] text-[#0F172A]">
            {tx('工作流脉络', 'Workflow Map')}
          </h2>

          <div className="flex flex-wrap items-center gap-1 text-[11.5px] font-medium tabular-nums">
            <button
              type="button"
              onClick={() => (onGoIdeas ? onGoIdeas() : onGoBoard())}
              className="tactile-press inline-flex items-center gap-1 rounded-full border border-[#DDD6FE] bg-[#F5F3FF] px-2 py-0.5 text-[#6D28D9] hover:border-[#C4B5FD]"
              title={tx('查看灵感收件箱', 'Open ideas inbox')}
            >
              <span>{tx('灵感', 'Ideas')}</span>
              <span className="font-semibold">{inboxIdeas}</span>
            </button>
            <span className="text-[#CBD5E1]" aria-hidden="true">→</span>
            <button
              type="button"
              onClick={() => onSelectStatus(statusFilter === 'incubating' ? 'all' : 'incubating')}
              aria-pressed={statusFilter === 'incubating'}
              className={`tactile-press inline-flex items-center gap-1 rounded-full border px-2 py-0.5 transition-colors ${
                statusFilter === 'incubating'
                  ? PROJECT_STATUS_THEMES.incubating.pillActiveCls
                  : 'border-[#E3E8F0] bg-white text-[#475569] hover:border-[#C4B5FD]'
              }`}
            >
              <span>{statusLabel('incubating')}</span>
              <span className="font-semibold">{statusCounts.incubating}</span>
            </button>
            <span className="text-[#CBD5E1]" aria-hidden="true">→</span>
            <button
              type="button"
              onClick={() => onSelectStatus(statusFilter === 'in_progress' ? 'all' : 'in_progress')}
              aria-pressed={statusFilter === 'in_progress'}
              className={`tactile-press inline-flex items-center gap-1 rounded-full border px-2 py-0.5 transition-colors ${
                statusFilter === 'in_progress'
                  ? PROJECT_STATUS_THEMES.in_progress.pillActiveCls
                  : 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8] hover:border-[#93C5FD]'
              }`}
            >
              <span>{statusLabel('in_progress')}</span>
              <span className="font-semibold">{statusCounts.in_progress}</span>
            </button>
            <span className="text-[#CBD5E1]" aria-hidden="true">→</span>
            <button
              type="button"
              onClick={() => onSelectStatus(statusFilter === 'completed' ? 'all' : 'completed')}
              aria-pressed={statusFilter === 'completed'}
              className={`tactile-press inline-flex items-center gap-1 rounded-full border px-2 py-0.5 transition-colors ${
                statusFilter === 'completed'
                  ? PROJECT_STATUS_THEMES.completed.pillActiveCls
                  : 'border-[#A7F3D0] bg-[#ECFDF5] text-[#047857] hover:border-[#6EE7B7]'
              }`}
            >
              <span>{statusLabel('completed')}</span>
              <span className="font-semibold">{statusCounts.completed}</span>
            </button>
            {stalledProjects > 0 && (
              <>
                <span className="text-[#CBD5E1]" aria-hidden="true">·</span>
                <button
                  type="button"
                  onClick={() => {
                    if (primaryStalled) onOpenProject(primaryStalled);
                    else onGoBoard();
                  }}
                  className="tactile-press inline-flex items-center gap-1 rounded-full border border-[#FECDD3] bg-[#FFF1F2] px-2 py-0.5 text-[#BE123C] hover:border-[#FDA4AF]"
                >
                  <AlertTriangle className="h-3 w-3 shrink-0" />
                  <span>{tx(`停滞 ${stalledProjects}`, `Stalled ${stalledProjects}`)}</span>
                </button>
              </>
            )}
          </div>
        </div>

        <p className="text-[11.5px] font-medium text-[#64748B] truncate max-w-full sm:max-w-[420px]">
          {activeReadout}
        </p>
      </div>

      {/* 3-Column Topology Stage + Exact-Anchored 2D Flow Canvas */}
      <div
        ref={stageRef}
        className="relative mt-3 min-w-0 overflow-hidden rounded-xl border border-[#E6ECF4] bg-[#F8FAFD]/80 p-3 sm:p-4"
        onMouseLeave={() => setHoveredNode(null)}
      >
        <canvas
          ref={canvasRef}
          data-testid="overview-constellation-canvas"
          data-render-mode="canvas2d"
          role="img"
          aria-label={tx('工作流脉络拓扑图', 'Workflow flow topology map')}
          className="pointer-events-none absolute inset-0 block h-full w-full"
        />

        <div className="relative z-10 grid grid-cols-1 gap-3 md:grid-cols-[172px_minmax(0,1fr)_192px] lg:grid-cols-[196px_minmax(0,1fr)_220px] md:gap-x-8 lg:gap-x-12 items-center">
          {/* Column 1: AI Clients */}
          <div className="space-y-1.5 min-w-0">
            <div className="flex items-center justify-between gap-2 px-0.5 text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              <span>{tx('AI 协作端', 'AI Clients')}</span>
              <span className="rounded bg-white/90 px-1.5 py-0.5 text-[10.5px] font-medium text-[#526074] border border-[#E3E8F0]">
                {clientRange === '14d' ? tx('近 14 天', '14d') : tx('全部', 'All')}
              </span>
            </div>

            <div className="grid grid-cols-2 gap-1.5 md:grid-cols-1">
              {PRIMARY_CLIENT_IDS.map((clientId) => {
                const cTheme = CLIENT_BRAND_THEMES[clientId];
                const sessions = clientCountMap.get(clientId) ?? 0;
                const linkedCount = clientLinkedCounts.get(clientId) ?? 0;
                const isPinned = pinnedNode?.kind === 'client' && pinnedNode.id === clientId;
                const isHighlighted =
                  !highlightSets.filtering || highlightSets.activeClients.has(clientId);

                return (
                  <button
                    key={clientId}
                    type="button"
                    data-testid={`workflow-client-${clientId}`}
                    onMouseEnter={() => setHoveredNode({ kind: 'client', id: clientId })}
                    onFocus={() => setHoveredNode({ kind: 'client', id: clientId })}
                    onBlur={() => setHoveredNode(null)}
                    onClick={() => togglePin({ kind: 'client', id: clientId })}
                    aria-pressed={isPinned}
                    className={`tactile-press relative flex w-full items-center justify-between gap-2 rounded-lg border px-2.5 py-2 text-left transition-all ${
                      isPinned
                        ? 'border-[#2563EB] bg-white shadow-[0_2px_10px_-4px_rgb(37_99_235/0.28)]'
                        : isHighlighted
                          ? 'border-[#E2E8F0] bg-white/95 hover:border-[#93C5FD]'
                          : 'border-[#E2E8F0] bg-white/75 opacity-45 hover:opacity-90'
                    }`}
                  >
                    <span className="flex items-center gap-2 min-w-0">
                      <span className={`h-2 w-2 rounded-full shrink-0 ${cTheme.dotCls}`} />
                      <span className="text-[12px] font-semibold text-[#0F172A] truncate">
                        {clientLabel(clientId)}
                      </span>
                    </span>
                    <span className="flex items-center gap-1.5 shrink-0 text-[11px] tabular-nums">
                      {linkedCount > 0 && (
                        <span className="hidden lg:inline-block rounded bg-[#F1F5F9] px-1.5 py-0.5 text-[10px] font-medium text-[#475569]">
                          {linkedCount}
                          {tx('项', '')}
                        </span>
                      )}
                      <span className={sessions > 0 ? 'font-semibold text-[#334155]' : 'text-[#94A3B8]'}>
                        {sessions}
                      </span>
                    </span>
                    <span
                      data-flow-port={`client-out:${clientId}`}
                      aria-hidden="true"
                      className="hidden md:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                      style={{ backgroundColor: cTheme.hex }}
                    />
                  </button>
                );
              })}
            </div>
          </div>

          {/* Column 2: Focus Projects */}
          <div className="space-y-1.5 min-w-0">
            <div className="flex items-center justify-between gap-2 px-0.5 text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              <span>
                {tx('焦点项目', 'Focus Projects')}
                {projects.length > 0 && (
                  <span className="ml-1 font-medium text-[#94A3B8] tabular-nums">
                    ({focusProjects.length}/{projects.length})
                  </span>
                )}
              </span>
              {projects.length > 4 && (
                <button
                  type="button"
                  onClick={onGoBoard}
                  className="text-[11px] font-semibold text-[#2563EB] hover:text-[#1D4ED8] hover:underline"
                >
                  {tx('全部项目 →', 'View all →')}
                </button>
              )}
            </div>

            {focusProjects.length === 0 ? (
              <div
                onClick={onOpenDiscovery}
                className="relative flex w-full cursor-pointer flex-wrap items-center justify-between gap-2.5 rounded-xl border border-dashed border-[#CBD5E1] bg-white/95 px-4 py-5 text-[12.5px] font-medium text-[#334155] hover:border-[#2563EB]"
              >
                <span
                  data-flow-port="proj-in:empty"
                  aria-hidden="true"
                  className="hidden md:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white bg-[#2563EB]"
                />
                <div className="flex items-center gap-2 min-w-0">
                  <Radar className="h-4 w-4 text-[#2563EB] shrink-0" />
                  <span className="truncate">
                    {tx('扫描本地 AI 工作区以生成工作流脉络', 'Scan local AI workspaces to build flow map')}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onOpenDiscovery();
                  }}
                  className="tactile-press shrink-0 rounded-lg border border-[#BFDBFE] bg-[#EFF6FF] px-2.5 py-1 text-[11.5px] font-semibold text-[#1D4ED8] hover:border-[#93C5FD]"
                >
                  {tx('扫描项目', 'Discover')}
                </button>
                <span
                  data-flow-port="proj-out:empty"
                  aria-hidden="true"
                  className="hidden md:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white bg-[#2563EB]"
                />
              </div>
            ) : (
              <div className="space-y-1.5">
                {focusProjects.map((p) => {
                  const pTheme = PROJECT_STATUS_THEMES[p.status] ?? PROJECT_STATUS_THEMES.in_progress;
                  const summary = shippedPulse?.project_summaries?.[p.id];
                  const projOpenPrs = openPrByProject.get(p.id) ?? 0;
                  const chats7d = sumRecent7dChats(p);
                  const sessTotal = typeof p.session_count === 'number' ? p.session_count : 0;
                  const subtitleHint = disambiguationMap.get(p.id);
                  const subtitle =
                    p.next_action?.trim() ||
                    summary?.latest_achievement?.title ||
                    p.latest_handoff_summary?.trim() ||
                    (summary?.git?.branch
                      ? tx(`分支 ${summary.git.branch}`, `Branch ${summary.git.branch}`)
                      : tx('点击查看项目详情', 'Click to view details'));

                  const isHighlighted =
                    !highlightSets.filtering || highlightSets.activeProjects.has(p.id);
                  const isNodeHovered =
                    activeNode?.kind === 'project' && activeNode.id === p.id;
                  const hoverTag = isNodeHovered ? projectTags?.[p.id] : undefined;

                  return (
                    <article
                      key={p.id}
                      data-testid={`workflow-focus-project-${p.slug}`}
                      onMouseEnter={() => {
                        setHoveredNode({ kind: 'project', id: p.id });
                        onHoverProjectNode?.(p.id);
                      }}
                      onClick={() => onOpenProject(p)}
                      className={`tactile-card-press relative flex w-full cursor-pointer flex-col gap-1 rounded-xl border px-3 py-2 text-left transition-all min-w-0 ${
                        isHighlighted
                          ? 'border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgb(15_23_42/0.04)] hover:border-[#2563EB]/60'
                          : 'border-[#E2E8F0] bg-white/75 opacity-45 hover:opacity-95'
                      }`}
                    >
                      <span
                        data-flow-port={`proj-in:${p.id}`}
                        aria-hidden="true"
                        className="hidden md:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                        style={{ backgroundColor: pTheme.hex }}
                      />

                      <div className="flex items-center justify-between gap-2 min-w-0">
                        <div className="flex items-center gap-1.5 min-w-0 flex-1">
                          <span
                            className="h-2 w-2 rounded-full shrink-0"
                            style={{ backgroundColor: pTheme.hex }}
                            aria-hidden="true"
                          />
                          <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                            {p.name}
                          </span>
                          {subtitleHint && (
                            <span className="hidden xl:inline-block font-mono text-[10.5px] text-[#64748B] truncate max-w-[120px]">
                              {subtitleHint}
                            </span>
                          )}
                        </div>

                        <div className="flex items-center gap-1 shrink-0 tabular-nums">
                          {projOpenPrs > 0 && (
                            <span className="inline-flex items-center gap-0.5 rounded-full border border-[#A7F3D0] bg-[#ECFDF5] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#047857]">
                              <GitPullRequest className="h-2.5 w-2.5" />
                              <span>PR {projOpenPrs}</span>
                            </span>
                          )}
                          {p.stalled ? (
                            <span className="inline-flex items-center rounded-full border border-[#FECDD3] bg-[#FFF1F2] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#BE123C]">
                              {tx(`停滞 ${p.stale_days}d`, `Stalled ${p.stale_days}d`)}
                            </span>
                          ) : summary && summary.percent !== null ? (
                            <span className="rounded-full bg-[#F1F5F9] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#334155]">
                              {summary.percent}%
                            </span>
                          ) : (
                            <span className={`rounded-full border px-1.5 py-0.5 text-[10px] font-semibold ${pTheme.badgeCls}`}>
                              {statusLabel(p.status)}
                            </span>
                          )}
                          <button
                            type="button"
                            onFocus={() => {
                              setHoveredNode({ kind: 'project', id: p.id });
                              onHoverProjectNode?.(p.id);
                            }}
                            onBlur={() => setHoveredNode(null)}
                            onClick={(e) => {
                              e.stopPropagation();
                              onOpenProject(p);
                            }}
                            aria-label={`${tx('打开', 'Open')} ${p.name}`}
                            className="ml-0.5 rounded-md px-1.5 py-0.5 text-[10.5px] font-semibold text-[#2563EB] hover:bg-[#EFF6FF] hover:text-[#1D4ED8]"
                          >
                            {tx('打开', 'Open')}
                          </button>
                        </div>
                      </div>

                      <div className="flex items-center justify-between gap-2 min-w-0 text-[11px] text-[#526074]">
                        <span className="min-w-0 truncate">{subtitle}</span>
                        <div className="flex items-center gap-1.5 shrink-0 tabular-nums">
                          {hoverTag && (hoverTag.dominant_model || hoverTag.top_skill) && (
                            <span className="rounded bg-[#EFF6FF] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[#1D4ED8] truncate max-w-[170px]">
                              {[hoverTag.dominant_model, hoverTag.top_skill].filter(Boolean).join(' · ')}
                            </span>
                          )}
                          {(chats7d > 0 || sessTotal > 0) && (
                            <span className="font-medium text-[#64748B]">
                              {chats7d > 0
                                ? tx(`7天 ${chats7d}次`, `7d · ${chats7d}`)
                                : tx(`${sessTotal} 会话`, `${sessTotal} chats`)}
                            </span>
                          )}
                        </div>
                      </div>

                      <span
                        data-flow-port={`proj-out:${p.id}`}
                        aria-hidden="true"
                        className="hidden md:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                        style={{ backgroundColor: pTheme.hex }}
                      />
                    </article>
                  );
                })}
              </div>
            )}
          </div>

          {/* Column 3: Outputs & Attention */}
          <div className="space-y-1.5 min-w-0">
            <div className="px-0.5 text-[11px] font-semibold uppercase tracking-[0.04em] text-[#64748B]">
              {tx('交付与关注', 'Outputs & Attention')}
            </div>

            <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-3 md:grid-cols-1">
              {/* Open PRs */}
              <div
                data-testid="workflow-output-open-pr"
                onMouseEnter={() => setHoveredNode({ kind: 'output', id: 'open_pr' })}
                onClick={onFocusOpenPrs}
                className={`tactile-card-press relative flex w-full cursor-pointer flex-col gap-0.5 rounded-lg border px-3 py-2 text-left transition-all min-w-0 ${
                  !highlightSets.filtering || highlightSets.activeOutputs.has('open_pr')
                    ? openPrCount > 0
                      ? 'border-[#A7F3D0] bg-[#ECFDF5]/65 hover:border-[#34D399]'
                      : 'border-[#E2E8F0] bg-white/95 hover:border-[#93C5FD]'
                    : 'border-[#E2E8F0] bg-white/75 opacity-45 hover:opacity-90'
                }`}
              >
                <span
                  data-flow-port="out-in:open_pr"
                  aria-hidden="true"
                  className="hidden md:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{ backgroundColor: OUTPUT_TONES.open_pr }}
                />
                <div className="flex items-center justify-between gap-2">
                  <button
                    type="button"
                    onFocus={() => setHoveredNode({ kind: 'output', id: 'open_pr' })}
                    onBlur={() => setHoveredNode(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      onFocusOpenPrs();
                    }}
                    className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[#0F172A] hover:text-[#047857]"
                  >
                    <GitPullRequest className="h-3.5 w-3.5 text-[#059669] shrink-0" />
                    <span>{tx('待合并 PR', 'Open PRs')}</span>
                  </button>
                  <span
                    className={`text-[13px] font-bold tabular-nums ${
                      openPrCount > 0 ? 'text-[#047857]' : 'text-[#64748B]'
                    }`}
                  >
                    {openPrCount}
                  </span>
                </div>
                <span className="text-[11px] text-[#526074] truncate">
                  {latestOpenPr
                    ? `${latestOpenPr.project_name} · ${latestOpenPr.item.title}`
                    : tx('暂无待合并 PR', 'No open pull requests')}
                </span>
              </div>

              {/* 14d Shipped */}
              <div
                data-testid="workflow-output-shipped"
                onMouseEnter={() => setHoveredNode({ kind: 'output', id: 'shipped' })}
                onClick={onFocusShipped}
                className={`tactile-card-press relative flex w-full cursor-pointer flex-col gap-0.5 rounded-lg border px-3 py-2 text-left transition-all min-w-0 ${
                  !highlightSets.filtering || highlightSets.activeOutputs.has('shipped')
                    ? 'border-[#E2E8F0] bg-white/95 hover:border-[#2563EB]/60'
                    : 'border-[#E2E8F0] bg-white/75 opacity-45 hover:opacity-90'
                }`}
              >
                <span
                  data-flow-port="out-in:shipped"
                  aria-hidden="true"
                  className="hidden md:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{ backgroundColor: OUTPUT_TONES.shipped }}
                />
                <div className="flex items-center justify-between gap-2">
                  <button
                    type="button"
                    onFocus={() => setHoveredNode({ kind: 'output', id: 'shipped' })}
                    onBlur={() => setHoveredNode(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      onFocusShipped();
                    }}
                    className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[#0F172A] hover:text-[#1D4ED8]"
                  >
                    <Sparkles className="h-3.5 w-3.5 text-[#2563EB] shrink-0" />
                    <span>{tx('14 天交付', '14d Shipped')}</span>
                  </button>
                  <span className="text-[13px] font-bold text-[#1D4ED8] tabular-nums">
                    {shippedTotal > 0 ? shippedTotal : featureCommits14d}
                  </span>
                </div>
                <span className="text-[11px] text-[#526074] truncate tabular-nums">
                  {shippedTotal > 0
                    ? tx(
                        `合并 ${shippedStats?.merged_prs_14d ?? 0} · 版本 ${shippedStats?.releases_14d ?? 0} · 里程碑 ${shippedStats?.milestones_done_14d ?? 0}`,
                        `${shippedStats?.merged_prs_14d ?? 0} PRs · ${shippedStats?.releases_14d ?? 0} tags · ${shippedStats?.milestones_done_14d ?? 0} stages`,
                      )
                    : featureCommits14d > 0
                      ? tx(`${featureCommits14d} 次功能提交`, `${featureCommits14d} feature commits`)
                      : tx('点击查看近期交付动态', 'Click to view shipped pulse')}
                </span>
              </div>

              {/* Stalled Warning / Ideas & On Track */}
              <div
                data-testid="workflow-output-attention"
                onMouseEnter={() => setHoveredNode({ kind: 'output', id: 'attention' })}
                onClick={() => {
                  if (stalledProjects > 0 && primaryStalled) {
                    onOpenProject(primaryStalled);
                  } else if (onGoIdeas) {
                    onGoIdeas();
                  } else {
                    onGoBoard();
                  }
                }}
                className={`tactile-card-press relative flex w-full cursor-pointer flex-col gap-0.5 rounded-lg border px-3 py-2 text-left transition-all min-w-0 ${
                  !highlightSets.filtering || highlightSets.activeOutputs.has('attention')
                    ? stalledProjects > 0
                      ? 'border-[#FECDD3] bg-[#FFF1F2]/75 hover:border-[#FDA4AF]'
                      : 'border-[#E2E8F0] bg-white/95 hover:border-[#C4B5FD]'
                    : 'border-[#E2E8F0] bg-white/75 opacity-45 hover:opacity-90'
                }`}
              >
                <span
                  data-flow-port="out-in:attention"
                  aria-hidden="true"
                  className="hidden md:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{
                    backgroundColor: stalledProjects > 0 ? '#E11D48' : OUTPUT_TONES.attention,
                  }}
                />
                <div className="flex items-center justify-between gap-2">
                  <button
                    type="button"
                    onFocus={() => setHoveredNode({ kind: 'output', id: 'attention' })}
                    onBlur={() => setHoveredNode(null)}
                    onClick={(e) => {
                      e.stopPropagation();
                      if (stalledProjects > 0 && primaryStalled) {
                        onOpenProject(primaryStalled);
                      } else if (onGoIdeas) {
                        onGoIdeas();
                      } else {
                        onGoBoard();
                      }
                    }}
                    className="inline-flex items-center gap-1.5 text-[12px] font-semibold text-[#0F172A] hover:underline"
                  >
                    {stalledProjects > 0 ? (
                      <AlertTriangle className="h-3.5 w-3.5 text-[#E11D48] shrink-0" />
                    ) : inboxIdeas > 0 ? (
                      <Lightbulb className="h-3.5 w-3.5 text-[#6D28D9] shrink-0" />
                    ) : (
                      <CheckCircle2 className="h-3.5 w-3.5 text-[#059669] shrink-0" />
                    )}
                    <span>
                      {stalledProjects > 0
                        ? tx('停滞预警', 'Stalled Alert')
                        : tx('待孵化灵感', 'Ideas Inbox')}
                    </span>
                  </button>
                  <span
                    className={`text-[13px] font-bold tabular-nums ${
                      stalledProjects > 0 ? 'text-[#BE123C]' : 'text-[#6D28D9]'
                    }`}
                  >
                    {stalledProjects > 0 ? stalledProjects : inboxIdeas}
                  </span>
                </div>
                <span className="text-[11px] text-[#526074] truncate">
                  {stalledProjects > 0 && primaryStalled
                    ? tx(
                        `${primaryStalled.name} · ${primaryStalled.stale_days} 天未更新`,
                        `${primaryStalled.name} · ${primaryStalled.stale_days}d idle`,
                      )
                    : tx(
                        `无停滞 · 已完成 ${statusCounts.completed} 项`,
                        `No stalled · ${statusCounts.completed} completed`,
                      )}
                </span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}

function useIsomorphicMeasure(
  measure: () => void,
  stageRef: RefObject<HTMLDivElement | null>,
  focusProjects: ProjectDto[],
  clientItems: ClientActivityCount[],
  openPrCount: number,
  stalledProjects: number,
) {
  const useIso = typeof window !== 'undefined' ? useLayoutEffect : useEffect;

  useIso(() => {
    measure();
    const raf = typeof window !== 'undefined' ? window.requestAnimationFrame(measure) : 0;
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
    };
  }, [measure, focusProjects, clientItems, openPrCount, stalledProjects]);

  useEffect(() => {
    const el = stageRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => measure());
    ro.observe(el);
    window.addEventListener('resize', measure);
    return () => {
      ro.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [measure, stageRef]);
}

export default WorkflowFlowMap;
