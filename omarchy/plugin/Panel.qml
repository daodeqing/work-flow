import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// Omarchy Quattro native bar-widget & popup panel for Work Flow.
// Shows compact Red/Yellow/Green AI project health counts in the top bar and
// opens a keyboard-friendly KeyboardPanel for quick terminal launch, handoff
// capsule copy, status toggling, inline idea capture, and WebApp handoff.
Panel {
  id: root
  moduleName: "daodeqing.work-flow"
  ipcTarget: "daodeqing.work-flow"
  manageIpc: false

  implicitWidth: pillButton.implicitWidth
  implicitHeight: pillButton.implicitHeight

  readonly property string hubUrl: String(setting("hubUrl", "http://127.0.0.1:18420")).replace(/\/+$/, "")
  readonly property int refreshIntervalSec: Math.max(10, Math.min(300, Number(setting("refreshIntervalSec", 30))))
  readonly property bool showGreenCount: setting("showGreenCount", true) !== false

  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }

  readonly property color foreground: bar ? bar.foreground : Commons.Color.foreground
  readonly property color dim: Qt.darker(foreground, 1.5)
  readonly property color surface: Commons.Color.popups.background
  readonly property color accent: Commons.Color.accent
  readonly property color borderCol: Commons.Color.popups.border
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family

  property bool hubOnline: false
  property bool loading: false
  property bool discoveringProjects: false
  property var projectRows: []
  property var lastProjectsRaw: []
  property var lastPulseRaw: null
  property var analyticsData: null
  property var discoveredClientsData: []
  property var summary: ({ red: 0, yellow: 0, green: 0, total: 0, openPrs: 0, openIssues: 0 })
  property var flowGraph: Model.buildFlowGraph([], null, null, [], 5, "all")
  property real flowPhase: 0.0
  property real pulseBoost: 0.0
  property string toneFilter: "all"
  property string statusFilter: ""
  property string activeView: "flow"
  property var ideasList: []
  property bool loadingIdeas: false
  property string expandedProjectId: ""
  property string hoverKind: ""
  property string hoverNodeId: ""
  property string pendingSseEvent: ""
  property var lastSseEvent: null
  property bool livePulseActive: false
  property string ideaDraft: ""
  property bool quickIdeaExternalAi: false
  property var decisionsProvider: Model.describeDecisionsProvider(null)
  property string feedbackText: ""
  property bool feedbackError: false
  property bool showAllClients: false

  readonly property var visibleRows: Model.filterProjectRows(projectRows, "", toneFilter, statusFilter)
  readonly property var selectedProjectRow: {
    if (!expandedProjectId) return null
    for (var i = 0; i < projectRows.length; i++) {
      if (projectRows[i].id === expandedProjectId) return projectRows[i]
    }
    return null
  }
  readonly property string activeTraceKind: hoverKind || (expandedProjectId ? "project" : "")
  readonly property string activeTraceId: hoverNodeId || expandedProjectId
  readonly property var flowHighlight: Model.computeHighlightSets(flowGraph.edges, activeTraceKind, activeTraceId)
  readonly property bool validHubHttpUrl: /^https?:\/\/[^\s]+$/.test(hubUrl)

  onToneFilterChanged: rebuildFlowGraph(lastProjectsRaw, lastPulseRaw)
  onStatusFilterChanged: rebuildFlowGraph(lastProjectsRaw, lastPulseRaw)
  onShowAllClientsChanged: rebuildFlowGraph(lastProjectsRaw, lastPulseRaw)

  function showFeedback(text, isError) {
    feedbackText = text
    feedbackError = !!isError
    feedbackClearTimer.restart()
  }

  function rebuildFlowGraph(projectsRaw, pulseRaw) {
    flowGraph = Model.buildFlowGraph(
      projectsRaw || [],
      pulseRaw || null,
      analyticsData,
      discoveredClientsData,
      5,
      toneFilter,
      statusFilter,
      showAllClients
    )
    if (flowCanvas) flowCanvas.requestPaint()
  }

  function fetchIdeas() {
    loadingIdeas = true
    httpJson("GET", "/api/v1/ideas?limit=24", null, function(err, list) {
      loadingIdeas = false
      if (err || !Array.isArray(list)) return
      var active = []
      for (var i = 0; i < list.length; i++) {
        if (list[i] && list[i].status !== "archived") {
          active.push(list[i])
        }
      }
      ideasList = active
    })
  }

  function toggleIdeasView() {
    if (activeView === "ideas") {
      activeView = "flow"
      if (flowCanvas) flowCanvas.requestPaint()
    } else {
      activeView = "ideas"
      expandedProjectId = ""
      fetchIdeas()
    }
  }

  function resetToDefaultView() {
    var needsRepaint = activeView !== "flow" || toneFilter !== "all" || statusFilter !== "" || expandedProjectId !== "" || showAllClients
    activeView = "flow"
    toneFilter = "all"
    statusFilter = ""
    expandedProjectId = ""
    showAllClients = false
    hoverKind = ""
    hoverNodeId = ""
    if (needsRepaint && flowCanvas) flowCanvas.requestPaint()
  }

  function incubateIdea(idea) {
    if (!idea || !idea.id) return
    httpJson("POST", "/api/v1/ideas/" + encodeURIComponent(idea.id) + "/incubate", {}, function(err) {
      if (err) {
        showFeedback(strings.t("ideas.actionFailed").arg(err), true)
        return
      }
      showFeedback(strings.t("ideas.incubated"), false)
      fetchIdeas()
      refreshAll()
    })
  }

  function archiveIdea(idea) {
    if (!idea || !idea.id) return
    httpJson("PATCH", "/api/v1/ideas/" + encodeURIComponent(idea.id), { status: "archived" }, function(err) {
      if (err) {
        showFeedback(strings.t("ideas.actionFailed").arg(err), true)
        return
      }
      showFeedback(strings.t("ideas.archived"), false)
      fetchIdeas()
      refreshAll()
    })
  }

  function fn(val) {
    return Commons.I18n.formatNumber(Number(val || 0))
  }

  function formatHealthReason(health) {
    if (!health) return ""
    if (health.tone === "red") {
      if (health.openIssues > 0 && health.staleDays >= 10) {
        return strings.t("health.issueIdle").arg(fn(health.openIssues)).arg(fn(health.staleDays))
      }
      if (health.openIssues > 0) {
        return strings.t("badge.issue").arg(fn(health.openIssues))
      }
      return strings.t("health.idle").arg(fn(health.staleDays))
    }
    if (health.tone === "yellow") {
      return strings.t("health.prChats").arg(fn(health.openPrs)).arg(fn(health.chats14d))
    }
    return strings.tn("project.chats14d", Number(health.chats14d || 0)).arg(fn(health.chats14d))
  }

  function formatProjectTitle(proj) {
    if (!proj) return ""
    if (proj.placeholderKind === "scan") return strings.t("empty.scanTitle")
    if (proj.placeholderKind === "filter") return strings.t("empty.filterTitle")
    return proj.name || ""
  }

  function formatProjectSubtitle(proj) {
    if (!proj) return ""
    if (proj.placeholderKind === "scan") return strings.t("empty.scanSub")
    if (proj.placeholderKind === "filter") return strings.t("empty.filterSub")
    return proj.subtitle || formatHealthReason(proj.health)
  }

  function formatProjectActivity(proj) {
    if (!proj) return ""
    if (proj.placeholderKind === "scan") return strings.t("empty.scanReason")
    if (proj.placeholderKind === "filter") return strings.t("empty.filterReason")
    if (!proj.health) return ""
    if (proj.health.tone === "red") return formatHealthReason(proj.health)
    return strings.tn("project.chats14d", Number(proj.health.chats14d || 0)).arg(fn(proj.health.chats14d))
  }

  function formatOutputLabel(out) {
    if (!out) return ""
    var kind = out.kind || out.id
    if (kind === "open_pr") return strings.t("output.openPr.label")
    if (kind === "shipped") return strings.t("output.shipped.label")
    if (kind === "alert") return strings.t("output.alert.label")
    if (kind === "ideas") return strings.t("output.ideas.label")
    return out.label || ""
  }

  function formatOutputSubtitle(out) {
    if (!out) return ""
    var kind = out.kind || out.id
    var meta = out.meta || {}
    if (kind === "open_pr") {
      return (meta.hasPr && meta.prLine) ? meta.prLine : strings.t("output.openPr.empty")
    }
    if (kind === "shipped") {
      var shipParts = []
      if (Number(meta.merged14d || 0) > 0) shipParts.push(strings.t("output.shipped.merged").arg(fn(meta.merged14d)))
      if (Number(meta.releases14d || 0) > 0) shipParts.push(strings.t("output.shipped.rel").arg(fn(meta.releases14d)))
      if (Number(meta.milestones14d || 0) > 0) shipParts.push(strings.t("output.shipped.ms").arg(fn(meta.milestones14d)))
      return shipParts.join(" · ")
    }
    if (kind === "alert") {
      return strings.t("output.alert.sub")
    }
    if (kind === "ideas") {
      return Number(meta.completed || 0) > 0
        ? strings.t("output.ideas.sub").arg(fn(meta.completed))
        : ""
    }
    return out.subtitle || ""
  }

  function formatProjectStatus(status) {
    if (status === "incubating") return strings.t("projStatus.incubating")
    if (status === "completed") return strings.t("projStatus.completed")
    if (status === "paused") return strings.t("projStatus.paused")
    return strings.t("projStatus.in_progress")
  }

  function formatSseEvent(ev) {
    if (!ev) return ""
    if (ev.kind === "session") {
      return ev.pid
        ? strings.t("sse.session").arg(ev.src).arg(ev.pid)
        : strings.t("sse.sessionActive").arg(ev.src)
    }
    if (ev.kind === "watcher") {
      return ev.changes > 0
        ? strings.t("sse.watcherChanges").arg(fn(ev.changes))
        : strings.t("sse.watcher")
    }
    if (ev.kind === "workflow") return strings.t("sse.workflow").arg(ev.detail)
    if (ev.kind === "project") return strings.t("sse.project").arg(ev.pid)
    if (ev.kind === "idea") return strings.t("sse.idea")
    if (ev.kind === "sync") return strings.t("sse.sync")
    if (ev.kind === "theme") return strings.t("sse.theme").arg(ev.detail)
    return strings.t("sse.generic").arg(ev.rawName || "event")
  }

  function handleSseEvent(eventName, rawData) {
    lastSseEvent = Model.parseSseEvent(eventName, rawData)
    livePulseActive = true
    pulseBoost = 1.0
    ssePulseResetTimer.restart()
    sseRefreshDebounceTimer.restart()
    if (flowCanvas && root.opened) flowCanvas.requestPaint()
  }

  function activeReadoutText() {
    if (hoverKind === "client" && hoverNodeId) {
      var cl = flowGraph.clients || []
      for (var i = 0; i < cl.length; i++) {
        if (cl[i].id === hoverNodeId) {
          return strings.t("readout.client")
            .arg(cl[i].label)
            .arg(fn(cl[i].sessions))
            .arg(fn(cl[i].modelCount))
        }
      }
    }
    if ((hoverKind === "project" || expandedProjectId) && (hoverNodeId || expandedProjectId)) {
      var pid = hoverNodeId || expandedProjectId
      var ps = flowGraph.projects || []
      for (var j = 0; j < ps.length; j++) {
        if (ps[j].id === pid) {
          return formatProjectTitle(ps[j]) + " · " + formatHealthReason(ps[j].health)
        }
      }
    }
    if (hoverKind === "output" && hoverNodeId) {
      var os = flowGraph.outputs || []
      for (var k = 0; k < os.length; k++) {
        if (os[k].id === hoverNodeId) {
          return strings.t("readout.output")
            .arg(formatOutputLabel(os[k]))
            .arg(fn(os[k].value))
        }
      }
    }
    if (lastSseEvent) return formatSseEvent(lastSseEvent)
    return flowGraph.projects && flowGraph.projects.length > 0 && !flowGraph.projects[0].isPlaceholder
      ? strings.t("readout.default")
      : strings.t("readout.empty")
  }

  function httpJson(method, path, bodyObj, callback) {
    if (!validHubHttpUrl) {
      callback("Invalid hub URL", null)
      return
    }
    var xhr = new XMLHttpRequest()
    xhr.open(method, hubUrl + path)
    xhr.setRequestHeader("Accept", "application/json")
    if (bodyObj !== null && bodyObj !== undefined) {
      xhr.setRequestHeader("Content-Type", "application/json")
    }
    xhr.onreadystatechange = function() {
      if (xhr.readyState !== XMLHttpRequest.DONE) return
      var raw = String(xhr.responseText || "")
      if (raw.length > 2 * 1024 * 1024) {
        callback("Response too large", null)
        return
      }
      if (xhr.status >= 200 && xhr.status < 300) {
        var parsed = null
        try { parsed = JSON.parse(raw || "null") } catch (e) { parsed = null }
        callback(null, parsed)
      } else {
        callback("HTTP " + xhr.status, null)
      }
    }
    try {
      xhr.send(bodyObj !== null && bodyObj !== undefined ? JSON.stringify(bodyObj) : null)
    } catch (e) {
      callback(String(e), null)
    }
  }

  function refreshAll(forceGitHub) {
    if (loading) return
    loading = true
    var pulseUrl = forceGitHub === true
      ? "/api/v1/achievements/recent?days=14&limit=18&refresh=true"
      : "/api/v1/achievements/recent?days=14&limit=18"
    httpJson("GET", "/api/v1/projects", null, function(err, projects) {
      if (err || !projects) {
        hubOnline = false
        loading = false
        return
      }
      hubOnline = true
      var pending = 4
      var latestPulse = null
      var finishOne = function() {
        pending -= 1
        if (pending > 0) return
        lastProjectsRaw = projects
        lastPulseRaw = latestPulse
        projectRows = Model.buildProjectRows(projects, latestPulse)
        summary = Model.summarizeHealthCounts(projectRows)
        rebuildFlowGraph(projects, latestPulse)
        loading = false
      }
      httpJson("GET", pulseUrl, null, function(_pErr, pulse) {
        latestPulse = pulse || null
        finishOne()
      })
      httpJson("GET", "/api/v1/analytics/global?window_days=30", null, function(aErr, analytics) {
        if (!aErr && analytics) analyticsData = analytics
        finishOne()
      })
      httpJson("GET", "/api/v1/workflows/clients/discover", null, function(cErr, clientsRes) {
        if (!cErr && Array.isArray(clientsRes)) discoveredClientsData = clientsRes
        finishOne()
      })
      httpJson("GET", "/api/v1/settings", null, function(sErr, settingsRes) {
        if (!sErr && settingsRes) {
          decisionsProvider = Model.describeDecisionsProvider(settingsRes)
          if (!decisionsProvider.configured) quickIdeaExternalAi = false
        }
        finishOne()
      })
    })
  }

  function discoverAndImportProjects() {
    if (discoveringProjects) return
    discoveringProjects = true
    httpJson("GET", "/api/v1/projects/discover", null, function(err, res) {
      var candidates = (res && Array.isArray(res.projects)) ? res.projects : []
      var items = []
      for (var i = 0; i < candidates.length && items.length < 16; i++) {
        var c = candidates[i]
        if (!c || c.already_tracked || c.exists_on_disk === false || !c.root_path) continue
        items.push({
          root_path: c.root_path,
          name: c.name || null
        })
      }
      if (err || items.length === 0) {
        discoveringProjects = false
        showFeedback(err ? strings.t("feedback.discoverFailed").arg(err) : strings.t("feedback.noNewRepos"), !!err)
        if (!err) openWebApp()
        return
      }
      httpJson("POST", "/api/v1/projects/import", { import_all_new: false, items: items }, function(iErr, iRes) {
        discoveringProjects = false
        if (iErr) {
          showFeedback(strings.t("feedback.importFailed").arg(iErr), true)
          return
        }
        var count = (iRes && Array.isArray(iRes.imported)) ? iRes.imported.length : items.length
        showFeedback(strings.tn("feedback.imported", count).arg(fn(count)), false)
        refreshAll()
      })
    })
  }

  function submitQuickIdea() {
    var content = ideaDraft.trim()
    if (!content) return
    var useExternalAi = !!(quickIdeaExternalAi && decisionsProvider && decisionsProvider.configured)
    httpJson("POST", "/api/v1/ideas", {
      content: content,
      project_id: null,
      auto_match_project: useExternalAi,
      tags: []
    }, function(err, res) {
      if (err) {
        showFeedback(strings.t("feedback.ideaFailed").arg(err), true)
        return
      }
      ideaDraft = ""
      var matchedName = (res && typeof res.project_name === "string" && res.project_name.trim().length > 0)
        ? res.project_name.trim()
        : ""
      if (useExternalAi && matchedName) {
        showFeedback(strings.t("feedback.ideaMatched").arg(matchedName), false)
      } else {
        showFeedback(strings.t("feedback.ideaSaved"), false)
      }
      if (activeView === "ideas") fetchIdeas()
      refreshAll()
    })
  }

  function cycleProjectStatus(row) {
    if (!row || !row.id) return
    var nextStatus = Model.nextProjectStatus(row.status)
    httpJson("PATCH", "/api/v1/projects/" + encodeURIComponent(row.id), { status: nextStatus }, function(err) {
      if (err) {
        showFeedback(strings.t("feedback.statusFailed"), true)
        return
      }
      showFeedback(row.name + " -> " + formatProjectStatus(nextStatus), false)
      refreshAll()
    })
  }

  function copyCapsule(row) {
    if (!row || !row.id) return
    httpJson("GET", "/api/v1/projects/" + encodeURIComponent(row.id) + "/capsule", null, function(err, res) {
      if (err || !res || !res.capsule_text) {
        showFeedback(strings.t("feedback.capsuleFailed"), true)
        return
      }
      Quickshell.execDetached(["bash", "-c", "printf '%s' \"$1\" | wl-copy", "_", String(res.capsule_text)])
      showFeedback(strings.t("feedback.capsuleCopied").arg(fn(res.line_count || 0)), false)
    })
  }

  function openProjectTerminal(row) {
    if (!row || !row.localPath) {
      showFeedback(strings.t("feedback.noLocalPath").arg(row ? row.name : "project"), true)
      return
    }
    Quickshell.execDetached(["bash", "-c", "cd \"$1\" && omarchy-launch-terminal", "_", String(row.localPath)])
    root.close()
  }

  function openProjectGithub(row) {
    if (!row || !row.githubRepo) return
    var url = row.githubRepo.indexOf("http") === 0 ? row.githubRepo : ("https://github.com/" + row.githubRepo)
    if (!/^https?:\/\/[^\s]+$/.test(url)) return
    Quickshell.execDetached(["xdg-open", url])
    root.close()
  }

  function openWebApp() {
    if (!validHubHttpUrl) return
    var targetUrl = hubUrl + "/?surface=omarchy"
    Quickshell.execDetached([
      "bash", "-c",
      "if command -v omarchy-launch-or-focus-webapp >/dev/null 2>&1; then omarchy-launch-or-focus-webapp \"Work Flow\" \"$1\"; else xdg-open \"$1\"; fi",
      "_", targetUrl
    ])
    root.close()
  }

  function openOverlay(mode) {
    root.close()
    Quickshell.execDetached([
      "omarchy-shell", "shell", "toggle", "daodeqing.work-flow",
      JSON.stringify({ mode: mode || "idea" })
    ])
  }

  function startHubService() {
    Quickshell.execDetached(["systemctl", "--user", "start", "wp-hub.service"])
    showFeedback(strings.t("feedback.starting"), false)
    retryAfterStartTimer.restart()
  }

  function launchInstaller() {
    var script = Quickshell.env("HOME") + "/.config/omarchy/plugins/daodeqing.work-flow/scripts/install.sh"
    Quickshell.execDetached([
      "bash", "-c",
      "if command -v omarchy-launch-floating-terminal-with-presentation >/dev/null 2>&1; then omarchy-launch-floating-terminal-with-presentation bash \"$1\"; else omarchy-launch-terminal -e bash \"$1\"; fi",
      "_", script
    ])
    root.close()
  }

  Component.onCompleted: refreshAll()
  Component.onDestruction: sseProcess.running = false
  onOpenedChanged: {
    if (opened) {
      resetToDefaultView()
      refreshAll()
      if (flowCanvas) flowCanvas.requestPaint()
    } else {
      hoverKind = ""
      hoverNodeId = ""
      quickIdeaExternalAi = false
    }
  }

  Process {
    id: sseProcess
    running: root.hubOnline && root.validHubHttpUrl
    command: ["curl", "-sN", "--no-buffer", "--connect-timeout", "3", "-H", "Accept: text/event-stream", root.hubUrl + "/api/v1/events"]
    stdout: SplitParser {
      onRead: function(line) {
        var trimmed = String(line || "").trim()
        if (!trimmed || trimmed.indexOf(":") === 0) return
        if (trimmed.indexOf("event:") === 0) {
          root.pendingSseEvent = trimmed.slice(6).trim()
        } else if (trimmed.indexOf("data:") === 0) {
          var rawData = trimmed.slice(5).trim()
          var evName = root.pendingSseEvent || "event"
          root.pendingSseEvent = ""
          root.handleSseEvent(evName, rawData)
        }
      }
    }
    onExited: {
      if (root.hubOnline) sseReconnectTimer.restart()
    }
  }

  Timer {
    id: flowAnimTimer
    interval: 33
    repeat: true
    running: root.opened && root.hubOnline && root.activeView === "flow" && Style.duration(1) > 0 && (root.flowGraph.edges ? root.flowGraph.edges.length : 0) > 0
    onTriggered: {
      root.flowPhase = (root.flowPhase + 0.011) % 1.0
      if (root.pulseBoost > 0.0) {
        root.pulseBoost = Math.max(0.0, root.pulseBoost - 0.04)
      }
      if (flowCanvas) flowCanvas.requestPaint()
    }
  }

  Timer {
    id: sseReconnectTimer
    interval: 4000
    repeat: false
    onTriggered: {
      if (root.hubOnline && root.validHubHttpUrl && !sseProcess.running) {
        sseProcess.running = true
      }
    }
  }

  Timer {
    id: ssePulseResetTimer
    interval: 2200
    repeat: false
    onTriggered: root.livePulseActive = false
  }

  Timer {
    id: sseRefreshDebounceTimer
    interval: 600
    repeat: false
    onTriggered: root.refreshAll()
  }

  Timer {
    id: pollTimer
    interval: root.refreshIntervalSec * 1000
    repeat: true
    running: true
    onTriggered: root.refreshAll()
  }

  Timer {
    id: retryAfterStartTimer
    interval: 1800
    repeat: false
    onTriggered: root.refreshAll()
  }

  Timer {
    id: feedbackClearTimer
    interval: 2800
    repeat: false
    onTriggered: root.feedbackText = ""
  }

  // ---- Top Bar Capsule Button ----
  Rectangle {
    id: pillButton
    implicitWidth: pillRow.implicitWidth + Style.space(14)
    implicitHeight: Math.max(Style.bar.sizeHorizontal - 4, 24)
    radius: Style.cornerRadius
    color: pillMouse.containsMouse || root.opened
      ? Style.hoverFillFor(root.barForeground, root.accent)
      : "transparent"

    RowLayout {
      id: pillRow
      anchors.centerIn: parent
      spacing: Style.space(6)

      Text {
        textFormat: Text.PlainText
        text: "WF"
        color: root.hubOnline ? root.barForeground : Qt.darker(root.barForeground, 1.6)
        font.family: root.fontFamily
        font.pixelSize: Style.font.body
        font.bold: true
      }

      // Live SSE pulse dot
      Rectangle {
        visible: root.hubOnline && root.livePulseActive
        width: 5; height: 5; radius: 3
        color: root.accent
      }

      // Red count (Issues / >=10d stalled)
      Row {
        visible: root.hubOnline && root.summary.red > 0
        spacing: 3
        Rectangle {
          width: 7; height: 7; radius: 4
          anchors.verticalCenter: parent.verticalCenter
          color: "#EF4444"
        }
        Text {
          textFormat: Text.PlainText
          text: String(root.summary.red)
          color: "#F87171"
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          font.bold: true
        }
      }

      // Yellow count (Open PRs)
      Row {
        visible: root.hubOnline && root.summary.yellow > 0
        spacing: 3
        Rectangle {
          width: 7; height: 7; radius: 4
          anchors.verticalCenter: parent.verticalCenter
          color: "#F59E0B"
        }
        Text {
          textFormat: Text.PlainText
          text: String(root.summary.yellow)
          color: "#FBBF24"
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
          font.bold: true
        }
      }

      // Green count (Healthy projects)
      Row {
        visible: root.hubOnline && ((root.showGreenCount && root.summary.green > 0) || (root.summary.red === 0 && root.summary.yellow === 0))
        spacing: 3
        Rectangle {
          width: 7; height: 7; radius: 4
          anchors.verticalCenter: parent.verticalCenter
          color: "#10B981"
        }
        Text {
          textFormat: Text.PlainText
          text: root.fn(root.summary.green)
          color: root.barForeground
          font.family: root.fontFamily
          font.pixelSize: Style.font.body
        }
      }

      // Offline dot
      Rectangle {
        visible: !root.hubOnline
        width: 6; height: 6; radius: 3
        color: Qt.darker(root.barForeground, 1.8)
      }
    }

    MouseArea {
      id: pillMouse
      anchors.fill: parent
      hoverEnabled: true
      acceptedButtons: Qt.LeftButton | Qt.RightButton
      onClicked: function(mouse) {
        if (mouse.button === Qt.RightButton) {
          root.openWebApp()
        } else {
          root.toggle()
        }
      }
    }
  }

  // ---- Popup Panel ----
  KeyboardPanel {
    id: popup
    anchorItem: pillButton
    bar: root.bar
    owner: root
    open: root.opened
    contentWidth: Style.space(780)
    contentHeight: Math.min(Style.space(620), popupBody.implicitHeight + Style.spacing.popupPadding * 2)
    onVisibleChanged: {
      if (!visible && !root.opened) {
        root.resetToDefaultView()
      }
    }

    ColumnLayout {
      id: popupBody
      width: popup.contentWidth - Style.spacing.popupPadding * 2
      spacing: Style.space(10)

      // Header row: Flow Overview + Status Pills + Health Tone Filter
      RowLayout {
        Layout.fillWidth: true
        spacing: Style.space(8)

        RowLayout {
          spacing: 6
          Layout.fillWidth: true
          Image {
            source: Qt.resolvedUrl("assets/icon.png")
            sourceSize.width: 24
            sourceSize.height: 24
            width: 18
            height: 18
            smooth: true
            mipmap: true
            fillMode: Image.PreserveAspectFit
          }
          Rectangle {
            width: 7; height: 7; radius: 4
            color: root.hubOnline ? (root.livePulseActive ? root.accent : "#10B981") : "#F87171"
          }
          Text {
            textFormat: Text.PlainText
            text: strings.t("panel.title")
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            font.bold: true
          }
        }

        // Status pills: All first, followed by Ideas / Todo / Active / Done (clickable view & status filters)
        Repeater {
          model: {
            var sc = (root.flowGraph && root.flowGraph.statusCounts) ? root.flowGraph.statusCounts : { ideas: 0, incubating: 0, inProgress: 0, completed: 0 }
            return [
              { key: "all", label: strings.t("filter.all").arg(root.fn(root.summary.total)) },
              { key: "ideas", label: strings.t("status.ideas").arg(root.fn(sc.ideas)) },
              { key: "incubating", label: strings.t("status.todo").arg(root.fn(sc.incubating)) },
              { key: "in_progress", label: strings.t("status.active").arg(root.fn(sc.inProgress)) },
              { key: "completed", label: strings.t("status.done").arg(root.fn(sc.completed)) }
            ]
          }
          delegate: Rectangle {
            id: stPill
            required property var modelData
            readonly property bool selected: stPill.modelData.key === "all"
              ? (root.activeView === "flow" && root.toneFilter === "all" && root.statusFilter === "")
              : (stPill.modelData.key === "ideas"
                ? root.activeView === "ideas"
                : (root.activeView === "flow" && root.statusFilter === stPill.modelData.key))
            implicitWidth: stTxt.implicitWidth + 12
            implicitHeight: 22
            radius: Math.max(3, Style.cornerRadius - 2)
            color: stPill.selected
              ? Style.selectedFillFor(root.foreground, root.accent)
              : (stMouse.containsMouse
                ? Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.10)
                : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04))
            border.width: 1
            border.color: stPill.selected
              ? root.accent
              : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, stMouse.containsMouse ? 0.30 : 0.14)
            Text {
              id: stTxt
              textFormat: Text.PlainText
              anchors.centerIn: parent
              text: stPill.modelData.label
              color: stPill.selected ? root.foreground : root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
              font.bold: stPill.selected
            }
            MouseArea {
              id: stMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: {
                if (stPill.modelData.key === "all") {
                  root.resetToDefaultView()
                } else if (stPill.modelData.key === "ideas") {
                  root.toggleIdeasView()
                } else {
                  var wasIdeas = root.activeView === "ideas"
                  root.activeView = "flow"
                  root.statusFilter = (!wasIdeas && root.statusFilter === stPill.modelData.key) ? "" : stPill.modelData.key
                  if (flowCanvas) flowCanvas.requestPaint()
                }
              }
            }
          }
        }

        // Tone filter chips
        Repeater {
          model: [
            { key: "red", count: root.summary.red, label: root.fn(root.summary.red), dot: "#EF4444" },
            { key: "yellow", count: root.summary.yellow, label: root.fn(root.summary.yellow), dot: "#F59E0B" },
            { key: "green", count: root.summary.green, label: root.fn(root.summary.green), dot: "#10B981" }
          ]
          delegate: Rectangle {
            id: toneChip
            required property var modelData
            readonly property bool selected: root.activeView === "flow" && root.toneFilter === toneChip.modelData.key
            visible: Number(toneChip.modelData.count || 0) > 0 || toneChip.selected
            implicitWidth: visible ? (chipRow.implicitWidth + 10) : 0
            implicitHeight: 22
            radius: Math.max(3, Style.cornerRadius - 2)
            color: toneChip.selected
              ? Style.selectedFillFor(root.foreground, root.accent)
              : (toneMouse.containsMouse
                ? Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.10)
                : "transparent")
            border.width: 1
            border.color: toneChip.selected
              ? root.accent
              : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, toneMouse.containsMouse ? 0.30 : 0.16)

            Row {
              id: chipRow
              anchors.centerIn: parent
              spacing: 4
              Rectangle {
                width: 6; height: 6; radius: 3
                anchors.verticalCenter: parent.verticalCenter
                color: toneChip.modelData.dot
              }
              Text {
                textFormat: Text.PlainText
                text: toneChip.modelData.label
                color: toneChip.selected ? root.foreground : root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.bodySmall
                font.bold: toneChip.selected
              }
            }

            MouseArea {
              id: toneMouse
              anchors.fill: parent
              hoverEnabled: true
              cursorShape: Qt.PointingHandCursor
              onClicked: {
                var wasIdeas = root.activeView === "ideas"
                root.activeView = "flow"
                root.toneFilter = (!wasIdeas && root.toneFilter === toneChip.modelData.key) ? "all" : toneChip.modelData.key
                if (flowCanvas) flowCanvas.requestPaint()
              }
            }
          }
        }
      }

      // Hairline divider separating header from flattened FlowMap
      Rectangle {
        visible: root.hubOnline && root.activeView === "flow"
        Layout.fillWidth: true
        height: 1
        color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.10)
      }

      // Unified 3-column WorkflowFlowMap inside scrollable Flickable (prevents clipping on +N expand)
      Flickable {
        id: flowScroll
        visible: root.hubOnline && root.activeView === "flow"
        Layout.fillWidth: true
        readonly property real maxFlowH: Style.space(370)
        Layout.preferredHeight: Math.min(maxFlowH, flowMapBox.implicitHeight)
        contentWidth: width
        contentHeight: flowMapBox.implicitHeight
        clip: true
        interactive: contentHeight > height

      Rectangle {
        id: flowMapBox
        width: flowScroll.width
        radius: 0
        color: "transparent"
        border.width: 0
        clip: false

        readonly property int sideMargin: 4
        readonly property int headerH: 26
        readonly property int leftColW: 118
        readonly property int rightColW: 134
        readonly property int midColW: 248
        readonly property int channelGap: Math.max(48, Math.floor((width - sideMargin * 2 - leftColW - rightColW - midColW) / 2))
        readonly property int leftColX: sideMargin
        readonly property int midColX: Math.round(sideMargin + leftColW + channelGap)
        readonly property int rightColX: Math.round(width - sideMargin - rightColW)
        readonly property int clientH: 30
        readonly property int clientGap: 6
        readonly property int projH: 46
        readonly property int projGap: 6
        readonly property int outH: 46
        readonly property int outGap: 6

        readonly property int clientsCount: (root.flowGraph && root.flowGraph.clients) ? root.flowGraph.clients.length : 0
        readonly property int hiddenClientsCount: (root.flowGraph && root.flowGraph.hiddenClientsCount) ? Number(root.flowGraph.hiddenClientsCount) : 0
        readonly property int extraToggleH: hiddenClientsCount > 0 ? 24 : 0
        readonly property int projectsCount: (root.flowGraph && root.flowGraph.projects) ? root.flowGraph.projects.length : 0
        readonly property int outputsCount: (root.flowGraph && root.flowGraph.outputs) ? root.flowGraph.outputs.length : 0
        readonly property real clientsSpan: clientsCount > 0 ? clientsCount * clientH + Math.max(0, clientsCount - 1) * clientGap + extraToggleH : 0
        readonly property real projectsSpan: projectsCount > 0 ? projectsCount * projH + Math.max(0, projectsCount - 1) * projGap : 0
        readonly property real outputsSpan: outputsCount > 0 ? outputsCount * outH + Math.max(0, outputsCount - 1) * outGap : 0
        readonly property real bodySpan: Math.max(150, Math.max(clientsSpan, Math.max(projectsSpan, outputsSpan)))

        implicitHeight: Math.round(headerH + bodySpan + 10)

        function colNodeCenterY(count, idx, itemH, gap, extraH) {
          if (count <= 0) return headerH + bodySpan / 2
          var span = count * itemH + Math.max(0, count - 1) * gap + Number(extraH || 0)
          var startY = headerH + 4 + Math.max(0, (bodySpan - span) / 2)
          return startY + idx * (itemH + gap) + itemH / 2
        }

        // Column Titles Row
        Item {
          x: flowMapBox.sideMargin
          y: 6
          width: parent.width - flowMapBox.sideMargin * 2
          height: 22

          RowLayout {
            width: flowMapBox.leftColW
            height: parent.height
            Text {
              textFormat: Text.PlainText
              text: strings.t("col.clients")
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
              Layout.fillWidth: true
            }
            Rectangle {
              implicitWidth: d14Txt.implicitWidth + 8
              implicitHeight: 18
              radius: Math.max(2, Style.cornerRadius - 3)
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
              border.width: 1
              border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)
              Text {
                id: d14Txt
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: strings.t("col.window14d")
                color: root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
            }
          }

          Text {
            x: flowMapBox.midColX - flowMapBox.sideMargin
            width: flowMapBox.midColW
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            textFormat: Text.PlainText
            text: strings.t("col.projects")
              .arg(root.fn(root.flowGraph.projects ? root.flowGraph.projects.filter(function(p) { return !p.isPlaceholder }).length : 0))
              .arg(root.fn(root.flowGraph.totalProjects || 0))
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }

          Text {
            x: flowMapBox.rightColX - flowMapBox.sideMargin
            width: flowMapBox.rightColW
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            textFormat: Text.PlainText
            text: strings.t("col.outputs")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }
        }

        // Dynamic Bezier & Glowing Particles Canvas
        Canvas {
          id: flowCanvas
          z: 0
          anchors.fill: parent
          onWidthChanged: requestPaint()
          onHeightChanged: requestPaint()
          onAvailableChanged: if (available) requestPaint()

          onPaint: {
            var ctx = getContext("2d")
            ctx.clearRect(0, 0, width, height)
            var g = root.flowGraph
            if (!g || !g.edges || g.edges.length === 0) return

            var clients = g.clients || []
            var projects = g.projects || []
            var outputs = g.outputs || []
            var hl = root.flowHighlight

            var clientY = {}
            for (var ci = 0; ci < clients.length; ci++) {
              clientY[clients[ci].id] = flowMapBox.colNodeCenterY(clients.length, ci, flowMapBox.clientH, flowMapBox.clientGap, flowMapBox.extraToggleH)
            }
            var projectY = {}
            for (var pi = 0; pi < projects.length; pi++) {
              projectY[projects[pi].id] = flowMapBox.colNodeCenterY(projects.length, pi, flowMapBox.projH, flowMapBox.projGap, 0)
            }
            var outputY = {}
            for (var oi = 0; oi < outputs.length; oi++) {
              outputY[outputs[oi].id] = flowMapBox.colNodeCenterY(outputs.length, oi, flowMapBox.outH, flowMapBox.outGap, 0)
            }

            var clientOutX = flowMapBox.leftColX + flowMapBox.leftColW + 1
            var projInX = flowMapBox.midColX - 1
            var projOutX = flowMapBox.midColX + flowMapBox.midColW + 1
            var outInX = flowMapBox.rightColX - 1
            var animateFrame = root.opened && Style.duration(1) > 0

            for (var ei = 0; ei < g.edges.length; ei++) {
              var edge = g.edges[ei]
              var p0 = null
              var p3 = null
              if (edge.kind === "client-project") {
                if (clientY[edge.fromId] === undefined || projectY[edge.toId] === undefined) continue
                p0 = { x: clientOutX, y: clientY[edge.fromId] }
                p3 = { x: projInX, y: projectY[edge.toId] }
              } else {
                if (projectY[edge.fromId] === undefined || outputY[edge.toId] === undefined) continue
                p0 = { x: projOutX, y: projectY[edge.fromId] }
                p3 = { x: outInX, y: outputY[edge.toId] }
              }

              var dx = Math.max(24, Math.abs(p3.x - p0.x) * 0.48)
              var cp1 = { x: p0.x + dx, y: p0.y }
              var cp2 = { x: p3.x - dx, y: p3.y }
              var isHigh = hl.filtering && !!hl.activeEdges[edge.id]
              var isDim = hl.filtering && !isHigh

              ctx.save()
              if (typeof ctx.setLineDash === "function") {
                ctx.setLineDash(edge.dashed && !isHigh ? [4, 4] : [])
              }

              if (isHigh) {
                ctx.globalAlpha = 0.25
                ctx.strokeStyle = edge.color
                ctx.lineWidth = edge.lineWidth + 3.2
                ctx.beginPath()
                ctx.moveTo(p0.x, p0.y)
                ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y)
                ctx.stroke()
              }

              ctx.globalAlpha = isDim ? 0.12 : (isHigh ? 0.96 : edge.baseAlpha)
              ctx.strokeStyle = edge.color
              ctx.lineWidth = isHigh ? Math.max(2.0, edge.lineWidth + 0.6) : edge.lineWidth
              ctx.beginPath()
              ctx.moveTo(p0.x, p0.y)
              ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, p3.x, p3.y)
              ctx.stroke()

              if (animateFrame && !isDim && (isHigh || edge.animated)) {
                var t = (root.flowPhase + ei * 0.17) % 1.0
                var pt = Model.evalCubicBezier(p0, cp1, cp2, p3, t)
                var dotR = (isHigh ? 2.8 : 2.1) + root.pulseBoost * 0.8
                if (typeof ctx.setLineDash === "function") {
                  ctx.setLineDash([])
                }
                ctx.globalAlpha = isHigh ? 0.34 : 0.22
                ctx.fillStyle = edge.color
                ctx.beginPath()
                ctx.arc(pt.x, pt.y, dotR + 2.0, 0, Math.PI * 2)
                ctx.fill()

                ctx.globalAlpha = isHigh ? 0.98 : 0.90
                ctx.fillStyle = edge.color
                ctx.beginPath()
                ctx.arc(pt.x, pt.y, dotR, 0, Math.PI * 2)
                ctx.fill()
              }
              ctx.restore()
            }
          }
        }

        // Left Column: AI 协作端
        Item {
          z: 1
          x: flowMapBox.leftColX
          width: flowMapBox.leftColW
          height: parent.height
          Repeater {
            model: root.flowGraph.clients || []
            delegate: Rectangle {
              id: clientCard
              required property var modelData
              required property int index
              readonly property bool active: root.flowHighlight.filtering && !!root.flowHighlight.activeClients[clientCard.modelData.id]
              readonly property bool faded: root.flowHighlight.filtering && !active
              x: 0
              y: flowMapBox.colNodeCenterY(flowMapBox.clientsCount, clientCard.index, flowMapBox.clientH, flowMapBox.clientGap, flowMapBox.extraToggleH) - flowMapBox.clientH / 2
              width: flowMapBox.leftColW
              height: flowMapBox.clientH
              radius: Math.max(3, Style.cornerRadius - 1)
              opacity: faded ? 0.36 : 1.0
              color: active ? Style.selectedFillFor(root.foreground, root.accent) : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
              border.width: 1
              border.color: active ? root.accent : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.16)

              RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 7
                anchors.rightMargin: 9
                spacing: 4
                Rectangle {
                  width: 6; height: 6; radius: 3
                  color: clientCard.modelData.color || "#7AA2F7"
                }
                Text {
                  textFormat: Text.PlainText
                  text: clientCard.modelData.label
                  color: root.foreground
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.bodySmall
                  font.bold: clientCard.modelData.sessions > 0
                  elide: Text.ElideRight
                  Layout.fillWidth: true
                }
                Text {
                  textFormat: Text.PlainText
                  text: root.fn(clientCard.modelData.sessions || 0)
                  color: clientCard.modelData.sessions > 0 ? root.foreground : root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.bodySmall
                  font.bold: clientCard.modelData.sessions > 0
                }
              }

              // Right-edge port socket
              Rectangle {
                x: parent.width - 3
                y: parent.height / 2 - 4
                width: 8; height: 8; radius: 4
                color: clientCard.modelData.color || "#7AA2F7"
                border.width: 1.5
                border.color: root.surface
              }

              MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onEntered: { root.hoverKind = "client"; root.hoverNodeId = clientCard.modelData.id; flowCanvas.requestPaint() }
                onExited: { if (root.hoverKind === "client" && root.hoverNodeId === clientCard.modelData.id) { root.hoverKind = ""; root.hoverNodeId = ""; flowCanvas.requestPaint() } }
              }
            }
          }

          Rectangle {
            visible: flowMapBox.hiddenClientsCount > 0
            x: 0
            y: flowMapBox.clientsCount > 0
              ? (flowMapBox.colNodeCenterY(flowMapBox.clientsCount, flowMapBox.clientsCount - 1, flowMapBox.clientH, flowMapBox.clientGap, flowMapBox.extraToggleH) + flowMapBox.clientH / 2 + 4)
              : 0
            width: flowMapBox.leftColW
            height: 20
            radius: Math.max(3, Style.cornerRadius - 1)
            color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.03)
            border.width: 1
            border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)
            Text {
              textFormat: Text.PlainText
              anchors.centerIn: parent
              text: root.showAllClients
                ? strings.t("client.collapseExtra")
                : strings.t("client.expandExtra").arg(root.fn(flowMapBox.hiddenClientsCount))
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.showAllClients = !root.showAllClients
            }
          }
        }

        // Middle Column: 焦点项目 (Rich 2-line cards matching Image 2)
        Item {
          z: 1
          x: flowMapBox.midColX
          width: flowMapBox.midColW
          height: parent.height
          Repeater {
            model: root.flowGraph.projects || []
            delegate: Rectangle {
              required property var modelData
              required property int index
              readonly property bool selected: !modelData.isPlaceholder && root.expandedProjectId === modelData.id
              readonly property bool active: selected || (root.flowHighlight.filtering && !!root.flowHighlight.activeProjects[modelData.id])
              readonly property bool faded: root.flowHighlight.filtering && !active
              x: 0
              y: flowMapBox.colNodeCenterY(flowMapBox.projectsCount, index, flowMapBox.projH, flowMapBox.projGap, 0) - flowMapBox.projH / 2
              width: flowMapBox.midColW
              height: flowMapBox.projH
              radius: Math.max(3, Style.cornerRadius - 1)
              opacity: faded ? 0.36 : 1.0
              color: active ? Style.selectedFillFor(root.foreground, root.accent) : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.05)
              border.width: selected ? 1.5 : 1
              border.color: Qt.rgba(
                Qt.color(modelData.health.color).r,
                Qt.color(modelData.health.color).g,
                Qt.color(modelData.health.color).b,
                active ? 0.92 : 0.42
              )

              // Left & right port sockets
              Rectangle {
                x: -5
                y: parent.height / 2 - 4
                width: 8; height: 8; radius: 4
                color: modelData.health.color
                border.width: 1.5
                border.color: root.surface
              }
              Rectangle {
                x: parent.width - 3
                y: parent.height / 2 - 4
                width: 8; height: 8; radius: 4
                color: modelData.health.color
                border.width: 1.5
                border.color: root.surface
              }

              ColumnLayout {
                anchors.fill: parent
                anchors.leftMargin: 9
                anchors.rightMargin: 9
                anchors.topMargin: 4
                anchors.bottomMargin: 4
                spacing: 2

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 6
                  Rectangle {
                    width: 7; height: 7; radius: 4
                    color: modelData.health.color
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: root.formatProjectTitle(modelData)
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Rectangle {
                    id: starBadge
                    visible: !modelData.isPlaceholder && (modelData.githubStars || 0) > 0
                    readonly property bool brightGold: (modelData.githubStars || 0) >= 5
                    implicitWidth: starTxt.implicitWidth + 10
                    implicitHeight: 18
                    radius: 3
                    color: starBadge.brightGold ? Qt.rgba(0.96, 0.62, 0.04, 0.28) : Qt.rgba(0.96, 0.62, 0.04, 0.14)
                    border.width: 1
                    border.color: starBadge.brightGold ? "#FBBF24" : Qt.rgba(0.96, 0.62, 0.04, 0.45)
                    Text {
                      id: starTxt
                      textFormat: Text.PlainText
                      anchors.centerIn: parent
                      text: "★ " + root.fn(modelData.githubStars || 0)
                      color: starBadge.brightGold ? "#FDE047" : "#FBBF24"
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.caption
                      font.bold: true
                    }
                  }
                  Rectangle {
                    visible: modelData.health.openPrs > 0 || modelData.health.openIssues > 0
                    implicitWidth: badgeTxt.implicitWidth + 10
                    implicitHeight: 18
                    radius: 3
                    color: Qt.rgba(
                      Qt.color(modelData.health.color).r,
                      Qt.color(modelData.health.color).g,
                      Qt.color(modelData.health.color).b,
                      0.18
                    )
                    border.width: 1
                    border.color: Qt.rgba(
                      Qt.color(modelData.health.color).r,
                      Qt.color(modelData.health.color).g,
                      Qt.color(modelData.health.color).b,
                      0.55
                    )
                    Text {
                      id: badgeTxt
                      textFormat: Text.PlainText
                      anchors.centerIn: parent
                      text: modelData.health.openIssues > 0
                        ? strings.t("badge.issue").arg(root.fn(modelData.health.openIssues))
                        : strings.t("badge.pr").arg(root.fn(modelData.health.openPrs))
                      color: modelData.health.color
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.caption
                      font.bold: true
                    }
                  }
                  Text {
                    visible: modelData.percent !== null && modelData.percent !== undefined
                    textFormat: Text.PlainText
                    text: root.fn(modelData.percent) + "%"
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bodySmall
                    font.bold: true
                  }
                }

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 8
                  Text {
                    textFormat: Text.PlainText
                    text: root.formatProjectSubtitle(modelData)
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Text {
                    visible: !modelData.isPlaceholder && (modelData.health.chats14d > 0 || modelData.health.tone === "red")
                    textFormat: Text.PlainText
                    text: root.formatProjectActivity(modelData)
                    color: modelData.health.tone === "red" ? modelData.health.color : root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                }
              }

              MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onEntered: { root.hoverKind = "project"; root.hoverNodeId = modelData.id; flowCanvas.requestPaint() }
                onExited: { if (root.hoverKind === "project" && root.hoverNodeId === modelData.id) { root.hoverKind = ""; root.hoverNodeId = ""; flowCanvas.requestPaint() } }
                onClicked: {
                  if (modelData.isPlaceholder) {
                    root.discoverAndImportProjects()
                  } else {
                    root.expandedProjectId = root.expandedProjectId === modelData.id ? "" : modelData.id
                    flowCanvas.requestPaint()
                  }
                }
              }
            }
          }
        }

        // Right Column: 交付与关注 (Rich 2-line cards matching Image 2)
        Item {
          z: 1
          x: flowMapBox.rightColX
          width: flowMapBox.rightColW
          height: parent.height
          Repeater {
            model: root.flowGraph.outputs || []
            delegate: Rectangle {
              required property var modelData
              required property int index
              readonly property bool active: root.flowHighlight.filtering && !!root.flowHighlight.activeOutputs[modelData.id]
              readonly property bool faded: root.flowHighlight.filtering && !active
              x: 0
              y: flowMapBox.colNodeCenterY(flowMapBox.outputsCount, index, flowMapBox.outH, flowMapBox.outGap, 0) - flowMapBox.outH / 2
              width: flowMapBox.rightColW
              height: flowMapBox.outH
              radius: Math.max(3, Style.cornerRadius - 1)
              opacity: faded ? 0.36 : 1.0
              color: active ? Style.selectedFillFor(root.foreground, root.accent) : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
              border.width: 1
              border.color: Qt.rgba(
                Qt.color(modelData.color).r,
                Qt.color(modelData.color).g,
                Qt.color(modelData.color).b,
                active ? 0.90 : 0.42
              )

              // Left-edge port socket
              Rectangle {
                x: -5
                y: parent.height / 2 - 4
                width: 8; height: 8; radius: 4
                color: modelData.color
                border.width: 1.5
                border.color: root.surface
              }

              ColumnLayout {
                anchors.fill: parent
                anchors.leftMargin: 9
                anchors.rightMargin: 9
                anchors.topMargin: 4
                anchors.bottomMargin: 4
                spacing: 2

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 5
                  Rectangle {
                    width: 6; height: 6; radius: 3
                    color: modelData.color
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: root.formatOutputLabel(modelData)
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bodySmall
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: root.fn(modelData.value)
                    color: modelData.color
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    font.bold: true
                  }
                }

                Text {
                  textFormat: Text.PlainText
                  readonly property string subTxt: root.formatOutputSubtitle(modelData)
                  visible: subTxt !== ""
                  text: subTxt
                  color: root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.caption
                  elide: Text.ElideRight
                  Layout.fillWidth: true
                }
              }

              MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onEntered: { root.hoverKind = "output"; root.hoverNodeId = modelData.id; flowCanvas.requestPaint() }
                onExited: { if (root.hoverKind === "output" && root.hoverNodeId === modelData.id) { root.hoverKind = ""; root.hoverNodeId = ""; flowCanvas.requestPaint() } }
                onClicked: {
                  if (modelData.kind === "ideas") {
                    root.toggleIdeasView()
                  } else if (modelData.kind === "open_pr") {
                    root.activeView = "flow"
                    root.toneFilter = (root.toneFilter === "yellow") ? "all" : "yellow"
                    if (flowCanvas) flowCanvas.requestPaint()
                  } else if (modelData.kind === "alert") {
                    root.activeView = "flow"
                    root.toneFilter = (root.toneFilter === "red") ? "all" : "red"
                    if (flowCanvas) flowCanvas.requestPaint()
                  } else if (modelData.kind === "shipped") {
                    root.resetToDefaultView()
                  }
                }
              }
            }
          }
        }
      }
      }

      // Inline Ideas List View (toggled by clicking "灵感 N" header pill or "待处理灵感" node)
      Rectangle {
        id: ideasBox
        visible: root.hubOnline && root.activeView === "ideas"
        Layout.fillWidth: true
        implicitHeight: 224
        radius: Style.cornerRadius
        color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.03)
        border.width: 1
        border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)
        clip: true

        ColumnLayout {
          anchors.fill: parent
          anchors.margins: 10
          spacing: 8

          RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Rectangle {
              width: 7; height: 7; radius: 4
              color: "#A855F7"
            }
            Text {
              textFormat: Text.PlainText
              text: strings.t("ideas.title").arg(root.fn(root.ideasList.length))
              color: root.foreground
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
              font.bold: true
              Layout.fillWidth: true
            }
            Rectangle {
              implicitWidth: backFlowTxt.implicitWidth + 12
              implicitHeight: 22
              radius: Math.max(3, Style.cornerRadius - 2)
              color: backFlowMouse.containsMouse ? Style.hoverFillFor(root.foreground, root.accent) : "transparent"
              border.width: 1
              border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.22)
              Text {
                id: backFlowTxt
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: strings.t("ideas.backToFlow")
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
              MouseArea {
                id: backFlowMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: {
                  root.activeView = "flow"
                  if (flowCanvas) flowCanvas.requestPaint()
                }
              }
            }
            Rectangle {
              implicitWidth: openIdeasWebTxt.implicitWidth + 12
              implicitHeight: 22
              radius: Math.max(3, Style.cornerRadius - 2)
              color: openIdeasWebMouse.containsMouse ? Style.hoverFillFor(root.foreground, root.accent) : "transparent"
              border.width: 1
              border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.22)
              Text {
                id: openIdeasWebTxt
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: strings.t("ideas.openInWeb")
                color: root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
              MouseArea {
                id: openIdeasWebMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: root.openWebApp()
              }
            }
          }

          Text {
            visible: root.loadingIdeas
            textFormat: Text.PlainText
            text: strings.t("ideas.loading")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
          }

          Text {
            visible: !root.loadingIdeas && root.ideasList.length === 0
            textFormat: Text.PlainText
            text: strings.t("ideas.empty")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            Layout.fillWidth: true
          }

          ListView {
            visible: !root.loadingIdeas && root.ideasList.length > 0
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 6
            clip: true
            model: root.ideasList
            delegate: Rectangle {
              id: ideaRow
              required property var modelData
              width: ListView.view.width
              height: 44
              radius: Math.max(3, Style.cornerRadius - 1)
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.05)
              border.width: 1
              border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)

              RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 8
                spacing: 8

                ColumnLayout {
                  Layout.fillWidth: true
                  spacing: 2
                  Text {
                    textFormat: Text.PlainText
                    text: Model.sanitizePlainText(ideaRow.modelData.title || ideaRow.modelData.body || ideaRow.modelData.content || "", 120)
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bodySmall
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: ideaRow.modelData.project_name
                      ? Model.sanitizePlainText(ideaRow.modelData.project_name, 36)
                      : strings.t("ideas.unbound")
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                }

                Rectangle {
                  implicitWidth: incTxt.implicitWidth + 10
                  implicitHeight: 22
                  radius: Math.max(3, Style.cornerRadius - 2)
                  color: incMouse.containsMouse ? Style.selectedFillFor(root.foreground, root.accent) : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.08)
                  border.width: 1
                  border.color: incMouse.containsMouse ? root.accent : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.16)
                  Text {
                    id: incTxt
                    textFormat: Text.PlainText
                    anchors.centerIn: parent
                    text: strings.t("ideas.incubate")
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                  MouseArea {
                    id: incMouse
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.incubateIdea(ideaRow.modelData)
                  }
                }

                Rectangle {
                  implicitWidth: archTxt.implicitWidth + 10
                  implicitHeight: 22
                  radius: Math.max(3, Style.cornerRadius - 2)
                  color: archMouse.containsMouse ? Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14) : "transparent"
                  border.width: 1
                  border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.16)
                  Text {
                    id: archTxt
                    textFormat: Text.PlainText
                    anchors.centerIn: parent
                    text: strings.t("ideas.archive")
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                  MouseArea {
                    id: archMouse
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.archiveIdea(ideaRow.modelData)
                  }
                }
              }
            }
          }
        }
      }

      // Legend & Live SSE Readout Row
      RowLayout {
        visible: root.hubOnline
        Layout.fillWidth: true
        spacing: 8

        readonly property string readoutMsg: root.activeReadoutText()
        Rectangle {
          visible: parent.readoutMsg !== ""
          width: 6; height: 6; radius: 3
          color: root.livePulseActive ? root.accent : "#10B981"
        }
        Text {
          textFormat: Text.PlainText
          text: parent.readoutMsg
          color: root.livePulseActive ? root.accent : root.dim
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          elide: Text.ElideRight
          Layout.fillWidth: true
        }

        Repeater {
          model: [
            { color: "#EF4444", label: strings.t("legend.red") },
            { color: "#F59E0B", label: strings.t("legend.yellow") },
            { color: "#10B981", label: strings.t("legend.green") }
          ]
          delegate: Row {
            required property var modelData
            spacing: 4
            Rectangle {
              width: 10; height: 3; radius: 1
              anchors.verticalCenter: parent.verticalCenter
              color: modelData.color
            }
            Text {
              textFormat: Text.PlainText
              text: modelData.label
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }
          }
        }
      }

      // Selected Project Contextual Action Bar (click any project card in FlowMap)
      Rectangle {
        visible: root.hubOnline && !!root.selectedProjectRow
        Layout.fillWidth: true
        implicitHeight: 34
        radius: Style.cornerRadius
        color: Style.selectedFillFor(root.foreground, root.accent)
        border.width: 1
        border.color: root.accent

        RowLayout {
          anchors.fill: parent
          anchors.leftMargin: 10
          anchors.rightMargin: 8
          spacing: 6

          Rectangle {
            width: 7; height: 7; radius: 4
            color: root.selectedProjectRow ? root.selectedProjectRow.health.color : root.accent
          }
          Text {
            textFormat: Text.PlainText
            text: root.selectedProjectRow ? root.selectedProjectRow.name : ""
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            font.bold: true
            elide: Text.ElideRight
            Layout.fillWidth: true
          }

          Repeater {
            model: root.selectedProjectRow ? [
              { id: "term", label: strings.t("action.terminal"), enabled: !!root.selectedProjectRow.localPath },
              { id: "capsule", label: strings.t("action.capsule"), enabled: true },
              { id: "status", label: root.formatProjectStatus(root.selectedProjectRow.status), enabled: true },
              { id: "gh", label: strings.t("action.github"), enabled: !!root.selectedProjectRow.githubRepo },
              { id: "close", label: "×", enabled: true }
            ] : []
            delegate: Rectangle {
              required property var modelData
              visible: modelData.enabled
              implicitWidth: ctxActTxt.implicitWidth + 12
              implicitHeight: 22
              radius: Math.max(3, Style.cornerRadius - 2)
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.10)
              Text {
                id: ctxActTxt
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: modelData.label
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: {
                  var row = root.selectedProjectRow
                  if (!row) return
                  if (modelData.id === "term") root.openProjectTerminal(row)
                  else if (modelData.id === "capsule") root.copyCapsule(row)
                  else if (modelData.id === "status") root.cycleProjectStatus(row)
                  else if (modelData.id === "gh") root.openProjectGithub(row)
                  else if (modelData.id === "close") { root.expandedProjectId = ""; flowCanvas.requestPaint() }
                }
              }
            }
          }
        }
      }

      // Offline / First-run setup card
      Rectangle {
        visible: !root.hubOnline
        Layout.fillWidth: true
        implicitHeight: offlineCol.implicitHeight + 20
        radius: Style.cornerRadius
        color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.05)
        border.width: 1
        border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)

        ColumnLayout {
          id: offlineCol
          anchors.fill: parent
          anchors.margins: 10
          spacing: 8

          Text {
            textFormat: Text.PlainText
            text: strings.t("offline.title").arg(root.hubUrl)
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            font.bold: true
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
          }
          Text {
            textFormat: Text.PlainText
            text: strings.t("offline.desc")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bodySmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
          }
          RowLayout {
            spacing: 8
            Rectangle {
              implicitWidth: startLbl.implicitWidth + 16
              implicitHeight: 28
              radius: Style.cornerRadius
              color: root.accent
              Text {
                id: startLbl
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: strings.t("offline.start")
                color: root.surface
                font.family: root.fontFamily
                font.pixelSize: Style.font.body
                font.bold: true
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: root.startHubService()
              }
            }
            Rectangle {
              implicitWidth: installLbl.implicitWidth + 16
              implicitHeight: 28
              radius: Style.cornerRadius
              color: "transparent"
              border.width: 1
              border.color: root.borderCol
              Text {
                id: installLbl
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: strings.t("offline.install")
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.body
              }
              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: root.launchInstaller()
              }
            }
          }
        }
      }

      // Inline Quick Idea Capture (defaults to unbound local capture; external AI match is explicit opt-in)
      ColumnLayout {
        visible: root.hubOnline
        Layout.fillWidth: true
        spacing: 4

        RowLayout {
          Layout.fillWidth: true
          spacing: 6

          TextField {
            id: quickIdeaInput
            Layout.fillWidth: true
            placeholderText: (root.quickIdeaExternalAi && root.decisionsProvider.configured)
              ? strings.t("idea.placeholderExternalAi")
              : strings.t("idea.placeholder")
            text: root.ideaDraft
            onTextChanged: root.ideaDraft = text
            onAccepted: root.submitQuickIdea()
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            color: root.foreground
            placeholderTextColor: root.dim
            background: Rectangle {
              radius: Style.cornerRadius
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.06)
              border.width: 1
              border.color: quickIdeaInput.activeFocus ? root.accent : root.borderCol
            }
          }

          Rectangle {
            visible: root.decisionsProvider.configured
            implicitWidth: aiModeTxt.implicitWidth + 14
            implicitHeight: 30
            radius: Style.cornerRadius
            color: root.quickIdeaExternalAi
              ? Qt.rgba(0.96, 0.62, 0.04, 0.22)
              : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.06)
            border.width: 1
            border.color: root.quickIdeaExternalAi ? "#F59E0B" : root.borderCol
            Text {
              id: aiModeTxt
              textFormat: Text.PlainText
              anchors.centerIn: parent
              text: root.quickIdeaExternalAi ? strings.t("idea.modeExternalAi") : strings.t("idea.modeLocal")
              color: root.quickIdeaExternalAi ? "#F59E0B" : root.foreground
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
              font.bold: root.quickIdeaExternalAi
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.quickIdeaExternalAi = !root.quickIdeaExternalAi
            }
          }

          Rectangle {
            implicitWidth: saveIdeaTxt.implicitWidth + 14
            implicitHeight: 30
            radius: Style.cornerRadius
            color: root.accent
            Text {
              id: saveIdeaTxt
              textFormat: Text.PlainText
              anchors.centerIn: parent
              text: strings.t("idea.add")
              color: root.surface
              font.family: root.fontFamily
              font.pixelSize: Style.font.body
              font.bold: true
            }
            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.submitQuickIdea()
            }
          }
        }

        Text {
          textFormat: Text.PlainText
          visible: root.quickIdeaExternalAi && root.decisionsProvider.configured
          text: strings.t("idea.externalAiDisclosure").arg(root.decisionsProvider.label)
          color: "#F59E0B"
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          wrapMode: Text.WordWrap
          Layout.fillWidth: true
        }
      }

      // Inline feedback line
      Text {
        textFormat: Text.PlainText
        visible: root.feedbackText !== ""
        text: root.feedbackText
        color: root.feedbackError ? "#F87171" : "#34D399"
        font.family: root.fontFamily
        font.pixelSize: Style.font.bodySmall
        Layout.fillWidth: true
      }

      // Footer bar
      RowLayout {
        Layout.fillWidth: true
        spacing: 8

        Rectangle {
          implicitWidth: webAppTxt.implicitWidth + 16
          implicitHeight: 28
          radius: Style.cornerRadius
          color: Style.selectedFillFor(root.foreground, root.accent)
          border.width: 1
          border.color: root.accent
          Text {
            id: webAppTxt
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: strings.t("footer.webApp")
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            font.bold: true
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.openWebApp()
          }
        }

        Rectangle {
          implicitWidth: overlayTxt.implicitWidth + 14
          implicitHeight: 28
          radius: Style.cornerRadius
          color: "transparent"
          border.width: 1
          border.color: root.borderCol
          Text {
            id: overlayTxt
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: strings.t("footer.overlay")
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.openOverlay("projects")
          }
        }

        Rectangle {
          visible: root.hubOnline && root.projectRows.length === 0
          implicitWidth: scanTxt.implicitWidth + 14
          implicitHeight: 28
          radius: Style.cornerRadius
          color: "transparent"
          border.width: 1
          border.color: root.accent
          Text {
            id: scanTxt
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: root.discoveringProjects ? strings.t("footer.scanning") : strings.t("footer.scan")
            color: root.accent
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.discoverAndImportProjects()
          }
        }

        Item { Layout.fillWidth: true }

        Rectangle {
          implicitWidth: refreshTxt.implicitWidth + 14
          implicitHeight: 28
          radius: Style.cornerRadius
          color: "transparent"
          border.width: 1
          border.color: root.borderCol
          Text {
            id: refreshTxt
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: root.loading ? "..." : strings.t("footer.refresh")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.refreshAll(true)
          }
        }
      }
    }
  }
}
