import QtQuick
import QtQuick.Controls.Basic as C
import com.hondascan.app

// Navigation: the overview, and every system found with its health at a glance.
Rectangle {
    id: root
    color: Theme.panel

    property string selected: "overview"   // "overview", "history", "perf" or a system key
    signal pick(string key)

    readonly property var ecus: JSON.parse(AppModel.ecus)
    readonly property var codes: JSON.parse(AppModel.dtcs)

    function stateOf(key) {
        const d = codes[key]
        if (!d || d.loading || d.dtcs === null || d.dtcs === undefined) return { n: 0, tone: "unknown" }
        const n = d.dtcs.length
        return { n: n, tone: d.dtcs.some(c => c.kind === "confirmed") ? "fault" : n > 0 ? "warn" : "ok" }
    }
    function toneColor(t) { return t === "fault" ? Theme.fault : t === "warn" ? Theme.warn : t === "ok" ? Theme.ok : Theme.mutedFg }
    function markOf(t) { return t === "fault" || t === "warn" || t === "ok" ? t : "off" }

    component NavRow: C.ItemDelegate {
        id: row
        property string key
        property string title
        property string sub
        property var badge: null    // {n, tone} or null
        readonly property bool active: root.selected === key
        width: root.width - 16
        height: sub !== "" ? 44 : 36
        padding: 0
        hoverEnabled: true
        text: title
        onClicked: root.pick(key)
        background: Rectangle {
            color: row.down ? Theme.hover : row.active ? Theme.accent : row.hovered ? Theme.muted : "transparent"
            Behavior on color { enabled: !row.down; ColorAnimation { duration: Theme.fast } }
            Rectangle {   // where you are: Honda red down the row's left edge
                width: 3; height: parent.height
                color: Theme.red
                visible: row.active
            }
            Rectangle {   // the keyboard focus ring
                anchors.fill: parent
                color: "transparent"
                border { color: Theme.focus; width: 2 }
                visible: row.visualFocus
            }
        }
        contentItem: Item {
            Column {
                anchors { left: parent.left; leftMargin: 12; verticalCenter: parent.verticalCenter }
                Text { text: row.title; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14; weight: row.active ? Font.DemiBold : Font.Normal } }
                Text { visible: row.sub !== ""; text: row.sub; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
            }
            Row {
                visible: row.badge !== null
                anchors { right: parent.right; rightMargin: 12; verticalCenter: parent.verticalCenter }
                spacing: 7
                Text {   // the count where there are codes, beside a mark whose shape is the state (StatusMark)
                    visible: row.badge !== null && row.badge.n > 0
                    anchors.verticalCenter: parent.verticalCenter
                    text: row.badge ? row.badge.n : ""
                    color: row.badge ? root.toneColor(row.badge.tone) : "transparent"
                    font { family: Theme.mono; pixelSize: Theme.t12; weight: Font.DemiBold; features: Theme.figures }
                }
                StatusMark {
                    anchors.verticalCenter: parent.verticalCenter
                    state: row.badge ? root.markOf(row.badge.tone) : "off"
                    size: 9
                }
            }
        }
        HoverHandler { enabled: parent.enabled; cursorShape: Qt.PointingHandCursor }
    }

    Flickable {   // a car with many systems scrolls
        id: list
        anchors { left: parent.left; right: parent.right; top: parent.top; bottom: foot.top; margins: 8 }
        contentWidth: width
        contentHeight: items.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
    Column {
        id: items
        width: list.width
        spacing: 2
        NavRow { key: "overview"; title: "Overview" }
        NavRow { key: "history"; title: "History" }
        NavRow { key: "perf"; title: "Performance" }
        Item { width: 1; height: 12 }
        Item {
            width: parent.width; height: 20
            Caption { anchors { left: parent.left; leftMargin: 12; verticalCenter: parent.verticalCenter } text: "Systems" }   // in line with the rows' titles
            Text {
                anchors { right: parent.right; rightMargin: 12; verticalCenter: parent.verticalCenter }   // and with their badges
                text: AppModel.scanning ? "Scanning…" : root.ecus.length > 0 ? root.ecus.length : ""
                color: Theme.mutedFg
                font { family: Theme.mono; pixelSize: Theme.t12; features: Theme.figures }
            }
        }
        Repeater {
            model: root.ecus
            NavRow {
                required property var modelData
                key: modelData.key
                title: modelData.name
                sub: modelData.shared ? "Powertrain computer" : ""
                badge: root.stateOf(modelData.key)
            }
        }
        Text {
            visible: root.ecus.length === 0 && !AppModel.scanning
            width: parent.width
            topPadding: 24
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: JSON.parse(AppModel.kline).mode ? "On the K-line, the systems that answer are listed in the overview." : "Connect and scan to list the car’s systems."
            color: Theme.mutedFg
            font { family: Theme.sans; pixelSize: Theme.t12 }
        }
    }
    }

    // The look, at the foot: Auto (the desktop's own setting, Night unless it says light), Day (light ground) or Night (dark
    // ground, the default), and reduce motion. Saved in gui.json.
    Column {
        id: foot
        anchors { left: parent.left; right: parent.right; bottom: parent.bottom; margins: 16 }
        spacing: 12
        Rectangle { width: parent.width; height: 1; color: Theme.border }
        Caption { text: "Display" }
        Row {
            id: looks
            width: parent.width
            spacing: -1   // neighbours share their 1 px rule
            readonly property var items: [{ id: "auto", label: "Auto" }, { id: "day", label: "Day" }, { id: "night", label: "Night" }]
            Repeater {
                model: looks.items
                Rectangle {
                    id: cell
                    required property var modelData
                    required property int index
                    readonly property bool on: AppModel.theme === modelData.id
                    width: (looks.width + 2) / 3; height: 32
                    color: on ? Theme.foreground : lookTap.hovered ? Theme.hover : Theme.card
                    Behavior on color { enabled: !lookTap.down; ColorAnimation { duration: Theme.fast } }
                    border { color: Theme.outline; width: 1 }
                    Text {
                        anchors.centerIn: parent
                        text: cell.modelData.label
                        color: cell.on ? Theme.background : Theme.foreground
                        font { family: Theme.sans; pixelSize: Theme.t12; weight: cell.on ? Font.DemiBold : Font.Normal }
                    }
                    Tappable {
                        id: lookTap
                        anchors.fill: parent
                        text: cell.modelData.label + " look"
                        Accessible.checkable: true
                        Accessible.checked: cell.on
                        onClicked: AppModel.chooseLook(cell.modelData.id, AppModel.reduceMotion)
                    }
                }
            }
        }
        Segmented {
            objectName: "displayUnits"
            width: parent.width
            items: [{ id: "imperial", label: "Imperial" }, { id: "metric", label: "Metric" }]
            current: AppModel.metric ? "metric" : "imperial"
            onPicked: id => AppModel.chooseMetric(id === "metric")
        }
        Check {
            text: "Reduce motion"
            checked: AppModel.reduceMotion
            onToggled: AppModel.chooseLook(AppModel.theme, checked)
        }
    }
    Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Theme.border }
}
