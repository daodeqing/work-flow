.pragma library

var RED_TIERS = [
  { color: "#F87171", level: 0 },
  { color: "#EF4444", level: 1 },
  { color: "#DC2626", level: 2 },
  { color: "#B91C1C", level: 3 },
  { color: "#991B1B", level: 4 }
];

var YELLOW_TIERS = [
  { color: "#F59E0B", level: 0 },
  { color: "#D97706", level: 1 },
  { color: "#B45309", level: 2 },
  { color: "#92400E", level: 3 }
];

var GREEN_TIERS = [
  { color: "#34D399", level: 0 },
  { color: "#10B981", level: 1 },
  { color: "#059669", level: 2 },
  { color: "#047857", level: 3 },
  { color: "#065F46", level: 4 }
];

var TONE_RANK = { red: 0, yellow: 1, green: 2 };

function sumArray(arr) {
  if (!arr || !arr.length) return 0;
  var total = 0;
  for (var i = 0; i < arr.length; i++) {
    var v = Number(arr[i]);
    if (isFinite(v) && v > 0) total += v;
  }
  return total;
}

function sumRecent14dChats(project) {
  if (!project) return 0;
  if (project.recent_activity_14d && project.recent_activity_14d.length > 0) {
    return sumArray(project.recent_activity_14d);
  }
  return sumArray(project.recent_activity_7d);
}

/**
 * Computes project health with strict priority: Red > Yellow > Green.
 * Mirrors web/src/components/visuals/WorkflowFlowMap.tsx 1:1.
 */
function computeProjectHealth(project, openPrs, openIssues, chats14d) {
  var staleDays = Math.max(0, Number((project && project.stale_days) || 0));
  var prs = Math.max(0, Number(openPrs || 0));
  var issues = Math.max(0, Number(openIssues || 0));
  var chats = Math.max(0, Number(chats14d || 0));
  var projStatus = (project && project.status) ? String(project.status) : "in_progress";
  var isIdleRed = projStatus === "in_progress" && staleDays >= 10;

  if (issues > 0 || isIdleRed) {
    var severity = issues * 3 + (isIdleRed ? Math.max(0, staleDays - 9) : 0);
    var rIdx = severity <= 2 ? 0 : severity <= 5 ? 1 : severity <= 10 ? 2 : severity <= 18 ? 3 : 4;
    var rParts = [];
    if (issues > 0) rParts.push("Issue " + issues);
    if (isIdleRed) rParts.push(staleDays + "d idle");
    return {
      tone: "red",
      level: rIdx,
      color: RED_TIERS[rIdx].color,
      score: severity,
      reason: rParts.join(" · "),
      openIssues: issues,
      openPrs: prs,
      staleDays: staleDays,
      chats14d: chats
    };
  }

  if (prs > 0) {
    var yScore = prs * 12 + chats;
    var yIdx = yScore <= 15 ? 0 : yScore <= 40 ? 1 : yScore <= 100 ? 2 : 3;
    return {
      tone: "yellow",
      level: yIdx,
      color: YELLOW_TIERS[yIdx].color,
      score: yScore,
      reason: "PR " + prs + " · 14d " + chats,
      openIssues: issues,
      openPrs: prs,
      staleDays: staleDays,
      chats14d: chats
    };
  }

  var gIdx = chats === 0 ? 0 : chats <= 10 ? 1 : chats <= 40 ? 2 : chats <= 120 ? 3 : 4;
  return {
    tone: "green",
    level: gIdx,
    color: GREEN_TIERS[gIdx].color,
    score: chats,
    reason: "14d " + chats + " chats",
    openIssues: issues,
    openPrs: prs,
    staleDays: staleDays,
    chats14d: chats
  };
}

