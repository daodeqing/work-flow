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

  Commons.Translations {
    id: strings
    directory: Qt.resolvedUrl("i18n")
  }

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
  property int ideaProjectIdx: 0 // 0 = Local (unbound), 1..N = projectRows[idx-1] (local), N+1 = Opt-in External AI Match (only when configured)
  property var decisionsProvider: Model.describeDecisionsProvider(null)
  property string statusKind: "" // "" | "offline" | "saveFailed"
  property string statusArg: ""

  readonly property int ideaTargetCount: projectRows.length + (decisionsProvider && decisionsProvider.configured ? 2 : 1)
  readonly property bool isExternalAiSelected: !!(decisionsProvider && decisionsProvider.configured && ideaProjectIdx === projectRows.length + 1)
  readonly property var filteredRows: Model.filterProjectRows(projectRows, queryText, "all")
  readonly property string statusNotice: {
    if (statusKind === "offline") return strings.t("overlay.offline").arg(statusArg)
    if (statusKind === "saveFailed") return strings.t("overlay.saveFailed").arg(statusArg)
    return ""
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

  function isValidHttpUrl(raw) {
    return /^https?:\/\/[^\s]+$/.test(String(raw || ""))
  }

  function open(payloadJson) {
    var payload = ({})
    try { payload = JSON.parse(payloadJson || "{}") } catch (e) { payload = ({}) }
    var candidateHub = ""
    if (payload.hubUrl) candidateHub = String(payload.hubUrl).replace(/\/+$/, "")
    else if (settings && settings.hubUrl) candidateHub = String(settings.hubUrl).replace(/\/+$/, "")
    if (candidateHub && isValidHttpUrl(candidateHub)) hubUrl = candidateHub
    if (payload.fontFamily) fontFamily = String(payload.fontFamily)
    mode = payload.mode === "projects" ? "projects" : "idea"

    opened = true
    queryText = ""
    ideaText = ""
    selectedProjectIdx = 0
    ideaProjectIdx = 0
    decisionsProvider = Model.describeDecisionsProvider(null)
    statusKind = ""
    statusArg = ""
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
    if (!isValidHttpUrl(hubUrl)) {
      statusKind = "offline"
      statusArg = hubUrl
      return
    }
    var xhr = new XMLHttpRequest()
    xhr.open("GET", hubUrl + "/api/v1/projects")
    xhr.setRequestHeader("Accept", "application/json")
    xhr.onreadystatechange = function() {
      if (xhr.readyState !== XMLHttpRequest.DONE) return
      var rawProjects = String(xhr.responseText || "")
      if (rawProjects.length > 2 * 1024 * 1024) {
        statusKind = "offline"
        statusArg = hubUrl
        return
      }
      if (xhr.status < 200 || xhr.status >= 300) {
        statusKind = "offline"
        statusArg = hubUrl
        return
      }
      var projects = []
      try { projects = JSON.parse(rawProjects || "[]") } catch (e) { projects = [] }
      var pXhr = new XMLHttpRequest()
      pXhr.open("GET", hubUrl + "/api/v1/achievements/recent?days=14&limit=18")
      pXhr.setRequestHeader("Accept", "application/json")
      pXhr.onreadystatechange = function() {
        if (pXhr.readyState !== XMLHttpRequest.DONE) return
        var pulse = null
        var rawPulse = String(pXhr.responseText || "")
        if (rawPulse.length <= 2 * 1024 * 1024 && pXhr.status >= 200 && pXhr.status < 300) {
          try { pulse = JSON.parse(rawPulse || "null") } catch (e) { pulse = null }
        }
        projectRows = Model.buildProjectRows(projects, pulse)
      }
      pXhr.send(null)

      var sXhr = new XMLHttpRequest()
      sXhr.open("GET", hubUrl + "/api/v1/settings")
      sXhr.setRequestHeader("Accept", "application/json")
      sXhr.onreadystatechange = function() {
        if (sXhr.readyState !== XMLHttpRequest.DONE) return
        var rawSettings = String(sXhr.responseText || "")
        if (rawSettings.length <= 2 * 1024 * 1024 && sXhr.status >= 200 && sXhr.status < 300) {
          var parsedSettings = null
          try { parsedSettings = JSON.parse(rawSettings || "null") } catch (e) { parsedSettings = null }
          decisionsProvider = Model.describeDecisionsProvider(parsedSettings)
          if (ideaProjectIdx >= ideaTargetCount) ideaProjectIdx = 0
        }
      }
      sXhr.send(null)
    }
    xhr.send(null)
  }

  function submitIdea() {
    var content = ideaText.trim()
    if (!content) return
    if (!isValidHttpUrl(hubUrl)) {
      statusKind = "offline"
      statusArg = hubUrl
      return
    }
    var useExternalAi = isExternalAiSelected
    var boundProjectId = (!useExternalAi && ideaProjectIdx >= 1 && ideaProjectIdx <= projectRows.length)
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
        statusKind = "saveFailed"
        statusArg = String(xhr.status)
      }
    }
    xhr.send(JSON.stringify({
      content: content,
      project_id: boundProjectId,
      auto_match_project: useExternalAi,
      tags: []
    }))
  }

  function openSelectedProject(inWebApp) {
    if (filteredRows.length === 0) return
    var idx = Math.max(0, Math.min(selectedProjectIdx, filteredRows.length - 1))
    var row = filteredRows[idx]
    if (inWebApp || !row.localPath) {
      if (!isValidHttpUrl(hubUrl)) return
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
            textFormat: Text.PlainText
            text: root.mode === "idea" ? strings.t("overlay.titleIdea") : strings.t("overlay.titleProjects")
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.title
            font.bold: true
            Layout.fillWidth: true
          }

          Repeater {
            model: [
              { id: "idea", label: strings.t("overlay.tabIdea") },
              { id: "projects", label: strings.t("overlay.tabProjects") }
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
                textFormat: Text.PlainText
                anchors.centerIn: parent
                text: modelData.label
                color: active ? root.background : root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.body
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
            placeholderText: strings.t("overlay.ideaPlaceholder")
            text: root.ideaText
            onTextChanged: root.ideaText = text
            onAccepted: root.submitIdea()
            Keys.onTabPressed: {
              root.ideaProjectIdx = (root.ideaProjectIdx + 1) % Math.max(1, root.ideaTargetCount)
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
              textFormat: Text.PlainText
              text: strings.t("overlay.projectLabel").arg(
                root.isExternalAiSelected
                  ? strings.t("overlay.autoProject").arg(root.decisionsProvider.label)
                  : (root.ideaProjectIdx >= 1 && root.ideaProjectIdx <= root.projectRows.length
                    ? root.projectRows[root.ideaProjectIdx - 1].name
                    : strings.t("overlay.generalProject"))
              )
              color: root.isExternalAiSelected ? "#F59E0B" : root.accent
              font.family: root.fontFamily
              font.pixelSize: Style.font.body
              elide: Text.ElideRight
              Layout.fillWidth: true
            }
            Text {
              textFormat: Text.PlainText
              text: strings.t("overlay.ideaHint")
              color: Qt.darker(root.foreground, 1.5)
              font.family: root.fontFamily
              font.pixelSize: Style.font.bodySmall
            }
          }

          Text {
            textFormat: Text.PlainText
            visible: root.isExternalAiSelected
            text: strings.t("idea.externalAiDisclosure").arg(root.decisionsProvider.label)
            color: "#F59E0B"
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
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
            placeholderText: strings.t("overlay.searchPlaceholder")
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
                      textFormat: Text.PlainText
                      text: modelData.name
                      color: root.foreground
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.body
                      font.bold: isSelected
                      elide: Text.ElideRight
                      Layout.fillWidth: true
                    }
                    Text {
                      textFormat: Text.PlainText
                      text: root.formatHealthReason(modelData.health)
                      color: modelData.health.tone === "green"
                        ? Qt.darker(root.foreground, 1.45)
                        : modelData.health.color
                      font.family: root.fontFamily
                      font.pixelSize: Style.font.bodySmall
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
          textFormat: Text.PlainText
          visible: root.statusNotice !== ""
          text: root.statusNotice
          color: "#F87171"
          font.family: root.fontFamily
          font.pixelSize: Style.font.bodySmall
        }
      }
    }
  }
}
