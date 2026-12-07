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
  ArrowUpRight,
  CheckCircle2,
  ChevronRight,
  GitPullRequest,
  Lightbulb,
  Radar,
  Sparkles,
  Star,
} from '../../assets/work-flow-action-icons';
import { useI18n } from '../../i18n';
import type {
  ClientActivityCount,
  DynamicClientActivityDto,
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
  sumRecent14dChats,
} from '../../utils/projects';
import { CLIENT_BRAND_THEMES, PROJECT_STATUS_THEMES } from '../StatusBadge';
import { prefersReducedMotion, useCardStagger } from '../ui/motion';
import './WorkflowFlowMap.css';

export type DeliveryCategory = 'open_pr' | 'shipped' | 'attention';
export type ProjectHealthTone = 'red' | 'yellow' | 'green';

interface ProjectHealthVisual {
  tone: ProjectHealthTone;
  level: number;
  color: string;
  glow: string;
  baseAlpha: number;
  lineWidth: number;
  openIssues: number;
  openPrs: number;
  staleDays: number;
  chats14d: number;
}

type ActiveFlowNode =
  | { kind: 'client'; id: PrimaryClient }
  | { kind: 'project'; id: string }
  | { kind: 'output'; id: DeliveryCategory };

interface Point {
  x: number;
  y: number;
}

interface FlowEdge {
  id: string;
  kind: 'client-project' | 'project-output';
  clientId?: PrimaryClient;
  projectId: string;
  outputId?: DeliveryCategory;
  color: string;
  glowColor: string;
  baseAlpha: number;
  lineWidth: number;
  tone: ProjectHealthTone;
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
  dynamicClientItems?: DynamicClientActivityDto[];
  clientRange: '14d' | 'all';
  shippedPulse?: GlobalShippedPulseDto | null;
  openPrItems: GlobalAchievementItemDto[];
  openPrCount: number;
  refreshPulseKey?: number;
  selectedProjectId?: string | null;
  selectedDelivery?: DeliveryCategory | null;
  onSelectProject: (project: ProjectDto) => void;
  onSelectDelivery: (category: DeliveryCategory) => void;
  onHoverProjectNode?: (projectId: string) => void;
  onOpenIdeas: () => void;
  onOpenDiscovery: () => void;
}

const OUTPUT_TONES: Record<DeliveryCategory, string> = {
  open_pr: '#D97706',
  shipped: '#059669',
  attention: '#DC2626',
};

const RED_TIERS = [
  { color: '#F87171', glow: 'rgba(248, 113, 113, 0.24)', baseAlpha: 0.56, lineWidth: 1.55 },
  { color: '#EF4444', glow: 'rgba(239, 68, 68, 0.26)', baseAlpha: 0.66, lineWidth: 1.7 },
  { color: '#DC2626', glow: 'rgba(220, 38, 38, 0.28)', baseAlpha: 0.78, lineWidth: 1.9 },
  { color: '#B91C1C', glow: 'rgba(185, 28, 28, 0.30)', baseAlpha: 0.88, lineWidth: 2.05 },
  { color: '#991B1B', glow: 'rgba(153, 27, 27, 0.34)', baseAlpha: 0.96, lineWidth: 2.25 },
] as const;

const YELLOW_TIERS = [
  { color: '#F59E0B', glow: 'rgba(245, 158, 11, 0.24)', baseAlpha: 0.58, lineWidth: 1.55 },
  { color: '#D97706', glow: 'rgba(217, 119, 6, 0.26)', baseAlpha: 0.70, lineWidth: 1.75 },
  { color: '#B45309', glow: 'rgba(180, 83, 9, 0.28)', baseAlpha: 0.84, lineWidth: 1.95 },
  { color: '#92400E', glow: 'rgba(146, 64, 14, 0.32)', baseAlpha: 0.94, lineWidth: 2.15 },
] as const;

const GREEN_TIERS = [
  { color: '#34D399', glow: 'rgba(52, 211, 153, 0.22)', baseAlpha: 0.48, lineWidth: 1.45 },
  { color: '#10B981', glow: 'rgba(16, 185, 129, 0.24)', baseAlpha: 0.62, lineWidth: 1.6 },
  { color: '#059669', glow: 'rgba(5, 150, 105, 0.26)', baseAlpha: 0.76, lineWidth: 1.8 },
  { color: '#047857', glow: 'rgba(4, 120, 87, 0.28)', baseAlpha: 0.88, lineWidth: 2.0 },
  { color: '#065F46', glow: 'rgba(6, 95, 70, 0.32)', baseAlpha: 0.96, lineWidth: 2.2 },
] as const;

/**
 * Computes project flow health with strict priority: Red > Yellow > Green.
 * - Red: open GitHub issues > 0 OR (status === 'in_progress' && stale_days >= 10).
 * - Yellow: open PRs > 0 (deeper with more open PRs / recent 14d sessions).
 * - Green: no open PR & no open issue & not idle-red (deeper with more 14d sessions).
 */
function computeProjectHealth(
  project: ProjectDto,
  openPrs: number,
  openIssues: number,
  chats14d: number,
): ProjectHealthVisual {
  const staleDays = Math.max(0, project.stale_days ?? 0);
  const isIdleRed = project.status === 'in_progress' && staleDays >= 10;

  if (openIssues > 0 || isIdleRed) {
    const severity = openIssues * 3 + (isIdleRed ? Math.max(0, staleDays - 9) : 0);
    const level =
      severity <= 2 ? 0 : severity <= 5 ? 1 : severity <= 10 ? 2 : severity <= 18 ? 3 : 4;
    const tier = RED_TIERS[level];
    return {
      tone: 'red',
      level,
      ...tier,
      openIssues,
      openPrs,
      staleDays,
      chats14d,
    };
  }

  if (openPrs > 0) {
    const score = openPrs * 12 + chats14d;
    const level = score <= 15 ? 0 : score <= 40 ? 1 : score <= 100 ? 2 : 3;
    const tier = YELLOW_TIERS[level];
    return {
      tone: 'yellow',
      level,
      ...tier,
      openIssues,
      openPrs,
      staleDays,
      chats14d,
    };
  }

  const level =
    chats14d === 0 ? 0 : chats14d <= 10 ? 1 : chats14d <= 40 ? 2 : chats14d <= 120 ? 3 : 4;
  const tier = GREEN_TIERS[level];
  return {
    tone: 'green',
    level,
    ...tier,
    openIssues,
    openPrs,
    staleDays,
    chats14d,
  };
}