function buildProjectRows(projects, pulse) {
  if (!projects || !projects.length) return [];
  var summaries = (pulse && pulse.project_summaries) ? pulse.project_summaries : {};
  var openPrItems = (pulse && pulse.open_prs) ? pulse.open_prs : [];
  var prByProject = {};
  for (var i = 0; i < openPrItems.length; i++) {
    var pid = openPrItems[i] && openPrItems[i].project_id;
    if (pid) prByProject[pid] = (prByProject[pid] || 0) + 1;
  }

  var rows = [];
  for (var j = 0; j < projects.length; j++) {
    var p = projects[j];
    if (!p || p.status === "archived") continue;
    var sum = summaries[p.id] || null;
    var prs = Math.max(Number(prByProject[p.id] || 0), Number((sum && sum.open_prs_count) || 0));
    var issues = Number((sum && sum.open_issues_count) || 0);
    var chats14d = sumRecent14dChats(p);
    var health = computeProjectHealth(p, prs, issues, chats14d);
    rows.push({
      id: p.id,
      slug: p.slug || p.id,
      name: sanitizePlainText(p.name || p.slug || "Untitled", 48),
      status: p.status || "in_progress",
      localPath: p.local_path || "",
      githubRepo: p.github_repo || (sum && sum.github_repo) || "",
      githubStars: Math.max(0, Number((sum && sum.github_stars) || 0)),
      nextAction: sanitizePlainText(p.next_action || p.latest_handoff_summary || "", 120),
      percent: (sum && sum.percent !== undefined && sum.percent !== null && isFinite(Number(sum.percent))) ? Math.round(Number(sum.percent)) : null,
      subtitle: sanitizePlainText((sum && sum.latest_achievement && sum.latest_achievement.title) || p.next_action || p.latest_handoff_summary || p.github_repo || "", 64),
      stageLabel: (sum && sum.stage_label) ? sanitizePlainText(sum.stage_label, 16) : "",
      clientSources: Array.isArray(p.client_sources) ? p.client_sources.slice() : [],
      latestClientSource: p.latest_client_source || "",
      health: health
    });
  }

  rows.sort(function(a, b) {
    var ra = TONE_RANK[a.health.tone];
    var rb = TONE_RANK[b.health.tone];
    if (ra !== rb) return ra - rb;
    if (b.health.score !== a.health.score) return b.health.score - a.health.score;
    return String(a.name).localeCompare(String(b.name));
  });

  return rows;
}

function summarizeHealthCounts(rows) {
  var counts = { red: 0, yellow: 0, green: 0, total: 0, openPrs: 0, openIssues: 0 };
  if (!rows || !rows.length) return counts;
  for (var i = 0; i < rows.length; i++) {
    var h = rows[i].health;
    if (!h) continue;
    counts.total += 1;
    if (h.tone === "red") counts.red += 1;
    else if (h.tone === "yellow") counts.yellow += 1;
    else counts.green += 1;
    counts.openPrs += h.openPrs || 0;
    counts.openIssues += h.openIssues || 0;
  }
  return counts;
}

function filterProjectRows(rows, query, toneFilter, statusFilter) {
  if (!rows || !rows.length) return [];
  var q = String(query || "").trim().toLowerCase();
  var tone = String(toneFilter || "all");
  var st = String(statusFilter || "");
  var out = [];
  for (var i = 0; i < rows.length; i++) {
    var row = rows[i];
    if (tone !== "all" && row.health.tone !== tone) continue;
    if (st !== "" && row.status !== st) continue;
    if (q !== "") {
      var hay = (row.name + " " + row.slug + " " + row.nextAction + " " + row.githubRepo).toLowerCase();
      if (hay.indexOf(q) === -1) continue;
    }
    out.push(row);
  }
  return out;
}

function nextProjectStatus(status) {
  if (status === "incubating") return "in_progress";
  if (status === "in_progress") return "completed";
  return "in_progress";
}

function statusLabel(status) {
  if (status === "incubating") return "Todo";
  if (status === "completed") return "Done";
  if (status === "paused") return "Paused";
  return "Active";
}

var BASELINE_CLIENTS = ["antigravity", "codex", "claude", "t3"];
var CLIENT_DISPLAY_NAMES = {
  codex: "Codex",
  antigravity: "Antigravity",
  claude: "Claude",
  t3: "T3",
  chatgpt: "ChatGPT",
  opencode: "OpenCode"
};
var CLIENT_BRAND_COLORS = {
  antigravity: "#3B82F6",
  codex: "#10B981",
  claude: "#F97316",
  t3: "#A855F7"
};

