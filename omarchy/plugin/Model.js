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

  if (issues > 0 || staleDays >= 10) {
    var severity = issues * 3 + Math.max(0, staleDays - 9);
    var rIdx = severity <= 2 ? 0 : severity <= 5 ? 1 : severity <= 10 ? 2 : severity <= 18 ? 3 : 4;
    var rParts = [];
    if (issues > 0) rParts.push("Issue " + issues);
    if (staleDays >= 10) rParts.push(staleDays + "d idle");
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
      name: p.name || p.slug || "Untitled",
      status: p.status || "in_progress",
      localPath: p.local_path || "",
      githubRepo: p.github_repo || (sum && sum.github_repo) || "",
      nextAction: p.next_action || p.latest_handoff_summary || "",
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

function filterProjectRows(rows, query, toneFilter) {
  if (!rows || !rows.length) return [];
  var q = String(query || "").trim().toLowerCase();
  var tone = String(toneFilter || "all");
  var out = [];
  for (var i = 0; i < rows.length; i++) {
    var row = rows[i];
    if (tone !== "all" && row.health.tone !== tone) continue;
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