function evalCubicBezier(p0: Point, cp1: Point, cp2: Point, p3: Point, t: number): Point {
  const mt = 1 - t;
  const mt2 = mt * mt;
  const t2 = t * t;
  return {
    x: mt2 * mt * p0.x + 3 * mt2 * t * cp1.x + 3 * mt * t2 * cp2.x + t2 * t * p3.x,
    y: mt2 * mt * p0.y + 3 * mt2 * t * cp1.y + 3 * mt * t2 * cp2.y + t2 * t * p3.y,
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
  dynamicClientItems,
  clientRange,
  shippedPulse,
  openPrItems,
  openPrCount,
  refreshPulseKey = 0,
  selectedProjectId,
  selectedDelivery,
  onSelectProject,
  onSelectDelivery,
  onHoverProjectNode,
  onOpenIdeas,
  onOpenDiscovery,
}: WorkflowFlowMapProps) {
  const { tx, clientLabel, statusLabel } = useI18n();
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const portsRef = useRef<Record<string, Point>>({});
  const hoverRafRef = useRef<number>(0);
  const pulseBoostRef = useRef<number>(0);

  const [projectScope, setProjectScope] = useState<'focus' | 'all'>('focus');
  const [statusFilter, setStatusFilter] = useState<'all' | ProjectStatus>('all');
  const [showAllClients, setShowAllClients] = useState(false);
  const [hoveredNode, setHoveredNode] = useState<ActiveFlowNode | null>(null);
  const [pinnedNode, setPinnedNode] = useState<ActiveFlowNode | null>(null);
  const [stageSize, setStageSize] = useState({ width: 0, height: 0 });
  const [reduced, setReduced] = useState(() => prefersReducedMotion());

  useEffect(() => {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onChange = () => setReduced(mq.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  useEffect(() => {
    if (refreshPulseKey > 0) {
      pulseBoostRef.current = 1;
    }
  }, [refreshPulseKey]);

  const scheduleHoverNode = useCallback((next: ActiveFlowNode | null) => {
    if (hoverRafRef.current) {
      window.cancelAnimationFrame(hoverRafRef.current);
    }
    hoverRafRef.current = window.requestAnimationFrame(() => {
      hoverRafRef.current = 0;
      setHoveredNode((prev) => (sameActiveNode(prev, next) ? prev : next));
    });
  }, []);

  useEffect(() => {
    return () => {
      if (hoverRafRef.current) {
        window.cancelAnimationFrame(hoverRafRef.current);
      }
    };
  }, []);

  // Esc clears pinned client filter when inspector drawer is closed
  useEffect(() => {
    if (!pinnedNode) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setPinnedNode(null);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [pinnedNode]);

  const activeNode: ActiveFlowNode | null =
    hoveredNode ??
    pinnedNode ??
    (selectedProjectId
      ? { kind: 'project', id: selectedProjectId }
      : selectedDelivery
        ? { kind: 'output', id: selectedDelivery }
        : null);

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

  const rankedProjects = useMemo(() => {
    if (projects.length === 0) return [];
    const filtered =
      statusFilter === 'all'
        ? projects
        : projects.filter((p) => p.status === statusFilter);
    const smartOrder = sortProjects(filtered, 'smart');
    const smartRank = new Map<string, number>();
    smartOrder.forEach((p, idx) => smartRank.set(p.id, idx));

    return [...smartOrder].sort((a, b) => {
      const aPr = (openPrByProject.get(a.id) ?? 0) > 0 ? 1 : 0;
      const bPr = (openPrByProject.get(b.id) ?? 0) > 0 ? 1 : 0;
      if (bPr !== aPr) return bPr - aPr;
      return (smartRank.get(a.id) ?? 0) - (smartRank.get(b.id) ?? 0);
    });
  }, [openPrByProject, projects, statusFilter]);

  const visibleProjects = useMemo(() => {
    if (projectScope === 'all') {
      return rankedProjects;
    }
    const picked = rankedProjects.slice(0, 4);
    if (statusFilter === 'all' && stalledProjects > 0 && !picked.some((p) => p.stalled)) {
      const topStalled = stalledList.find((s) => rankedProjects.some((r) => r.id === s.id));
      if (topStalled && picked.length > 0) {
        const hasOpenPrInLast = (openPrByProject.get(picked[picked.length - 1].id) ?? 0) > 0;
        if (!hasOpenPrInLast || picked.length < 4) {
          picked[picked.length - 1] = topStalled;
        }
      }
    }
    return picked;
  }, [openPrByProject, projectScope, rankedProjects, stalledList, stalledProjects, statusFilter]);

  const visibleProjectClients = useMemo(() => {
    const map = new Map<string, { clients: PrimaryClient[]; inferred: boolean }>();
    for (const p of visibleProjects) {
      const filtered = filterPrimaryProjectSources(p.client_sources, p.latest_client_source);
      const primaries = filtered.filter((s): s is PrimaryClient => isPrimaryClient(s));
      if (primaries.length > 0) {
        map.set(p.id, { clients: primaries, inferred: false });
      } else {
        map.set(p.id, { clients: [topActiveClient], inferred: true });
      }
    }
    return map;
  }, [visibleProjects, topActiveClient]);

  const openIssuesByProject = useMemo(() => {
    const counts = new Map<string, number>();
    if (shippedPulse?.project_summaries) {
      for (const [projectId, summary] of Object.entries(shippedPulse.project_summaries)) {
        const count = summary?.open_issues_count ?? 0;
        if (count > 0) {
          counts.set(projectId, count);
        }
      }
    }
    return counts;
  }, [shippedPulse?.project_summaries]);

  const projectHealthMap = useMemo(() => {
    const map = new Map<string, ProjectHealthVisual>();
    for (const p of visibleProjects) {
      const openPrs = openPrByProject.get(p.id) ?? 0;
      const openIssues = openIssuesByProject.get(p.id) ?? 0;
      const chats14d = sumRecent14dChats(p);
      map.set(p.id, computeProjectHealth(p, openPrs, openIssues, chats14d));
    }
    return map;
  }, [openIssuesByProject, openPrByProject, visibleProjects]);

  const visibleProjectOutputs = useMemo(() => {
    const map = new Map<string, DeliveryCategory[]>();
    for (const p of visibleProjects) {
      const targets: DeliveryCategory[] = [];
      const summary = shippedPulse?.project_summaries?.[p.id];
      const hasOpenPr = (openPrByProject.get(p.id) ?? 0) > 0;
      const hasOpenIssues = (openIssuesByProject.get(p.id) ?? 0) > 0;
      const hasShipped =
        Boolean(summary?.latest_achievement && summary.latest_achievement.kind !== 'pr_open') ||
        p.status === 'completed' ||
        (summary?.git?.commits_14d ?? 0) > 0;

      if (hasOpenPr) targets.push('open_pr');
      if (hasShipped) targets.push('shipped');
      const isIdleAlert = p.status === 'in_progress' && (p.stalled || (p.stale_days ?? 0) >= 10);
      if (isIdleAlert || hasOpenIssues || targets.length === 0) {
        targets.push('attention');
      }
      map.set(p.id, targets);
    }
    return map;
  }, [visibleProjects, openIssuesByProject, openPrByProject, shippedPulse?.project_summaries]);

  const clientLinkedCounts = useMemo(() => {
    const counts = new Map<PrimaryClient, number>();
    for (const id of PRIMARY_CLIENT_IDS) counts.set(id, 0);
    for (const p of visibleProjects) {
      const entry = visibleProjectClients.get(p.id);
      if (!entry || entry.inferred) continue;
      for (const c of entry.clients) {
        counts.set(c, (counts.get(c) ?? 0) + 1);
      }
    }
    return counts;
  }, [visibleProjectClients, visibleProjects]);

  const edges = useMemo<FlowEdge[]>(() => {
    if (visibleProjects.length === 0) {
      return [
        {
          id: `empty-c:${topActiveClient}`,
          kind: 'client-project',
          clientId: topActiveClient,
          projectId: 'empty',
          color: GREEN_TIERS[0].color,
          glowColor: GREEN_TIERS[0].glow,
          baseAlpha: 0.34,
          lineWidth: 1.35,
          tone: 'green',
          dashed: true,
          animated: false,
        },
        {
          id: 'empty-o:shipped',
          kind: 'project-output',
          projectId: 'empty',
          outputId: 'shipped',
          color: GREEN_TIERS[1].color,
          glowColor: GREEN_TIERS[1].glow,
          baseAlpha: 0.34,
          lineWidth: 1.35,
          tone: 'green',
          dashed: true,
          animated: false,
        },
        {
          id: 'empty-o:attention',
          kind: 'project-output',
          projectId: 'empty',
          outputId: 'attention',
          color: YELLOW_TIERS[0].color,
          glowColor: YELLOW_TIERS[0].glow,
          baseAlpha: 0.34,
          lineWidth: 1.35,
          tone: 'yellow',
          dashed: true,
          animated: false,
        },
      ];
    }

    const list: FlowEdge[] = [];
    for (const p of visibleProjects) {
      const health =
        projectHealthMap.get(p.id) ??
        computeProjectHealth(p, openPrByProject.get(p.id) ?? 0, openIssuesByProject.get(p.id) ?? 0, sumRecent14dChats(p));
      const cEntry = visibleProjectClients.get(p.id);
      if (cEntry) {
        for (const cId of cEntry.clients) {
          list.push({
            id: `cp:${cId}:${p.id}`,
            kind: 'client-project',
            clientId: cId,
            projectId: p.id,
            color: health.color,
            glowColor: health.glow,
            baseAlpha: health.baseAlpha,
            lineWidth: health.lineWidth,
            tone: health.tone,
            dashed: cEntry.inferred,
            animated: true,
          });
        }
      }

      const outs = visibleProjectOutputs.get(p.id) ?? [];
      for (const outId of outs) {
        list.push({
          id: `po:${p.id}:${outId}`,
          kind: 'project-output',
          projectId: p.id,
          outputId: outId,
          color: health.color,
          glowColor: health.glow,
          baseAlpha: health.baseAlpha,
          lineWidth: health.lineWidth,
          tone: health.tone,
          dashed: p.status !== 'in_progress' && health.tone === 'green' && health.chats14d === 0,
          animated: true,
        });
      }
    }
    return list;
  }, [
    openIssuesByProject,
    openPrByProject,
    projectHealthMap,
    visibleProjectClients,
    visibleProjectOutputs,
    visibleProjects,
    topActiveClient,
  ]);

  const highlightSets = useMemo(() => {
    const activeEdges = new Set<string>();
    const activeClients = new Set<PrimaryClient>();
    const activeProjects = new Set<string>();
    const activeOutputs = new Set<DeliveryCategory>();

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

  const mergedClientEntries = useMemo(() => {
    if (dynamicClientItems && dynamicClientItems.length > 0 && clientRange === '14d') {
      return dynamicClientItems.map((d) => ({
        id: d.client_id,
        label: isPrimaryClient(d.client_id as PrimaryClient)
          ? clientLabel(d.client_id as PrimaryClient)
          : d.display_name,
        sessions: d.sessions > 0 ? d.sessions : d.total,
        projectCount: d.project_count,
        colorHex:
          (isPrimaryClient(d.client_id as PrimaryClient)
            ? CLIENT_BRAND_THEMES[d.client_id as PrimaryClient].hex
            : d.color_hint) || '#64748B',
        dotCls: isPrimaryClient(d.client_id as PrimaryClient)
          ? CLIENT_BRAND_THEMES[d.client_id as PrimaryClient].dotCls
          : null,
        isPrimary: isPrimaryClient(d.client_id as PrimaryClient),
      }));
    }
    return PRIMARY_CLIENT_IDS.map((cid) => ({
      id: cid,
      label: clientLabel(cid),
      sessions: clientCountMap.get(cid) ?? 0,
      projectCount: clientLinkedCounts.get(cid) ?? 0,
      colorHex: CLIENT_BRAND_THEMES[cid].hex,
      dotCls: CLIENT_BRAND_THEMES[cid].dotCls,
      isPrimary: true,
    }));
  }, [clientCountMap, clientLabel, clientLinkedCounts, clientRange, dynamicClientItems]);

  const visibleClientEntries = useMemo(
    () => (showAllClients ? mergedClientEntries : mergedClientEntries.slice(0, 6)),
    [mergedClientEntries, showAllClients],
  );
  const hiddenClientCount = Math.max(0, mergedClientEntries.length - 6);

  useIsomorphicMeasure(
    measurePorts,
    stageRef,
    visibleProjects,
    clientItems,
    visibleClientEntries.length,
    openPrCount,
    stalledProjects,
  );

  useCardStagger(
    stageRef,
    '[data-stagger-node]',
    `${projectScope}:${statusFilter}:${visibleProjects.length}`,
  );

  // Continuous gentle flowing Bezier particles (pauses cleanly when hidden or reduced-motion).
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
    let lastDrawAt = 0;
    const hasAnimatedEdges = edges.some((e) => e.animated);

    const drawFrame = (now: number, animatedFrame: boolean) => {
      if (disposed) return;
      const dt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
      lastTime = now;

      if (animatedFrame) {
        const speed = 0.26 + pulseBoostRef.current * 0.48;
        phase = (phase + dt * speed) % 1000;
        pulseBoostRef.current = Math.max(0, pulseBoostRef.current - dt * 1.25);
      }

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, stageSize.width, stageSize.height);

      const ports = portsRef.current;
      const isHorizontalDesktop = Object.keys(ports).length >= 3;

      if (!isHorizontalDesktop) {
        const sx = 24;
        const grad = ctx.createLinearGradient(sx, 16, sx, stageSize.height - 16);
        grad.addColorStop(0, 'rgba(16, 185, 129, 0.28)');
        grad.addColorStop(0.5, 'rgba(217, 119, 6, 0.24)');
        grad.addColorStop(1, 'rgba(220, 38, 38, 0.28)');
        ctx.strokeStyle = grad;
        ctx.lineWidth = 1.6;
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
          ctx.setLineDash(edge.dashed && !highlighted ? [4, 4] : []);

          if (highlighted) {
            ctx.globalAlpha = 0.24;
            ctx.strokeStyle = edge.color;
            ctx.lineWidth = edge.lineWidth + 3.4;
            ctx.beginPath();
            ctx.moveTo(p0.x, p0.y);
            ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y);
            ctx.stroke();
          }

          ctx.globalAlpha = dimmed
            ? 0.1
            : highlighted
              ? 0.96
              : edge.dashed
                ? Math.max(0.28, edge.baseAlpha * 0.65)
                : edge.baseAlpha;
          ctx.strokeStyle = edge.color;
          ctx.lineWidth = highlighted
            ? Math.max(2.2, edge.lineWidth + 0.55)
            : edge.dashed
              ? 1.25
              : edge.lineWidth;
          ctx.beginPath();
          ctx.moveTo(p0.x, p0.y);
          ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y);
          ctx.stroke();

          if (animatedFrame && !dimmed && (highlighted || edge.animated)) {
            const t = (phase + idx * 0.19) % 1;
            const pt = evalCubicBezier(p0, cp1, cp2, p3, t);
            const r = highlighted ? 3.2 : 2.3 + pulseBoostRef.current * 0.9;
            ctx.setLineDash([]);
            // Soft outer halo
            ctx.globalAlpha = highlighted ? 0.34 : 0.22;
            ctx.fillStyle = edge.color;
            ctx.beginPath();
            ctx.arc(pt.x, pt.y, r + 2.2, 0, Math.PI * 2);
            ctx.fill();
            // Crisp luminous core
            ctx.globalAlpha = highlighted ? 0.98 : 0.86;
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

    const canAnimate = () => !reduced && !document.hidden && hasAnimatedEdges;

    const tick = (now: number) => {
      rafId = 0;
      if (disposed) return;
      const animateNow = canAnimate();
      const activeBoost = hoveredNode !== null || pulseBoostRef.current > 0.01;
      const minIntervalMs = activeBoost ? 16 : 33;
      if (!animateNow || lastDrawAt === 0 || now - lastDrawAt >= minIntervalMs) {
        lastDrawAt = now;
        drawFrame(now, animateNow);
      }
      if (animateNow) {
        rafId = window.requestAnimationFrame(tick);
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
      lastDrawAt = 0;
      if (!rafId) {
        tick(lastTime);
      }
    };

    document.addEventListener('visibilitychange', onVisibilityChange);
    tick(performance.now());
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
      return tx(
        '悬停节点追踪脉络 · 点击项目或交付节点展开快捷详情',
        'Hover to trace flow · Click any project or delivery node to inspect',
      );
    }
    if (activeNode.kind === 'client') {
      const count = clientCountMap.get(activeNode.id) ?? 0;
      const linked = clientLinkedCounts.get(activeNode.id) ?? 0;
      return tx(
        `${clientLabel(activeNode.id)}：${count} 次会话 · 关联 ${linked} 个项目`,
        `${clientLabel(activeNode.id)}: ${count} sessions · ${linked} project(s)`,
      );
    }
    if (activeNode.kind === 'project') {
      const p = visibleProjects.find((x) => x.id === activeNode.id);
      if (!p) return tx('点击展开项目快捷详情', 'Click to inspect project');
      const health = projectHealthMap.get(p.id);
      const tag = projectTags?.[p.id];
      const parts: string[] = [p.name];
      if (health) {
        if (health.tone === 'red') {
          const reasons: string[] = [];
          if (health.openIssues > 0) {
            reasons.push(tx(`${health.openIssues} 个未关闭 Issue`, `${health.openIssues} open issues`));
          }
          if (p.status === 'in_progress' && health.staleDays >= 10) {
            reasons.push(tx(`停滞 ${health.staleDays} 天`, `idle ${health.staleDays}d`));
          }
          parts.push(tx(`红线（${reasons.join(' · ')}）`, `Red (${reasons.join(' · ')})`));
        } else if (health.tone === 'yellow') {
          parts.push(
            tx(
              `黄线（${health.openPrs} 个待合并 PR · 14天 ${health.chats14d} 次会话）`,
              `Yellow (${health.openPrs} open PR · ${health.chats14d} chats/14d)`,
            ),
          );
        } else {
          parts.push(
            tx(
              `绿线（无 PR/Issue · 14天 ${health.chats14d} 次会话）`,
              `Green (clear · ${health.chats14d} chats/14d)`,
            ),
          );
        }
      } else {
        parts.push(statusLabel(p.status));
      }
      if (tag?.dominant_model) parts.push(tag.dominant_model);
      if (tag?.top_skill) parts.push(`Skill: ${tag.top_skill}`);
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
        `近 14 天交付：合并 PR ${shippedStats?.merged_prs_14d ?? 0} · 版本 ${shippedStats?.releases_14d ?? 0} · 里程碑 ${shippedStats?.milestones_done_14d ?? 0}`,
        `14d Shipped: ${shippedStats?.merged_prs_14d ?? 0} PRs · ${shippedStats?.releases_14d ?? 0} releases · ${shippedStats?.milestones_done_14d ?? 0} milestones`,
      );
    }
    return stalledProjects > 0 && primaryStalled
      ? tx(
          `停滞预警：${primaryStalled.name} 已 ${primaryStalled.stale_days} 天未更新`,
          `Stalled alert: ${primaryStalled.name} idle ${primaryStalled.stale_days}d`,
        )
      : tx(
          `推进顺畅：${inboxIdeas} 条灵感待处理 · ${statusCounts.completed} 个项目已完成`,
          `On track: ${inboxIdeas} inbox ideas · ${statusCounts.completed} completed`,
        );
  }, [
    activeNode,
    clientCountMap,
    clientLabel,
    clientLinkedCounts,
    inboxIdeas,
    latestOpenPr,
    openPrByProject,
    openPrCount,
    primaryStalled,
    projectHealthMap,
    projectTags,
    shippedStats?.merged_prs_14d,
    shippedStats?.milestones_done_14d,
    shippedStats?.releases_14d,
    stalledProjects,
    statusCounts.completed,
    statusLabel,
    tx,
    visibleProjects,
  ]);

  const togglePin = (node: ActiveFlowNode) => {
    setPinnedNode((prev) => (sameActiveNode(prev, node) ? null : node));
  };

  return (
    <section
      data-testid="overview-workflow-map"
      className="wf-flow-map"
    >
      <div className="wf-flow-map__header">
        <h2>{tx('协作总览图', 'Workspace Map')}</h2>
        <div
          role="group"
          aria-label={tx('项目状态筛选', 'Project status filters')}
          className="wf-flow-map__shortcuts"
        >
          <button
            type="button"
            onClick={onOpenIdeas}
            className="wf-flow-map__shortcut"
            data-tone="ideas"
            title={tx('打开灵感页', 'Open Ideas view')}
          >
            <Lightbulb size={14} />
            <span>{tx('灵感', 'Ideas')}</span>
            <strong>{inboxIdeas}</strong>
          </button>
          {(['incubating', 'in_progress', 'completed'] as const).map((status) => (
            <button
              key={status}
              type="button"
              data-testid={`map-filter-${status}`}
              onClick={() => setStatusFilter((prev) => (prev === status ? 'all' : status))}
              aria-pressed={statusFilter === status}
              className="wf-flow-map__shortcut"
              data-tone={status}
            >
              <span>{statusLabel(status)}</span>
              <strong>{statusCounts[status]}</strong>
            </button>
          ))}
          {stalledProjects > 0 && (
            <button
              type="button"
              data-testid="map-filter-stalled"
              onClick={() => onSelectDelivery('attention')}
              className="wf-flow-map__shortcut"
              data-tone="alert"
            >
              <AlertTriangle size={14} />
              <span>{tx('停滞', 'Stalled')}</span>
              <strong>{stalledProjects}</strong>
            </button>
          )}
        </div>
      </div>

      {/* 3-Column Topology Stage + Exact-Anchored 2D Flow Canvas */}
      <div
        ref={stageRef}
        className="wf-flow-map__stage"
        onMouseLeave={() => scheduleHoverNode(null)}
      >
        <canvas
          ref={canvasRef}
          data-testid="overview-constellation-canvas"
          data-render-mode="canvas2d"
          role="img"
          aria-label={tx('协作总览拓扑图', 'Workspace flow topology map')}
          className="pointer-events-none absolute inset-0 block h-full w-full"
        />

        <div className="relative z-10 grid grid-cols-1 gap-3 lg:grid-cols-[176px_minmax(0,1fr)_198px] xl:grid-cols-[200px_minmax(0,1fr)_228px] lg:gap-x-8 xl:gap-x-12 items-stretch">
          {/* Column 1: AI Clients */}
          <div className="flex flex-col gap-1.5 min-w-0">
            <div className="wf-flow-map__stage-heading">
              <span>{tx('AI 协作端', 'AI Clients')}</span>
              <span className="wf-flow-map__badge">
                {clientRange === '14d' ? tx('近 14 天', '14d') : tx('全部', 'All')}
              </span>
            </div>

            <div className="grid grid-cols-2 gap-1.5 lg:my-auto lg:grid-cols-1">
              {visibleClientEntries.map((entry) => {
                const primaryId = entry.isPrimary ? (entry.id as PrimaryClient) : null;
                const sessions = entry.isPrimary
                  ? Math.max(entry.sessions, clientCountMap.get(entry.id as PrimaryClient) ?? 0)
                  : entry.sessions;
                const linkedCount = entry.isPrimary
                  ? (clientLinkedCounts.get(entry.id as PrimaryClient) ?? entry.projectCount)
                  : entry.projectCount;
                const isPinned =
                  primaryId !== null && pinnedNode?.kind === 'client' && pinnedNode.id === primaryId;
                const isHighlighted =
                  !highlightSets.filtering ||
                  (primaryId !== null && highlightSets.activeClients.has(primaryId));

                return (
                  <button
                    key={entry.id}
                    type="button"
                    data-stagger-node=""
                    data-testid={`workflow-client-${entry.id}`}
                    onMouseEnter={() => {
                      if (primaryId) scheduleHoverNode({ kind: 'client', id: primaryId });
                    }}
                    onFocus={() => {
                      if (primaryId) scheduleHoverNode({ kind: 'client', id: primaryId });
                    }}
                    onBlur={() => scheduleHoverNode(null)}
                    onClick={() => {
                      if (primaryId) togglePin({ kind: 'client', id: primaryId });
                    }}
                    aria-pressed={primaryId ? isPinned : undefined}
                    className="wf-flow-map__node wf-flow-map__node--client"
                    data-muted={!isHighlighted || undefined}
                  >
                    <span className="flex items-center gap-2 min-w-0">
                      {entry.dotCls ? (
                        <span className={`h-2 w-2 rounded-full shrink-0 ${entry.dotCls}`} />
                      ) : (
                        <span
                          className="h-2 w-2 rounded-full shrink-0"
                          style={{ backgroundColor: entry.colorHex }}
                        />
                      )}
                      <span className="text-[12.5px] font-semibold text-[#0F172A] truncate">
                        {entry.label}
                      </span>
                    </span>
                    <span className="flex items-center gap-1.5 shrink-0 text-[11.5px] tabular-nums">
                      {linkedCount > 0 && (
                        <span className="hidden lg:inline-block rounded-lg bg-[#F1F5F9] px-1.5 py-0.5 text-[10.5px] font-medium text-[#475569]">
                          {linkedCount}
                          {tx('项', '')}
                        </span>
                      )}
                      <span className={sessions > 0 ? 'font-semibold text-[#334155]' : 'text-[#64748B]'}>
                        {sessions}
                      </span>
                    </span>
                    <span
                      data-flow-port={`client-out:${entry.id}`}
                      aria-hidden="true"
                      className="hidden lg:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                      style={{ backgroundColor: entry.colorHex }}
                    />
                  </button>
                );
              })}

              {hiddenClientCount > 0 && (
                <button
                  type="button"
                  onClick={() => setShowAllClients((v) => !v)}
                  data-testid="workflow-clients-expand-btn"
                  className="col-span-2 lg:col-span-1 cursor-pointer rounded-xl border border-dashed border-[#CBD5E1] bg-[#FAFBFD] px-2.5 py-1 text-[11px] font-medium text-[#475569] hover:border-[#2563EB] hover:text-[#2563EB] text-center"
                >
                  {showAllClients
                    ? tx('收起其余端', 'Collapse extra clients')
                    : tx(`+ ${hiddenClientCount} 个其他端`, `+ ${hiddenClientCount} more`)}
                </button>
              )}
            </div>
          </div>

          {/* Column 2: Focus / All Projects */}
          <div className="flex flex-col gap-1.5 min-w-0">
            <div className="wf-flow-map__stage-heading">
              <span className="inline-flex items-center gap-1.5 min-w-0">
                <span>
                  {projectScope === 'focus'
                    ? tx('焦点项目', 'Focus Projects')
                    : tx('全部项目', 'All Projects')}
                </span>
                {rankedProjects.length > 0 && (
                  <span className="font-medium text-[#64748B] tabular-nums">
                    ({visibleProjects.length}/{rankedProjects.length})
                  </span>
                )}
              </span>

              {rankedProjects.length > 4 && (
                <div
                  role="group"
                  aria-label={tx('项目显示范围', 'Project scope')}
                  className="wf-flow-map__scope-toggle"
                >
                  <button
                    type="button"
                    data-testid="map-scope-focus"
                    aria-pressed={projectScope === 'focus'}
                    onClick={() => setProjectScope('focus')}
                    className="wf-flow-map__scope-btn"
                  >
                    {tx('焦点项目', 'Focus')}
                  </button>
                  <button
                    type="button"
                    data-testid="map-scope-all"
                    aria-pressed={projectScope === 'all'}
                    onClick={() => setProjectScope('all')}
                    className="wf-flow-map__scope-btn"
                  >
                    {tx('全部项目', 'All')}
                  </button>
                </div>
              )}
            </div>

            {visibleProjects.length === 0 ? (
              <button
                type="button"
                onClick={() => {
                  if (statusFilter !== 'all') {
                    setStatusFilter('all');
                  } else {
                    onOpenDiscovery();
                  }
                }}
                className="wf-flow-map__node wf-flow-map__node--empty lg:my-auto"
              >
                <span
                  data-flow-port="proj-in:empty"
                  aria-hidden="true"
                  className="hidden lg:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white bg-[#2563EB]"
                />
                <Radar size={17} />
                <span>
                  {statusFilter !== 'all'
                    ? tx('当前筛选下无项目，点击显示全部', 'No projects in this filter · Show all')
                    : tx('发现本地项目以生成协作图', 'Discover local projects to build the map')}
                </span>
                <ChevronRight size={16} className="wf-flow-map__node-arrow" />
                <span
                  data-flow-port="proj-out:empty"
                  aria-hidden="true"
                  className="hidden lg:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white bg-[#2563EB]"
                />
              </button>
            ) : (
              <div className="space-y-1.5 lg:my-auto">
                {visibleProjects.map((p) => {
                  const pTheme = PROJECT_STATUS_THEMES[p.status] ?? PROJECT_STATUS_THEMES.in_progress;
                  const summary = shippedPulse?.project_summaries?.[p.id];
                  const projOpenPrs = openPrByProject.get(p.id) ?? 0;
                  const projOpenIssues = openIssuesByProject.get(p.id) ?? 0;
                  const projStars = Math.max(0, summary?.github_stars ?? 0);
                  const starTier = projStars >= 50 ? 3 : projStars >= 5 ? 2 : projStars >= 1 ? 1 : 0;
                  const isRemoteOnly = !p.local_path?.trim();
                  const isProjectIdleRed = p.status === 'in_progress' && (p.stalled || (p.stale_days ?? 0) >= 10);
                  const chats14d = sumRecent14dChats(p);
                  const health =
                    projectHealthMap.get(p.id) ??
                    computeProjectHealth(p, projOpenPrs, projOpenIssues, chats14d);
                  const sessTotal = typeof p.session_count === 'number' ? p.session_count : 0;
                  const subtitleHint = disambiguationMap.get(p.id);
                  const subtitle =
                    p.next_action?.trim() ||
                    summary?.latest_achievement?.title ||
                    p.latest_handoff_summary?.trim() ||
                    p.description?.trim() ||
                    (summary?.git?.branch
                      ? tx(`分支 ${summary.git.branch}`, `Branch ${summary.git.branch}`)
                      : isRemoteOnly
                        ? tx('GitHub 远程追踪项目', 'Remote GitHub repository')
                        : tx('点击展开快捷详情', 'Click to inspect'));

                  const isHighlighted =
                    !highlightSets.filtering || highlightSets.activeProjects.has(p.id);
                  const isSelected = selectedProjectId === p.id;
                  const isNodeHovered =
                    activeNode?.kind === 'project' && activeNode.id === p.id;
                  const hoverTag = isNodeHovered ? projectTags?.[p.id] : undefined;

                  return (
                    <button
                      key={p.id}
                      type="button"
                      data-stagger-node=""
                      data-testid={`workflow-focus-project-${p.slug}`}
                      data-health={health.tone}
                      data-health-level={health.level}
                      data-star-tier={starTier > 0 ? String(starTier) : undefined}
                      aria-label={`${tx('查看项目', 'Inspect project')} ${p.name}`}
                      aria-pressed={isSelected}
                      onMouseEnter={() => {
                        scheduleHoverNode({ kind: 'project', id: p.id });
                        onHoverProjectNode?.(p.id);
                      }}
                      onFocus={() => {
                        scheduleHoverNode({ kind: 'project', id: p.id });
                        onHoverProjectNode?.(p.id);
                      }}
                      onBlur={() => scheduleHoverNode(null)}
                      onClick={() => onSelectProject(p)}
                      className="wf-flow-map__node wf-flow-map__node--project"
                      data-muted={!isHighlighted || undefined}
                    >
                      <span
                        data-flow-port={`proj-in:${p.id}`}
                        aria-hidden="true"
                        className="hidden lg:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                        style={{ backgroundColor: health.color }}
                      />

                      <span className="flex items-center justify-between gap-2 min-w-0">
                        <span className="flex items-center gap-1.5 min-w-0 flex-1">
                          <span
                            className="h-2 w-2 rounded-full shrink-0"
                            style={{ backgroundColor: health.color }}
                            aria-hidden="true"
                          />
                          <span className="text-[13px] font-semibold text-[#0F172A] truncate">
                            {p.name}
                          </span>
                          {isRemoteOnly && (
                            <span
                              data-testid={`project-remote-badge-${p.slug}`}
                              className="shrink-0 rounded-md border border-[#CBD5E1] bg-[#F8FAFC] px-1.5 py-0.25 text-[10px] font-medium text-[#64748B]"
                            >
                              {tx('仅远程', 'Remote')}
                            </span>
                          )}
                          {subtitleHint && (
                            <span className="hidden xl:inline-block font-mono text-[10.5px] text-[#64748B] truncate max-w-[120px]">
                              {subtitleHint}
                            </span>
                          )}
                        </span>

                        <span className="flex items-center gap-1 shrink-0 tabular-nums">
                          {starTier > 0 && (
                            <span
                              data-testid={`project-star-badge-${p.slug}`}
                              title={tx(`${projStars} GitHub Stars`, `${projStars} GitHub Stars`)}
                              className={`wf-star-badge wf-star-badge--tier${starTier}`}
                            >
                              <Star className="h-2.5 w-2.5 fill-current shrink-0" />
                              <span>{projStars >= 1000 ? `${(projStars / 1000).toFixed(1)}k` : projStars}</span>
                            </span>
                          )}
                          {projOpenIssues > 0 && (
                            <span
                              data-testid={`project-issue-badge-${p.slug}`}
                              className="inline-flex items-center gap-0.5 rounded-lg border border-[#FECDD3] bg-[#FFF1F2] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#BE123C]"
                            >
                              <span>Issue {projOpenIssues}</span>
                            </span>
                          )}
                          {projOpenPrs > 0 && (
                            <span className="inline-flex items-center gap-0.5 rounded-lg border border-[#FDE68A] bg-[#FFFBEB] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#B45309]">
                              <GitPullRequest className="h-2.5 w-2.5" />
                              <span>PR {projOpenPrs}</span>
                            </span>
                          )}
                          {isProjectIdleRed ? (
                            <span className="inline-flex items-center rounded-lg border border-[#FECDD3] bg-[#FFF1F2] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#BE123C]">
                              {tx(`停滞 ${p.stale_days}d`, `Stalled ${p.stale_days}d`)}
                            </span>
                          ) : summary && summary.percent !== null ? (
                            <span className="rounded-lg bg-[#F1F5F9] px-1.5 py-0.5 text-[10.5px] font-semibold text-[#334155]">
                              {summary.percent}%
                            </span>
                          ) : (
                            <span className={`rounded-lg border px-1.5 py-0.5 text-[10.5px] font-semibold ${pTheme.badgeCls}`}>
                              {statusLabel(p.status)}
                            </span>
                          )}
                          <ArrowUpRight size={15} className="wf-flow-map__node-arrow" />
                        </span>
                      </span>

                      <span className="flex items-center justify-between gap-2 min-w-0 text-[11.5px] text-[#526074]">
                        <span className="min-w-0 truncate">{subtitle}</span>
                        <span className="flex items-center gap-1.5 min-w-0 tabular-nums">
                          {hoverTag && (hoverTag.dominant_model || hoverTag.top_skill) && (
                            <span className="wf-flow-map__node-tag rounded-lg bg-[#EFF6FF] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[#1D4ED8] truncate">
                              {[hoverTag.dominant_model, hoverTag.top_skill].filter(Boolean).join(' · ')}
                            </span>
                          )}
                          {(chats14d > 0 || sessTotal > 0) && (
                            <span className="shrink-0 font-medium text-[#64748B]">
                              {chats14d > 0
                                ? tx(`14天 ${chats14d}次`, `14d · ${chats14d}`)
                                : tx(`${sessTotal} 会话`, `${sessTotal} chats`)}
                            </span>
                          )}
                        </span>
                      </span>

                      <span
                        data-flow-port={`proj-out:${p.id}`}
                        aria-hidden="true"
                        className="hidden lg:block pointer-events-none absolute -right-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                        style={{ backgroundColor: health.color }}
                      />
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Column 3: Outputs & Attention */}
          <div className="flex flex-col gap-1.5 min-w-0">
            <div className="wf-flow-map__stage-heading">
              {tx('交付与关注', 'Outputs & Attention')}
            </div>

            <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-3 lg:my-auto lg:grid-cols-1">
              {/* Open PRs */}
              <button
                type="button"
                data-stagger-node=""
                data-testid="workflow-output-open-pr"
                aria-pressed={selectedDelivery === 'open_pr'}
                onMouseEnter={() => scheduleHoverNode({ kind: 'output', id: 'open_pr' })}
                onFocus={() => scheduleHoverNode({ kind: 'output', id: 'open_pr' })}
                onBlur={() => scheduleHoverNode(null)}
                onClick={() => onSelectDelivery('open_pr')}
                className="wf-flow-map__node wf-flow-map__node--output"
                data-muted={(highlightSets.filtering && !highlightSets.activeOutputs.has('open_pr')) || undefined}
                data-tone={openPrCount > 0 ? 'open' : undefined}
              >
                <span
                  data-flow-port="out-in:open_pr"
                  aria-hidden="true"
                  className="hidden lg:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{ backgroundColor: OUTPUT_TONES.open_pr }}
                />
                <span className="flex items-center justify-between gap-2">
                  <span className="wf-flow-map__node-label">
                    <GitPullRequest className="h-3.5 w-3.5 text-[#D97706] shrink-0" />
                    <span>{tx('待合并 PR', 'Open PRs')}</span>
                  </span>
                  <span
                    className={`text-[13px] font-bold tabular-nums ${
                      openPrCount > 0 ? 'text-[#B45309]' : 'text-[#64748B]'
                    }`}
                  >
                    {openPrCount}
                  </span>
                </span>
                <span className="text-[11.5px] text-[#526074] truncate">
                  {latestOpenPr
                    ? `${latestOpenPr.project_name} · ${latestOpenPr.item.title}`
                    : tx('暂无待合并 PR', 'No open pull requests')}
                </span>
              </button>

              {/* 14d Shipped */}
              <button
                type="button"
                data-stagger-node=""
                data-testid="workflow-output-shipped"
                aria-pressed={selectedDelivery === 'shipped'}
                onMouseEnter={() => scheduleHoverNode({ kind: 'output', id: 'shipped' })}
                onFocus={() => scheduleHoverNode({ kind: 'output', id: 'shipped' })}
                onBlur={() => scheduleHoverNode(null)}
                onClick={() => onSelectDelivery('shipped')}
                className="wf-flow-map__node wf-flow-map__node--output"
                data-muted={(highlightSets.filtering && !highlightSets.activeOutputs.has('shipped')) || undefined}
              >
                <span
                  data-flow-port="out-in:shipped"
                  aria-hidden="true"
                  className="hidden lg:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{ backgroundColor: OUTPUT_TONES.shipped }}
                />
                <span className="flex items-center justify-between gap-2">
                  <span className="wf-flow-map__node-label">
                    <Sparkles className="h-3.5 w-3.5 text-[#2563EB] shrink-0" />
                    <span>{tx('14 天交付', '14d Shipped')}</span>
                  </span>
                  <span className="text-[13px] font-bold text-[#1D4ED8] tabular-nums">
                    {shippedTotal > 0 ? shippedTotal : featureCommits14d}
                  </span>
                </span>
                <span className="text-[11.5px] text-[#526074] truncate tabular-nums">
                  {shippedTotal > 0
                    ? tx(
                        `合并 ${shippedStats?.merged_prs_14d ?? 0} · 版本 ${shippedStats?.releases_14d ?? 0} · 里程碑 ${shippedStats?.milestones_done_14d ?? 0}`,
                        `${shippedStats?.merged_prs_14d ?? 0} PRs · ${shippedStats?.releases_14d ?? 0} tags · ${shippedStats?.milestones_done_14d ?? 0} stages`,
                      )
                    : featureCommits14d > 0
                      ? tx(`${featureCommits14d} 次功能提交`, `${featureCommits14d} feature commits`)
                      : tx('点击查看近期交付清单', 'Click to view 14d deliveries')}
                </span>
              </button>

              {/* Stalled Warning / Ideas & On Track */}
              <button
                type="button"
                data-stagger-node=""
                data-testid="workflow-output-attention"
                aria-pressed={selectedDelivery === 'attention'}
                onMouseEnter={() => scheduleHoverNode({ kind: 'output', id: 'attention' })}
                onFocus={() => scheduleHoverNode({ kind: 'output', id: 'attention' })}
                onBlur={() => scheduleHoverNode(null)}
                onClick={() => onSelectDelivery('attention')}
                className="wf-flow-map__node wf-flow-map__node--output"
                data-muted={(highlightSets.filtering && !highlightSets.activeOutputs.has('attention')) || undefined}
                data-tone={stalledProjects > 0 ? 'alert' : undefined}
              >
                <span
                  data-flow-port="out-in:attention"
                  aria-hidden="true"
                  className="hidden lg:block pointer-events-none absolute -left-[5px] top-1/2 -translate-y-1/2 h-2.5 w-2.5 rounded-full border-2 border-white shadow-sm"
                  style={{
                    backgroundColor: stalledProjects > 0 ? '#E11D48' : OUTPUT_TONES.attention,
                  }}
                />
                <span className="flex items-center justify-between gap-2">
                  <span className="wf-flow-map__node-label">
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
                        : tx('待处理灵感', 'Ideas Inbox')}
                    </span>
                  </span>
                  <span
                    className={`text-[13px] font-bold tabular-nums ${
                      stalledProjects > 0 ? 'text-[#BE123C]' : 'text-[#6D28D9]'
                    }`}
                  >
                    {stalledProjects > 0 ? stalledProjects : inboxIdeas}
                  </span>
                </span>
                <span className="text-[11.5px] text-[#526074] truncate">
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
              </button>
            </div>
          </div>
        </div>
      </div>
      <div className="wf-flow-map__footer">
        <p className="wf-flow-map__readout" title={activeReadout}>
          {activeReadout}
        </p>
        <div
          data-testid="workflow-map-health-legend"
          className="wf-flow-map__legend"
          aria-label={tx('连线状态图例', 'Flow line health legend')}
        >
          <span className="wf-flow-map__legend-item">
            <span className="wf-flow-map__swatch wf-flow-map__swatch--red" aria-hidden="true" />
            <span>{tx('Issue / 停滞≥10天', 'Issue / ≥10d idle')}</span>
          </span>
          <span className="wf-flow-map__legend-item">
            <span className="wf-flow-map__swatch wf-flow-map__swatch--yellow" aria-hidden="true" />
            <span>{tx('待合并 PR', 'Open PR')}</span>
          </span>
          <span className="wf-flow-map__legend-item">
            <span className="wf-flow-map__swatch wf-flow-map__swatch--green" aria-hidden="true" />
            <span>{tx('无 PR/Issue · 14天会话越深越活跃', 'Clear · deeper = more 14d chats')}</span>
          </span>
        </div>
      </div>
    </section>
  );
}

function useIsomorphicMeasure(
  measure: () => void,
  stageRef: RefObject<HTMLDivElement | null>,
  visibleProjects: ProjectDto[],
  clientItems: ClientActivityCount[],
  visibleClientsCount: number,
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
  }, [measure, visibleProjects, clientItems, visibleClientsCount, openPrCount, stalledProjects]);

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