function sanitizePlainText(raw, maxLen) {
  var s = String(raw === undefined || raw === null ? "" : raw)
    .replace(/[\r\n\t]+/g, " ")
    .replace(/[<>]/g, "")
    .trim();
  if (maxLen && s.length > maxLen) {
    return s.slice(0, Math.max(1, maxLen - 1)) + "…";
  }
  return s;
}

function normalizeClientId(raw) {
  var s = String(raw || "").trim().toLowerCase();
  if (!s) return "";
  if (s === "claude_code") return "claude";
  if (s === "gemini") return "antigravity";
  return s;
}

function evalCubicBezier(p0, cp1, cp2, p3, t) {
  var u = 1 - t;
  var tt = t * t;
  var uu = u * u;
  var uuu = uu * u;
  var ttt = tt * t;
  return {
    x: uuu * p0.x + 3 * uu * t * cp1.x + 3 * u * tt * cp2.x + ttt * p3.x,
    y: uuu * p0.y + 3 * uu * t * cp1.y + 3 * u * tt * cp2.y + ttt * p3.y
  };
}

function buildFlowGraph(projects, pulse, analytics, discoveredClients, maxProjects, toneFilter, statusFilter, showAllClients) {
  var limit = Math.max(1, Number(maxProjects || 5));
  var allRows = buildProjectRows(projects, pulse);
  var filterTone = String(toneFilter || "all");
  var filterStatus = String(statusFilter || "");
  var hasActiveFilter = filterTone !== "all" || filterStatus !== "";
  var filteredRows = !hasActiveFilter ? allRows : filterProjectRows(allRows, "", filterTone, filterStatus);
  var visProjects = filteredRows.slice(0, limit);
  var counts = summarizeHealthCounts(allRows);

  var rawInbox = analytics && analytics.inbox_ideas !== undefined
    ? analytics.inbox_ideas
    : (analytics && analytics.total_ideas);
  var statusCounts = {
    ideas: Math.max(0, Number(rawInbox || 0)),
    incubating: 0,
    inProgress: 0,
    completed: 0
  };
  for (var si0 = 0; si0 < allRows.length; si0++) {
    var st = allRows[si0].status;
    if (st === "incubating") statusCounts.incubating += 1;
    else if (st === "completed") statusCounts.completed += 1;
    else statusCounts.inProgress += 1;
  }

  var sessionMap = {};
  var rawClientRows = [];
  if (analytics) {
    if (Array.isArray(analytics.client_activity_14d) && analytics.client_activity_14d.length > 0) {
      rawClientRows = analytics.client_activity_14d;
    } else if (Array.isArray(analytics.client_activity) && analytics.client_activity.length > 0) {
      rawClientRows = analytics.client_activity;
    } else if (Array.isArray(analytics.by_client)) {
      rawClientRows = analytics.by_client;
    }
  }
  for (var i = 0; i < rawClientRows.length; i++) {
    var row = rawClientRows[i];
    if (!row) continue;
    var cid = normalizeClientId(row.client_source || row.client);
    if (!cid || cid === "cindy" || cid === "manual") continue;
    var val = Number(row.sessions || 0) > 0 ? Number(row.sessions || 0) : Number(row.total || 0);
    if (isFinite(val) && val > 0) {
      sessionMap[cid] = (sessionMap[cid] || 0) + val;
    }
  }

  var projectCountByClient = {};
  for (var prc = 0; prc < allRows.length; prc++) {
    var pRow = allRows[prc];
    var pSrcs = Array.isArray(pRow.clientSources) ? pRow.clientSources.slice() : [];
    if (pRow.latestClientSource) pSrcs.push(pRow.latestClientSource);
    var pSeen = {};
    for (var psi = 0; psi < pSrcs.length; psi++) {
      var pcid = normalizeClientId(pSrcs[psi]);
      if (pcid && !pSeen[pcid]) {
        pSeen[pcid] = true;
        projectCountByClient[pcid] = (projectCountByClient[pcid] || 0) + 1;
      }
    }
  }

  var detectedMap = {};
  var modelCountMap = {};
  var disc = Array.isArray(discoveredClients) ? discoveredClients : [];
  for (var j = 0; j < disc.length; j++) {
    var dc = disc[j];
    if (!dc || !dc.clientId) continue;
    var dcid = normalizeClientId(dc.clientId);
    if (!dcid) continue;
    var mCount = Array.isArray(dc.discoveredModels) ? dc.discoveredModels.length : 0;
    modelCountMap[dcid] = mCount;
    if (dc.installed || dc.detected || mCount > 0) {
      detectedMap[dcid] = true;
    }
  }

  var baselineRank = {};
  var clientIdSet = {};
  for (var b = 0; b < BASELINE_CLIENTS.length; b++) {
    baselineRank[BASELINE_CLIENTS[b]] = b;
    clientIdSet[BASELINE_CLIENTS[b]] = true;
  }
  for (var sKey in sessionMap) {
    if (Object.prototype.hasOwnProperty.call(sessionMap, sKey)) clientIdSet[sKey] = true;
  }
  for (var dKey in detectedMap) {
    if (Object.prototype.hasOwnProperty.call(detectedMap, dKey)) clientIdSet[dKey] = true;
  }

  var clientList = [];
  var clientById = {};
  var dynamicRows = (analytics && Array.isArray(analytics.dynamic_client_activity_14d))
    ? analytics.dynamic_client_activity_14d
    : [];

  if (dynamicRows.length > 0) {
    for (var di = 0; di < dynamicRows.length; di++) {
      var dr = dynamicRows[di];
      if (!dr || !dr.client_id) continue;
      var dcid = normalizeClientId(dr.client_id);
      if (!dcid || dcid === "cindy" || dcid === "manual" || clientById[dcid]) continue;
      var dynSess = Number(dr.sessions || 0) > 0 ? Number(dr.sessions || 0) : Number(dr.total || 0);
      var dynObj = {
        id: dcid,
        label: CLIENT_DISPLAY_NAMES[dcid] || sanitizePlainText(dr.display_name || dr.client_id, 16),
        color: dr.color_hint || CLIENT_BRAND_COLORS[dcid] || "#7AA2F7",
        sessions: Math.max(0, dynSess),
        projectCount: Math.max(Number(dr.project_count || 0), projectCountByClient[dcid] || 0),
        modelCount: modelCountMap[dcid] || 0,
        detected: !!dr.detected || !!detectedMap[dcid],
        isCustom: !!dr.is_custom,
        _baseOrder: baselineRank[dcid] !== undefined ? baselineRank[dcid] : 99
      };
      clientById[dcid] = dynObj;
      clientList.push(dynObj);
    }
  } else {
    for (var key in clientIdSet) {
      if (!Object.prototype.hasOwnProperty.call(clientIdSet, key)) continue;
      if (key === "ecpa_kernel" || key.indexOf("ecpa_oauth:") === 0 || key.indexOf("local:") === 0) continue;
      clientList.push({
        id: key,
        label: CLIENT_DISPLAY_NAMES[key] || sanitizePlainText(key, 16),
        color: CLIENT_BRAND_COLORS[key] || "#7AA2F7",
        sessions: sessionMap[key] || 0,
        projectCount: projectCountByClient[key] || 0,
        modelCount: modelCountMap[key] || 0,
        detected: !!detectedMap[key],
        isCustom: false,
        _baseOrder: baselineRank[key] !== undefined ? baselineRank[key] : 99
      });
    }
  }

  clientList.sort(function(a, b) {
    var aAct = a.sessions > 0 ? 1 : 0;
    var bAct = b.sessions > 0 ? 1 : 0;
    if (bAct !== aAct) return bAct - aAct;
    if (b.sessions !== a.sessions) return b.sessions - a.sessions;
    if (a._baseOrder !== b._baseOrder) return a._baseOrder - b._baseOrder;
    if (b.detected !== a.detected) return (b.detected ? 1 : 0) - (a.detected ? 1 : 0);
    return b.modelCount - a.modelCount;
  });
  var activeOnly = [];
  var detectedOnly = [];
  for (var ci0 = 0; ci0 < clientList.length; ci0++) {
    if (clientList[ci0].sessions > 0) activeOnly.push(clientList[ci0]);
    if (clientList[ci0].detected) detectedOnly.push(clientList[ci0]);
  }
  var defaultClients = activeOnly.length > 0
    ? activeOnly
    : (detectedOnly.length > 0 ? detectedOnly : clientList.slice(0, Math.min(3, clientList.length)));
  var visibleSource = showAllClients ? clientList : defaultClients;
  var clients = [];
  for (var cf = 0; cf < visibleSource.length; cf++) {
    var item = visibleSource[cf];
    clients.push({
      id: item.id,
      label: item.label,
      color: item.color,
      sessions: item.sessions,
      projectCount: item.projectCount,
      modelCount: item.modelCount,
      detected: item.detected,
      isCustom: !!item.isCustom
    });
  }
  var totalClientsCount = clientList.length;
  var hiddenClientsCount = Math.max(0, clientList.length - defaultClients.length);
  var activeClientIds = {};
  var topClientId = clients.length > 0 ? clients[0].id : "codex";
  var topSessions = -1;
  var activeClientCount = 0;
  for (var ci = 0; ci < clients.length; ci++) {
    activeClientIds[clients[ci].id] = true;
    if (clients[ci].sessions > topSessions) {
      topSessions = clients[ci].sessions;
      topClientId = clients[ci].id;
    }
    if (clients[ci].sessions > 0 || clients[ci].detected) activeClientCount += 1;
  }

  var stats = (pulse && pulse.stats) ? pulse.stats : {};
  var merged14d = Math.max(0, Number(stats.merged_prs_14d || 0));
  var releases14d = Math.max(0, Number(stats.releases_14d || 0));
  var milestones14d = Math.max(0, Number(stats.milestones_done_14d || 0));
  var shippedTotal = merged14d + releases14d + milestones14d;

  var openPrItems = (pulse && Array.isArray(pulse.open_prs)) ? pulse.open_prs : [];
  var firstPr = openPrItems.length > 0 ? openPrItems[0] : null;
  var firstPrTitle = firstPr ? ((firstPr.item && firstPr.item.title) || firstPr.title || "") : "";
  var openPrLine = firstPr
    ? sanitizePlainText((firstPr.project_name ? firstPr.project_name + " · " : "") + firstPrTitle, 36)
    : "";
  var openPrSubtitle = firstPr ? openPrLine : "No open PRs";

  var thirdOutput = counts.red > 0
    ? {
        id: "alert",
        kind: "alert",
        label: "Attention",
        value: counts.red,
        color: "#EF4444",
        tone: "red",
        subtitle: "Issues or ≥10d idle",
        meta: {}
      }
    : {
        id: "alert",
        kind: "ideas",
        label: "Open Ideas",
        value: statusCounts.ideas,
        color: "#A855F7",
        tone: "green",
        subtitle: "No stalls · " + statusCounts.completed + " done",
        meta: { completed: statusCounts.completed }
      };

  var outputs = [
    {
      id: "open_pr",
      kind: "open_pr",
      label: "Open PRs",
      value: counts.openPrs,
      color: counts.openPrs > 0 ? "#F59E0B" : "#10B981",
      tone: counts.openPrs > 0 ? "yellow" : "green",
      subtitle: openPrSubtitle,
      meta: { hasPr: !!firstPr, prLine: openPrLine }
    },
    {
      id: "shipped",
      kind: "shipped",
      label: "14d Shipped",
      value: shippedTotal,
      color: "#7AA2F7",
      tone: "green",
      subtitle: "Merged " + merged14d + " · Rel " + releases14d + " · MS " + milestones14d,
      meta: { merged14d: merged14d, releases14d: releases14d, milestones14d: milestones14d }
    },
    thirdOutput
  ];

  var edges = [];
  var projectNodes = [];

  if (visProjects.length > 0) {
    for (var pi = 0; pi < visProjects.length; pi++) {
      var pr = visProjects[pi];
      projectNodes.push(pr);

      var linked = [];
      var seenLinked = {};
      var srcs = Array.isArray(pr.clientSources) ? pr.clientSources.slice() : [];
      if (pr.latestClientSource) srcs.push(pr.latestClientSource);
      for (var si = 0; si < srcs.length; si++) {
        var norm = normalizeClientId(srcs[si]);
        if (norm && activeClientIds[norm] && !seenLinked[norm]) {
          seenLinked[norm] = true;
          linked.push(norm);
        }
      }
      var inferred = linked.length === 0;
      if (inferred) linked.push(topClientId);

      for (var li = 0; li < linked.length; li++) {
        var fromClient = linked[li];
        edges.push({
          id: "cp:" + fromClient + "->" + pr.id,
          kind: "client-project",
          fromId: fromClient,
          toId: pr.id,
          color: pr.health.color,
          lineWidth: inferred ? 1.35 : 2.0,
          baseAlpha: inferred ? 0.52 : 0.78,
          dashed: inferred,
          animated: true
        });
      }

      var targetOut = pr.health.tone === "red"
        ? "alert"
        : (pr.health.tone === "yellow" ? "open_pr" : "shipped");
      edges.push({
        id: "po:" + pr.id + "->" + targetOut,
        kind: "project-output",
        fromId: pr.id,
        toId: targetOut,
        color: pr.health.color,
        lineWidth: pr.health.tone === "green" ? 1.8 : 2.1,
        baseAlpha: 0.82,
        dashed: false,
        animated: true
      });
      if (pr.health.tone === "yellow" && shippedTotal > 0) {
        edges.push({
          id: "po:" + pr.id + "->shipped",
          kind: "project-output",
          fromId: pr.id,
          toId: "shipped",
          color: "#10B981",
          lineWidth: 1.4,
          baseAlpha: 0.45,
          dashed: true,
          animated: true
        });
      }
    }
  } else {
    projectNodes.push({
      id: "__scan__",
      name: !hasActiveFilter ? "Scan local projects" : "No projects in filter",
      subtitle: !hasActiveFilter ? "Click to scan local AI workspace repos" : "Switch filter chips above to view others",
      percent: null,
      isPlaceholder: !hasActiveFilter,
      placeholderKind: !hasActiveFilter ? "scan" : "filter",
      health: {
        tone: "yellow",
        color: "#7AA2F7",
        reason: !hasActiveFilter ? "Click Scan" : "Empty",
        openPrs: 0,
        openIssues: 0,
        chats14d: 0
      }
    });
    var sampleCount = Math.min(3, clients.length);
    for (var sci = 0; sci < sampleCount; sci++) {
      edges.push({
        id: "cp:" + clients[sci].id + "->__scan__",
        kind: "client-project",
        fromId: clients[sci].id,
        toId: "__scan__",
        color: "#7AA2F7",
        lineWidth: 1.4,
        baseAlpha: 0.46,
        dashed: true,
        animated: true
      });
    }
    edges.push({
      id: "po:__scan__->shipped",
      kind: "project-output",
      fromId: "__scan__",
      toId: "shipped",
      color: "#10B981",
      lineWidth: 1.5,
      baseAlpha: 0.55,
      dashed: true,
      animated: true
    });
  }

  return {
    clients: clients,
    totalClientsCount: totalClientsCount,
    hiddenClientsCount: hiddenClientsCount,
    projects: projectNodes,
    outputs: outputs,
    edges: edges,
    statusCounts: statusCounts,
    totalProjects: allRows.length,
    activeClientCount: activeClientCount,
    openPrs: counts.openPrs,
    shippedTotal: shippedTotal,
    alertCount: counts.red
  };
}

