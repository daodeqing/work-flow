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
  property var projectRows: []
  property var summary: ({ red: 0, yellow: 0, green: 0, total: 0, openPrs: 0, openIssues: 0 })
  property string toneFilter: "all"
  property string expandedProjectId: ""
  property string ideaDraft: ""
  property string feedbackText: ""
  property bool feedbackError: false

  readonly property var visibleRows: Model.filterProjectRows(projectRows, "", toneFilter)

  function showFeedback(text, isError) {
    feedbackText = text
    feedbackError = !!isError
    feedbackClearTimer.restart()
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
      httpJson("GET", "/api/v1/achievements/recent?days=14&limit=18", null, function(_pErr, pulse) {
        projectRows = Model.buildProjectRows(projects, pulse)
        summary = Model.summarizeHealthCounts(projectRows)
        loading = false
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
  onOpenedChanged: {
    if (opened) refreshAll()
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
        text: "WF"
        color: root.hubOnline ? root.barForeground : Qt.darker(root.barForeground, 1.6)
        font.family: root.fontFamily
        font.pixelSize: Style.font.bar
        font.bold: true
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
          text: String(root.summary.red)
          color: "#F87171"
          font.family: root.fontFamily
          font.pixelSize: Style.font.bar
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
          text: String(root.summary.yellow)
          color: "#FBBF24"
          font.family: root.fontFamily
          font.pixelSize: Style.font.bar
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
          text: String(root.summary.green)
          color: root.barForeground
          font.family: root.fontFamily
          font.pixelSize: Style.font.bar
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
    contentWidth: Style.space(380)
    contentHeight: Math.min(Style.space(520), popupBody.implicitHeight + Style.spacing.popupPadding * 2)

    ColumnLayout {
      id: popupBody
      width: popup.contentWidth - Style.spacing.popupPadding * 2
      spacing: Style.space(10)

      // Header row
      RowLayout {
        Layout.fillWidth: true
        spacing: Style.space(8)

        Text {
          text: "WORK FLOW"
          color: root.foreground
          font.family: root.fontFamily
          font.pixelSize: Style.font.title
          font.bold: true
          Layout.fillWidth: true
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
            implicitWidth: chipRow.implicitWidth + 12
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
                text: modelData.label
                color: selected ? root.foreground : root.dim
                font.family: root.fontFamily
                font.pixelSize: Math.max(11, Style.font.bar - 1)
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
            text: "wp-hub daemon offline (" + root.hubUrl + ")"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
            font.bold: true
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
          }
          Text {
            text: "Start the local wp-hub systemd user service or run the one-click Omarchy backend installer."
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Math.max(11, Style.font.bar - 1)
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
                anchors.centerIn: parent
                text: "Start Service"
                color: root.surface
                font.family: root.fontFamily
                font.pixelSize: Style.font.bar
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
                anchors.centerIn: parent
                text: "Install Backend"
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.bar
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

      // Project health list
      Flickable {
        visible: root.hubOnline
        Layout.fillWidth: true
        Layout.preferredHeight: Math.min(280, Math.max(88, projCol.implicitHeight))
        contentHeight: projCol.implicitHeight
        clip: true

        ColumnLayout {
          id: projCol
          width: parent.width
          spacing: 6

          Text {
            visible: root.visibleRows.length === 0
            text: root.projectRows.length === 0
              ? "No tracked projects yet. Open WebApp to discover local projects."
              : "No projects match this filter."
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
          }

          Repeater {
            model: root.visibleRows
            delegate: Rectangle {
              id: projCard
              required property var modelData
              readonly property bool expanded: root.expandedProjectId === modelData.id
              Layout.fillWidth: true
              implicitHeight: cardInner.implicitHeight + 14
              radius: Style.cornerRadius
              color: expanded
                ? Style.selectedFillFor(root.foreground, root.accent)
                : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.04)
              border.width: 1
              border.color: Qt.rgba(
                Qt.color(modelData.health.color).r,
                Qt.color(modelData.health.color).g,
                Qt.color(modelData.health.color).b,
                expanded ? 0.72 : 0.32
              )

              ColumnLayout {
                id: cardInner
                anchors.fill: parent
                anchors.margins: 7
                spacing: 6

                RowLayout {
                  Layout.fillWidth: true
                  spacing: 7

                  Rectangle {
                    width: 8; height: 8; radius: 4
                    color: modelData.health.color
                  }

                  Text {
                    text: modelData.name
                    color: root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.bar
                    font.bold: true
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                  }

                  Text {
                    text: modelData.health.reason
                    color: modelData.health.tone === "green" ? root.dim : modelData.health.color
                    font.family: root.fontFamily
                    font.pixelSize: Math.max(10, Style.font.bar - 1)
                  }
                }

                // Expandable quick action row
                RowLayout {
                  visible: projCard.expanded
                  Layout.fillWidth: true
                  spacing: 6

                  Repeater {
                    model: [
                      { id: "term", label: "Terminal", enabled: !!modelData.localPath },
                      { id: "capsule", label: "Capsule", enabled: true },
                      { id: "status", label: Model.statusLabel(modelData.status), enabled: true },
                      { id: "gh", label: "GitHub", enabled: !!modelData.githubRepo }
                    ]
                    delegate: Rectangle {
                      required property var modelData
                      visible: modelData.enabled
                      implicitWidth: actTxt.implicitWidth + 12
                      implicitHeight: 22
                      radius: Math.max(3, Style.cornerRadius - 2)
                      color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.08)
                      Text {
                        id: actTxt
                        anchors.centerIn: parent
                        text: modelData.label
                        color: root.foreground
                        font.family: root.fontFamily
                        font.pixelSize: Math.max(10, Style.font.bar - 1)
                      }
                      MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                          if (modelData.id === "term") root.openProjectTerminal(projCard.modelData)
                          else if (modelData.id === "capsule") root.copyCapsule(projCard.modelData)
                          else if (modelData.id === "status") root.cycleProjectStatus(projCard.modelData)
                          else if (modelData.id === "gh") root.openProjectGithub(projCard.modelData)
                        }
                      }
                    }
                  }
                }
              }

              MouseArea {
                anchors.fill: parent
                z: -1
                cursorShape: Qt.PointingHandCursor
                onClicked: root.expandedProjectId = expanded ? "" : modelData.id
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
          font.pixelSize: Style.font.bar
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
            anchors.centerIn: parent
            text: "Add"
            color: root.surface
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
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
        visible: root.feedbackText !== ""
        text: root.feedbackText
        color: root.feedbackError ? "#F87171" : "#34D399"
        font.family: root.fontFamily
        font.pixelSize: Math.max(10, Style.font.bar - 1)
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
            anchors.centerIn: parent
            text: "Open WebApp"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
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
            anchors.centerIn: parent
            text: "Overlay"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
          }
          MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.openOverlay("projects")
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
            anchors.centerIn: parent
            text: root.loading ? "..." : "Refresh"
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.bar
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
