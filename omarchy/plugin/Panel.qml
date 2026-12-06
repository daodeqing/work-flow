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
  property string expandedProjectId: ""
  property string hoverKind: ""
  property string hoverNodeId: ""
  property string pendingSseEvent: ""
  property string liveEventText: ""
  property bool livePulseActive: false
  property string ideaDraft: ""
  property string feedbackText: ""
  property bool feedbackError: false

  readonly property var visibleRows: Model.filterProjectRows(projectRows, "", toneFilter)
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
      toneFilter
    )
    if (flowCanvas) flowCanvas.requestPaint()
  }

  function handleSseEvent(eventName, rawData) {
    liveEventText = Model.formatSseEventLine(eventName, rawData)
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
          return cl[i].label + ": " + cl[i].sessions + " sessions · " + cl[i].modelCount + " models"
        }
      }
    }
    if ((hoverKind === "project" || expandedProjectId) && (hoverNodeId || expandedProjectId)) {
      var pid = hoverNodeId || expandedProjectId
      var ps = flowGraph.projects || []
      for (var j = 0; j < ps.length; j++) {
        if (ps[j].id === pid) {
          return ps[j].name + " · " + (ps[j].health ? ps[j].health.reason : "")
        }
      }
    }
    if (hoverKind === "output" && hoverNodeId) {
      var os = flowGraph.outputs || []
      for (var k = 0; k < os.length; k++) {
        if (os[k].id === hoverNodeId) {
          return os[k].label + ": " + os[k].value
        }
      }
    }
    if (liveEventText !== "") return liveEventText
    return flowGraph.projects && flowGraph.projects.length > 0 && !flowGraph.projects[0].isPlaceholder
      ? "Live flow · Hover node to trace · Click project for actions"
      : "No tracked projects yet · Click Scan Projects to import local repos"
  }

  function httpJson(method, path, bodyObj, callback) {
    var xhr = new XMLHttpRequest()
    xhr.open(method, hubUrl + path)
    xhr.setRequestHeader("Accept", "application/json")
    if (bodyObj !== null && bodyObj !== undefined) {
      xhr.setRequestHeader("Content-Type", "application/json")
    }
    xhr.onreadystatechange = function() {
      if (xhr.readyState !== XMLHttpRequest.DONE) return
      if (xhr.status >= 200 && xhr.status < 300) {
        var parsed = null
        try { parsed = JSON.parse(xhr.responseText || "null") } catch (e) { parsed = null }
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

  function refreshAll() {
    if (loading) return
    loading = true
    httpJson("GET", "/api/v1/projects", null, function(err, projects) {
      if (err || !projects) {
        hubOnline = false
        loading = false
        return
      }
      hubOnline = true
      var pending = 3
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
      httpJson("GET", "/api/v1/achievements/recent?days=14&limit=18", null, function(_pErr, pulse) {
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
        showFeedback(err ? "Discovery failed (" + err + ")" : "No new local git repos found; opening WebApp", !!err)
        if (!err) openWebApp()
        return
      }
      httpJson("POST", "/api/v1/projects/import", { import_all_new: false, items: items }, function(iErr, iRes) {
        discoveringProjects = false
        if (iErr) {
          showFeedback("Import failed (" + iErr + ")", true)
          return
        }
        var count = (iRes && Array.isArray(iRes.imported)) ? iRes.imported.length : items.length
        showFeedback("Imported " + count + " local project(s)", false)
        refreshAll()
      })
    })
  }

  function submitQuickIdea() {
    var content = ideaDraft.trim()
    if (!content) return
    httpJson("POST", "/api/v1/ideas", { content: content, tags: [] }, function(err) {
      if (err) {
        showFeedback("Failed to save idea (" + err + ")", true)
        return
      }
      ideaDraft = ""
      showFeedback("Idea captured", false)
    })
  }

  function cycleProjectStatus(row) {
    if (!row || !row.id) return
    var nextStatus = Model.nextProjectStatus(row.status)
    httpJson("PATCH", "/api/v1/projects/" + encodeURIComponent(row.id), { status: nextStatus }, function(err) {
      if (err) {
        showFeedback("Status update failed", true)
        return
      }
      showFeedback(row.name + " -> " + Model.statusLabel(nextStatus), false)
      refreshAll()
    })
  }

  function copyCapsule(row) {
    if (!row || !row.id) return
    httpJson("GET", "/api/v1/projects/" + encodeURIComponent(row.id) + "/capsule", null, function(err, res) {
      if (err || !res || !res.capsule_text) {
        showFeedback("Failed to fetch handoff capsule", true)
        return
      }
      Quickshell.execDetached(["bash", "-c", "printf '%s' \"$1\" | wl-copy", "_", String(res.capsule_text)])
      showFeedback("Copied handoff (" + (res.line_count || 0) + " lines)", false)
    })
  }

  function openProjectTerminal(row) {
    if (!row || !row.localPath) {
      showFeedback("No local path for " + (row ? row.name : "project"), true)
      return
    }
    Quickshell.execDetached(["bash", "-c", "cd \"$1\" && omarchy-launch-terminal", "_", String(row.localPath)])
    root.close()
  }

  function openProjectGithub(row) {
    if (!row || !row.githubRepo) return
    var url = row.githubRepo.indexOf("http") === 0 ? row.githubRepo : ("https://github.com/" + row.githubRepo)
    Quickshell.execDetached(["xdg-open", url])
    root.close()
  }

  function openWebApp() {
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
    showFeedback("Starting wp-hub.service...", false)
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
      refreshAll()
      if (flowCanvas) flowCanvas.requestPaint()
    } else {
      hoverKind = ""
      hoverNodeId = ""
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
    running: root.opened && root.hubOnline && Style.duration(1) > 0 && (root.flowGraph.edges ? root.flowGraph.edges.length : 0) > 0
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
        visible: root.hubOnline && (root.showGreenCount || (root.summary.red === 0 && root.summary.yellow === 0))
        spacing: 3
        Rectangle {
          width: 7; height: 7; radius: 4
          anchors.verticalCenter: parent.verticalCenter
          color: "#10B981"
        }
        Text {
          textFormat: Text.PlainText
          text: String(root.summary.green)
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
    contentWidth: Style.space(760)
    contentHeight: Math.min(Style.space(620), popupBody.implicitHeight + Style.spacing.popupPadding * 2)

    ColumnLayout {
      id: popupBody
      width: popup.contentWidth - Style.spacing.popupPadding * 2
      spacing: Style.space(10)

      // Header row: 协作总览图 + Status Pills + Health Tone Filter
      RowLayout {
        Layout.fillWidth: true
        spacing: Style.space(8)

        RowLayout {
          spacing: 6
          Layout.fillWidth: true
          Rectangle {
            width: 7; height: 7; radius: 4
            color: root.hubOnline ? (root.livePulseActive ? root.accent : "#10B981") : "#F87171"
          }
          Text {
            textFormat: Text.PlainText
            text: "协作总览图"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            font.bold: true
          }
        }

        // Image 2 status pills: 灵感 / 未开始 / 进行中 / 已完成
        Repeater {
          model: {
            var sc = (root.flowGraph && root.flowGraph.statusCounts) ? root.flowGraph.statusCounts : { ideas: 0, incubating: 0, inProgress: 0, completed: 0 }
            return [
              { label: "灵感 " + sc.ideas },
              { label: "未开始 " + sc.incubating },
              { label: "进行中 " + sc.inProgress },
              { label: "已完成 " + sc.completed }
            ]
          }
          delegate: Rectangle {
            required property var modelData
            implicitWidth: stTxt.implicitWidth + 12
            implicitHeight: 22
            radius: Math.max(3, Style.cornerRadius - 2)
            color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
            border.width: 1
            border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)
            Text {
              id: stTxt
              textFormat: Text.PlainText
              anchors.centerIn: parent
              text: modelData.label
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
            }
          }
        }

        // Tone filter chips
        Repeater {
          model: [
            { key: "all", label: "All " + root.summary.total, dot: root.accent },
            { key: "red", label: String(root.summary.red), dot: "#EF4444" },
            { key: "yellow", label: String(root.summary.yellow), dot: "#F59E0B" },
            { key: "green", label: String(root.summary.green), dot: "#10B981" }
          ]
          delegate: Rectangle {
            required property var modelData
            readonly property bool selected: root.toneFilter === modelData.key
            implicitWidth: chipRow.implicitWidth + 10
            implicitHeight: 22
            radius: Math.max(3, Style.cornerRadius - 2)
            color: selected ? Style.selectedFillFor(root.foreground, root.accent) : "transparent"
            border.width: 1
            border.color: selected ? root.accent : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.16)

            Row {
              id: chipRow
              anchors.centerIn: parent
              spacing: 4
              Rectangle {
                visible: modelData.key !== "all"
                width: 6; height: 6; radius: 3
                anchors.verticalCenter: parent.verticalCenter
                color: modelData.dot
              }
              Text {
                textFormat: Text.PlainText
                text: modelData.label
                color: selected ? root.foreground : root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.bodySmall
                font.bold: selected
              }
            }

            MouseArea {
              anchors.fill: parent
              cursorShape: Qt.PointingHandCursor
              onClicked: root.toneFilter = modelData.key
            }
          }
        }
      }

      // Unified 3-column WorkflowFlowMap (AI 协作端 -> 焦点项目 -> 交付与关注)
      Rectangle {
        id: flowMapBox
        visible: root.hubOnline
        Layout.fillWidth: true
        radius: Style.cornerRadius
        color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.03)
        border.width: 1
        border.color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.14)
        clip: true

        readonly property int sideMargin: 12
        readonly property int headerH: 28
        readonly property int leftColW: 146
        readonly property int rightColW: 194
        readonly property int channelGap: 44
        readonly property int leftColX: sideMargin
        readonly property int midColX: sideMargin + leftColW + channelGap
        readonly property int rightColX: Math.round(width - sideMargin - rightColW)
        readonly property int midColW: Math.round(Math.max(220, width - sideMargin * 2 - leftColW - rightColW - channelGap * 2))
        readonly property int clientH: 36
        readonly property int clientGap: 8
        readonly property int projH: 54
        readonly property int projGap: 8
        readonly property int outH: 54
        readonly property int outGap: 8

        readonly property int clientsCount: (root.flowGraph && root.flowGraph.clients) ? root.flowGraph.clients.length : 0
        readonly property int projectsCount: (root.flowGraph && root.flowGraph.projects) ? root.flowGraph.projects.length : 0
        readonly property int outputsCount: (root.flowGraph && root.flowGraph.outputs) ? root.flowGraph.outputs.length : 0
        readonly property real clientsSpan: clientsCount > 0 ? clientsCount * clientH + Math.max(0, clientsCount - 1) * clientGap : 0
        readonly property real projectsSpan: projectsCount > 0 ? projectsCount * projH + Math.max(0, projectsCount - 1) * projGap : 0
        readonly property real outputsSpan: outputsCount > 0 ? outputsCount * outH + Math.max(0, outputsCount - 1) * outGap : 0
        readonly property real bodySpan: Math.max(168, Math.max(clientsSpan, Math.max(projectsSpan, outputsSpan)))

        implicitHeight: Math.round(headerH + bodySpan + 16)

        function colNodeCenterY(count, idx, itemH, gap) {
          if (count <= 0) return headerH + bodySpan / 2
          var span = count * itemH + Math.max(0, count - 1) * gap
          var startY = headerH + 6 + Math.max(0, (bodySpan - span) / 2)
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
              text: "AI 协作端"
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
                text: "近 14 天"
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
            text: "焦点项目 (" + (root.flowGraph.projects ? root.flowGraph.projects.filter(function(p) { return !p.isPlaceholder }).length : 0) + "/" + (root.flowGraph.totalProjects || 0) + ")"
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
            text: "交付与关注"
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
              clientY[clients[ci].id] = flowMapBox.colNodeCenterY(clients.length, ci, flowMapBox.clientH, flowMapBox.clientGap)
            }
            var projectY = {}
            for (var pi = 0; pi < projects.length; pi++) {
              projectY[projects[pi].id] = flowMapBox.colNodeCenterY(projects.length, pi, flowMapBox.projH, flowMapBox.projGap)
            }
            var outputY = {}
            for (var oi = 0; oi < outputs.length; oi++) {
              outputY[outputs[oi].id] = flowMapBox.colNodeCenterY(outputs.length, oi, flowMapBox.outH, flowMapBox.outGap)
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

              var dx = Math.max(16, Math.abs(p3.x - p0.x) * 0.48)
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
              required property var modelData
              required property int index
              readonly property bool active: root.flowHighlight.filtering && !!root.flowHighlight.activeClients[modelData.id]
              readonly property bool faded: root.flowHighlight.filtering && !active
              x: 0
              y: flowMapBox.colNodeCenterY(flowMapBox.clientsCount, index, flowMapBox.clientH, flowMapBox.clientGap) - flowMapBox.clientH / 2
              width: flowMapBox.leftColW
              height: flowMapBox.clientH
              radius: Math.max(3, Style.cornerRadius - 1)
              opacity: faded ? 0.36 : 1.0
              color: active ? Style.selectedFillFor(root.foreground, root.accent) : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
              border.width: 1
              border.color: active ? root.accent : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.16)

              RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 8
                anchors.rightMargin: 10
                spacing: 5
                Rectangle {
                  width: 6; height: 6; radius: 3
                  color: modelData.color || "#7AA2F7"
                }
                Text {
                  textFormat: Text.PlainText
                  text: modelData.label
                  color: root.foreground
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.bodySmall
                  font.bold: modelData.sessions > 0
                  elide: Text.ElideRight
                  Layout.fillWidth: true
                }
                Rectangle {
                  visible: modelData.projectCount > 0
                  implicitWidth: pCntTxt.implicitWidth + 6
                  implicitHeight: 16
                  radius: 3
                  color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.08)
                  Text {
                    id: pCntTxt
                    textFormat: Text.PlainText
                    anchors.centerIn: parent
                    text: modelData.projectCount + "项"
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                }
                Text {
                  textFormat: Text.PlainText
                  text: String(modelData.sessions || 0)
                  color: modelData.sessions > 0 ? root.foreground : root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.bodySmall
                  font.bold: modelData.sessions > 0
                }
              }

              // Right-edge port socket
              Rectangle {
                x: parent.width - 3
                y: parent.height / 2 - 4
                width: 8; height: 8; radius: 4
                color: modelData.color || "#7AA2F7"
                border.width: 1.5
                border.color: root.surface
              }

              MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onEntered: { root.hoverKind = "client"; root.hoverNodeId = modelData.id; flowCanvas.requestPaint() }
                onExited: { if (root.hoverKind === "client" && root.hoverNodeId === modelData.id) { root.hoverKind = ""; root.hoverNodeId = ""; flowCanvas.requestPaint() } }
              }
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
              y: flowMapBox.colNodeCenterY(flowMapBox.projectsCount, index, flowMapBox.projH, flowMapBox.projGap) - flowMapBox.projH / 2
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
                anchors.leftMargin: 10
                anchors.rightMargin: 10
                anchors.topMargin: 6
                anchors.bottomMargin: 6
                spacing: 3

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 6
                  Rectangle {
                    width: 7; height: 7; radius: 4
                    color: modelData.health.color
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: modelData.name
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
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
                      text: modelData.health.openIssues > 0 ? ("Issue " + modelData.health.openIssues) : ("PR " + modelData.health.openPrs)
                      color: modelData.health.color
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.caption
                      font.bold: true
                    }
                  }
                  Text {
                    visible: modelData.percent !== null && modelData.percent !== undefined
                    textFormat: Text.PlainText
                    text: String(modelData.percent) + "%"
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
                    text: modelData.subtitle || modelData.health.reason
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Text {
                    visible: !modelData.isPlaceholder && (modelData.health.chats14d > 0 || modelData.health.tone === "red")
                    textFormat: Text.PlainText
                    text: modelData.health.tone === "red"
                      ? modelData.health.reason
                      : ("14天 " + modelData.health.chats14d + "次")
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
              y: flowMapBox.colNodeCenterY(flowMapBox.outputsCount, index, flowMapBox.outH, flowMapBox.outGap) - flowMapBox.outH / 2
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
                anchors.leftMargin: 10
                anchors.rightMargin: 10
                anchors.topMargin: 6
                anchors.bottomMargin: 6
                spacing: 3

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 6
                  Rectangle {
                    width: 6; height: 6; radius: 3
                    color: modelData.color
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: modelData.label
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bodySmall
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: String(modelData.value)
                    color: modelData.color
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    font.bold: true
                  }
                }

                Text {
                  textFormat: Text.PlainText
                  text: modelData.subtitle || ""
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
              }
            }
          }
        }
      }

      // Legend & Live SSE Readout Row (mirrors Image 2 bottom bar)
      RowLayout {
        visible: root.hubOnline
        Layout.fillWidth: true
        spacing: 8

        Rectangle {
          width: 6; height: 6; radius: 3
          color: root.livePulseActive ? root.accent : "#10B981"
        }
        Text {
          textFormat: Text.PlainText
          text: root.activeReadoutText()
          color: root.livePulseActive ? root.accent : root.dim
          font.family: root.fontFamily
          font.pixelSize: Style.font.caption
          elide: Text.ElideRight
          Layout.fillWidth: true
        }

        Repeater {
          model: [
            { color: "#EF4444", label: "Issue / 停滞≥10天" },
            { color: "#F59E0B", label: "待合并 PR" },
            { color: "#10B981", label: "无 PR/Issue · 活跃" }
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
              { id: "term", label: "Terminal", enabled: !!root.selectedProjectRow.localPath },
              { id: "capsule", label: "Capsule", enabled: true },
              { id: "status", label: Model.statusLabel(root.selectedProjectRow.status), enabled: true },
              { id: "gh", label: "GitHub", enabled: !!root.selectedProjectRow.githubRepo },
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
            text: "wp-hub daemon offline (" + root.hubUrl + ")"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            font.bold: true
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
          }
          Text {
            textFormat: Text.PlainText
            text: "Start the local wp-hub systemd user service or run the one-click Omarchy backend installer."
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
                text: "Start Service"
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
                text: "Install Backend"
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

      // Inline Quick Idea Capture
      RowLayout {
        visible: root.hubOnline
        Layout.fillWidth: true
        spacing: 6

        TextField {
          id: quickIdeaInput
          Layout.fillWidth: true
          placeholderText: "Capture idea... (Enter)"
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
          implicitWidth: saveIdeaTxt.implicitWidth + 14
          implicitHeight: 30
          radius: Style.cornerRadius
          color: root.accent
          Text {
            id: saveIdeaTxt
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: "Add"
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
            text: "Open WebApp"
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
            text: "Overlay"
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
            text: root.discoveringProjects ? "Scanning..." : "Scan Projects"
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
            text: root.loading ? "..." : "Refresh"
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.refreshAll()
          }
        }
      }
    }
  }
}