function computeHighlightSets(edges, activeKind, activeId) {
  var out = {
    filtering: false,
    activeEdges: {},
    activeClients: {},
    activeProjects: {},
    activeOutputs: {}
  };
  if (!activeKind || !activeId || !Array.isArray(edges)) return out;
  out.filtering = true;
  if (activeKind === "client") out.activeClients[activeId] = true;
  if (activeKind === "project") out.activeProjects[activeId] = true;
  if (activeKind === "output") out.activeOutputs[activeId] = true;

  for (var i = 0; i < edges.length; i++) {
    var e = edges[i];
    if (!e) continue;
    var match = false;
    if (activeKind === "client" && e.kind === "client-project" && e.fromId === activeId) {
      match = true;
      out.activeProjects[e.toId] = true;
    } else if (activeKind === "project") {
      if (e.kind === "client-project" && e.toId === activeId) {
        match = true;
        out.activeClients[e.fromId] = true;
      } else if (e.kind === "project-output" && e.fromId === activeId) {
        match = true;
        out.activeOutputs[e.toId] = true;
      }
    } else if (activeKind === "output" && e.kind === "project-output" && e.toId === activeId) {
      match = true;
      out.activeProjects[e.fromId] = true;
    }
    if (match) out.activeEdges[e.id] = true;
  }
  return out;
}

