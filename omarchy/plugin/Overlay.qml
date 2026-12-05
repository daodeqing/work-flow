import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// Omarchy Quattro fullscreen keyboard-first overlay for Work Flow.
// Summon via Hyprland shortcuts:
//   Super+Shift+I -> omarchy-shell shell toggle daodeqing.work-flow '{"mode":"idea"}'
//   Super+Shift+W -> omarchy-shell shell toggle daodeqing.work-flow '{"mode":"projects"}'
Item {
  id: root

  property string omarchyPath: Quickshell.env("OMARCHY_PATH")
  property var shell: null
  property var manifest: null
  property var settings: ({})

  property bool opened: false
  property string mode: "idea" // "idea" | "projects"
  property string hubUrl: "http://127.0.0.1:18420"
  property string fontFamily: Style.font.menuFamily

  property color background: Commons.Color.menu.background
  property color foreground: Commons.Color.menu.text
  property color border: Commons.Color.menu.border
  property color accent: Commons.Color.accent
  property color scrim: Commons.Color.menu.scrim
  readonly property int cornerRadius: Style.cornerRadius

  property var projectRows: []
  property string queryText: ""
  property string ideaText: ""
  property int selectedProjectIdx: 0
  property int ideaProjectIdx: 0 // 0 = General, 1..N = projectRows[idx-1]
  property string statusNotice: ""

  readonly property var filteredRows: Model.filterProjectRows(projectRows, queryText, "all")

  function open(payloadJson) {
    var payload = ({})
    try { payload = JSON.parse(payloadJson || "{}") } catch (e) { payload = ({}) }
    if (payload.hubUrl) hubUrl = String(payload.hubUrl).replace(/\/+$/, "")
    else if (settings && settings.hubUrl) hubUrl = String(settings.hubUrl).replace(/\/+$/, "")
    if (payload.fontFamily) fontFamily = payload.fontFamily
    mode = payload.mode === "projects" ? "projects" : "idea"

    opened = true
    queryText = ""
    ideaText = ""
    selectedProjectIdx = 0
    ideaProjectIdx = 0
    statusNotice = ""
    fetchProjects()
    Qt.callLater(function() {
      if (mode === "idea") ideaField.forceActiveFocus()
      else searchField.forceActiveFocus()
    })
  }

  function close() {
    opened = false
  }

  function dismiss() {
    opened = false
    if (root.shell && typeof root.shell.hide === "function") {
      root.shell.hide((root.manifest && root.manifest.id) || "daodeqing.work-flow")
    }
  }

  function toggle(payloadJson) {
    if (opened) dismiss()
    else open(payloadJson || "{}")
  }

  function fetchProjects() {
    var xhr = new XMLHttpRequest()
    xhr.open("GET", hubUrl + "/api/v1/projects")
    xhr.setRequestHeader("Accept", "application/json")
    xhr.onreadystatechange = function() {
      if (xhr.readyState !== XMLHttpRequest.DONE) return
      if (xhr.status < 200 || xhr.status >= 300) {
        statusNotice = "wp-hub offline (" + hubUrl + ")"
        return
      }
      var projects = []
      try { projects = JSON.parse(xhr.responseText || "[]") } catch (e) { projects = [] }
      var pXhr = new XMLHttpRequest()
      pXhr.open("GET", hubUrl + "/api/v1/achievements/recent?days=14&limit=18")
      pXhr.setRequestHeader("Accept", "application/json")
      pXhr.onreadystatechange = function() {
        if (pXhr.readyState !== XMLHttpRequest.DONE) return
        var pulse = null
        if (pXhr.status >= 200 && pXhr.status < 300) {
          try { pulse = JSON.parse(pXhr.responseText || "null") } catch (e) { pulse = null }
        }
        projectRows = Model.buildProjectRows(projects, pulse)
      }
      pXhr.send(null)
    }
    xhr.send(null)
  }

  function submitIdea() {
    var content = ideaText.trim()
    if (!content) return
    var boundProjectId = ideaProjectIdx > 0 && ideaProjectIdx <= projectRows.length
      ? projectRows[ideaProjectIdx - 1].id
      : null
    var xhr = new XMLHttpRequest()
    xhr.open("POST", hubUrl + "/api/v1/ideas")
    xhr.setRequestHeader("Content-Type", "application/json")
    xhr.onreadystatechange = function() {
      if (xhr.readyState !== XMLHttpRequest.DONE) return
      if (xhr.status >= 200 && xhr.status < 300) {
        dismiss()
      } else {
        statusNotice = "Save failed (HTTP " + xhr.status + ")"
      }
    }
    xhr.send(JSON.stringify({
      content: content,
      project_id: boundProjectId,
      tags: []
    }))
  }

  function openSelectedProject(inWebApp) {
    if (filteredRows.length === 0) return
    var idx = Math.max(0, Math.min(selectedProjectIdx, filteredRows.length - 1))
    var row = filteredRows[idx]
    if (inWebApp || !row.localPath) {
      var targetUrl = hubUrl + "/?surface=omarchy"
      Quickshell.execDetached([
        "bash", "-c",
        "if command -v omarchy-launch-or-focus-webapp >/dev/null 2>&1; then omarchy-launch-or-focus-webapp \"Work Flow\" \"$1\"; else xdg-open \"$1\"; fi",
        "_", targetUrl
      ])
    } else {
      Quickshell.execDetached(["bash", "-c", "cd \"$1\" && omarchy-launch-terminal", "_", String(row.localPath)])
    }
    dismiss()
  }

  PanelWindow {
    id: overlayWindow
    visible: root.opened
    anchors.top: true
    anchors.bottom: true
    anchors.left: true
    anchors.right: true
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: root.opened ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

    Rectangle {
      anchors.fill: parent
      color: root.scrim
      MouseArea {
        anchors.fill: parent
        onClicked: root.dismiss()
      }
    }

    Rectangle {
      id: card
      anchors.centerIn: parent
      width: Math.min(540, parent.width - Style.gapsOut * 4)
      implicitHeight: cardCol.implicitHeight + 28
      radius: root.cornerRadius
      color: root.background
      border.width: Math.max(1, Style.space(2))
      border.color: root.border

      Keys.onEscapePressed: root.dismiss()

      ColumnLayout {
        id: cardCol
        anchors.fill: parent
        anchors.margins: 14
        spacing: 10

        // Mode switcher header
        RowLayout {
          Layout.fillWidth: true
          spacing: 8

          Text {
            text: root.mode === "idea" ? "CAPTURE IDEA" : "WORK FLOW PROJECTS"
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            font.bold: true
            Layout.fillWidth: true
          }

          Repeater {
            model: [
              { id: "idea", label: "Idea" },
              { id: "projects", label: "Projects" }
            ]
            delegate: Rectangle {
              required property var modelData
              readonly property bool active: root.mode === modelData.id
              implicitWidth: mLbl.implicitWidth + 14
              implicitHeight: 24
              radius: Math.max(3, root.cornerRadius - 2)
              color: active ? root.accent : "transparent"
              border.width: 1
              border.color: active ? root.accent : root.border

              Text {
                id: mLbl
                anchors.centerIn: parent
                text: modelData.label
                color: active ? root.background : root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.bar
                font.bold: active
              }

              MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: {
                  root.mode = modelData.id
                  Qt.callLater(function() {
                    if (root.mode === "idea") ideaField.forceActiveFocus()
                    else searchField.forceActiveFocus()
                  })
                }
              }
            }
          }
        }

        // Mode A: Quick Idea Capture
        ColumnLayout {
          visible: root.mode === "idea"
          Layout.fillWidth: true
          spacing: 8

          TextField {
            id: ideaField
            Layout.fillWidth: true
            placeholderText: "Write your idea... (Enter to save, Tab to bind project, Esc to close)"
            text: root.ideaText
            onTextChanged: root.ideaText = text
            onAccepted: root.submitIdea()
            Keys.onTabPressed: {
              root.ideaProjectIdx = (root.ideaProjectIdx + 1) % (root.projectRows.length + 1)
            }
            Keys.onEscapePressed: root.dismiss()
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            color: root.foreground
            placeholderTextColor: Qt.darker(root.foreground, 1.55)
            background: Rectangle {
              radius: root.cornerRadius
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.06)
              border.width: 1
              border.color: ideaField.activeFocus ? root.accent : root.border
            }
          }

          RowLayout {
            Layout.fillWidth: true
            Text {
              text: "Project: " + (
                root.ideaProjectIdx > 0 && root.ideaProjectIdx <= root.projectRows.length
                  ? root.projectRows[root.ideaProjectIdx - 1].name
                  : "General (unbound)"
              )
              color: root.accent
              font.family: root.fontFamily
              font.pixelSize: Style.font.bar
              Layout.fillWidth: true
            }
            Text {
              text: "Tab cycle · Enter save · Esc close"
              color: Qt.darker(root.foreground, 1.5)
              font.family: root.fontFamily
              font.pixelSize: Math.max(10, Style.font.bar - 1)
            }
          }
        }

        // Mode B: Project Health Spotlight
        ColumnLayout {
          visible: root.mode === "projects"
          Layout.fillWidth: true
          spacing: 8

          TextField {
            id: searchField
            Layout.fillWidth: true
            placeholderText: "Filter projects... (Enter terminal, Ctrl+Enter WebApp, Esc close)"
            text: root.queryText
            onTextChanged: {
              root.queryText = text
              root.selectedProjectIdx = 0
            }
            Keys.onDownPressed: {
              if (root.filteredRows.length > 0)
                root.selectedProjectIdx = (root.selectedProjectIdx + 1) % root.filteredRows.length
            }
            Keys.onUpPressed: {
              if (root.filteredRows.length > 0)
                root.selectedProjectIdx = (root.selectedProjectIdx - 1 + root.filteredRows.length) % root.filteredRows.length
            }
            Keys.onReturnPressed: function(ev) {
              root.openSelectedProject((ev.modifiers & Qt.ControlModifier) !== 0)
            }
            Keys.onEscapePressed: root.dismiss()
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            color: root.foreground
            placeholderTextColor: Qt.darker(root.foreground, 1.55)
            background: Rectangle {
              radius: root.cornerRadius
              color: Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.06)
              border.width: 1
              border.color: searchField.activeFocus ? root.accent : root.border
            }
          }

          Flickable {
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(300, Math.max(60, resultsCol.implicitHeight))
            contentHeight: resultsCol.implicitHeight
            clip: true

            ColumnLayout {
              id: resultsCol
              width: parent.width
              spacing: 5

              Repeater {
                model: root.filteredRows
                delegate: Rectangle {
                  required property var modelData
                  required property int index
                  readonly property bool isSelected: index === root.selectedProjectIdx
                  Layout.fillWidth: true
                  implicitHeight: 34
                  radius: Math.max(3, root.cornerRadius - 2)
                  color: isSelected
                    ? Style.selectedFillFor(root.foreground, root.accent)
                    : Qt.rgba(root.foreground.r, root.foreground.g, root.foreground.b, 0.03)
                  border.width: 1
                  border.color: isSelected ? root.accent : "transparent"

                  RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 10
                    anchors.rightMargin: 10
                    spacing: 8

                    Rectangle {
                      width: 8; height: 8; radius: 4
                      color: modelData.health.color
                    }
                    Text {
                      text: modelData.name
                      color: root.foreground
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.bar
                      font.bold: isSelected
                      elide: Text.ElideRight
                      Layout.fillWidth: true
                    }
                    Text {
                      text: modelData.health.reason
                      color: modelData.health.tone === "green"
                        ? Qt.darker(root.foreground, 1.45)
                        : modelData.health.color
                      font.family: root.fontFamily
                      font.pixelSize: Math.max(10, Style.font.bar - 1)
                    }
                  }

                  MouseArea {
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onEntered: root.selectedProjectIdx = index
                    onClicked: root.openSelectedProject(false)
                  }
                }
              }
            }
          }
        }

        Text {
          visible: root.statusNotice !== ""
          text: root.statusNotice
          color: "#F87171"
          font.family: root.fontFamily
          font.pixelSize: Math.max(10, Style.font.bar - 1)
        }
      }
    }
  }
}