function parseSseEvent(eventName, dataJson) {
  var name = sanitizePlainText(eventName || "event", 32);
  var payload = {};
  if (dataJson && String(dataJson).length <= 4096) {
    try {
      payload = JSON.parse(String(dataJson)) || {};
    } catch (_e) {
      payload = {};
    }
  }
  if (name === "session_indexed" || name === "session_reply_detected") {
    return {
      kind: "session",
      src: sanitizePlainText(payload.client_source || payload.client || "agent", 18),
      pid: sanitizePlainText(payload.project_id || "", 24),
      changes: 0,
      detail: "",
      rawName: name
    };
  }
  if (name === "watcher_synced") {
    return {
      kind: "watcher",
      src: "",
      pid: "",
      changes: Math.max(0, Number(payload.changes || 0)),
      detail: "",
      rawName: name
    };
  }
  if (name === "workflow_updated") {
    return {
      kind: "workflow",
      src: "",
      pid: "",
      changes: 0,
      detail: sanitizePlainText(payload.action || payload.workflow_id || "updated", 28),
      rawName: name
    };
  }
  if (name === "project_updated") {
    return {
      kind: "project",
      src: "",
      pid: sanitizePlainText(payload.project_id || "updated", 28),
      changes: 0,
      detail: "",
      rawName: name
    };
  }
  if (name === "idea_created") {
    return { kind: "idea", src: "", pid: "", changes: 0, detail: "", rawName: name };
  }
  if (name === "sync_completed") {
    return { kind: "sync", src: "", pid: "", changes: 0, detail: "", rawName: name };
  }
  if (name === "theme_changed") {
    return {
      kind: "theme",
      src: "",
      pid: "",
      changes: 0,
      detail: sanitizePlainText(payload.theme_name || "updated", 20),
      rawName: name
    };
  }
  return { kind: "generic", src: "", pid: "", changes: 0, detail: "", rawName: name };
}

function formatSseEventLine(eventName, dataJson) {
  var ev = parseSseEvent(eventName, dataJson);
  if (ev.kind === "session") {
    return "Live: " + ev.src + (ev.pid ? " · " + ev.pid : " · active session");
  }
  if (ev.kind === "watcher") {
    return "Live: watcher synced" + (ev.changes > 0 ? " (" + ev.changes + ")" : "");
  }
  if (ev.kind === "workflow") {
    return "Live: workflow " + ev.detail;
  }
  if (ev.kind === "project") {
    return "Live: project " + ev.pid;
  }
  if (ev.kind === "idea") {
    return "Live: new idea captured";
  }
  if (ev.kind === "sync") {
    return "Live: client sync completed";
  }
  if (ev.kind === "theme") {
    return "Live: Omarchy theme " + ev.detail;
  }
  return "Live: " + ev.rawName;
}

function describeDecisionsProvider(settings) {
  var configured = !!(settings && settings.decisions_api_key_configured);
  var rawUrl = (settings && typeof settings.decisions_api_url === "string" && settings.decisions_api_url.trim())
    ? settings.decisions_api_url.trim()
    : "https://generativelanguage.googleapis.com/v1beta/decisions";
  var hostMatch = rawUrl.match(/^https?:\/\/([^\/?#]+)/i);
  var host = sanitizePlainText(hostMatch ? hostMatch[1] : rawUrl, 64);
  var model = sanitizePlainText(
    (settings && typeof settings.decisions_model === "string" && settings.decisions_model.trim())
      ? settings.decisions_model.trim()
      : "gemini-decision-1",
    48
  );
  return {
    configured: configured,
    host: host,
    model: model,
    label: host + " (" + model + ")"
  };
}
