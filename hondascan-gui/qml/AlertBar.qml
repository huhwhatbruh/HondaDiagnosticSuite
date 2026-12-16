import QtQuick
import com.hondascan.app

// The warnings under the header, as inset notices; the screen below slides when one comes or goes. The backend decides what is
// a warning (hondascan/src/alerts.rs). A notice carries its status as a shape, a colour and a word. A new one's mark flashes
// (fault 2 Hz, caution 0.8 Hz) until it is acknowledged by a click on it, then holds steady; the words never flash.
Item {
    id: root
    readonly property var alerts: { const s = JSON.parse(AppModel.status); return s.alerts ? s.alerts : [] }
    property var shown: []
    property var acked: ({})      // title -> true once clicked; an alert that goes and comes back flashes again
    onAlertsChanged: {
        if (alerts.length > 0) shown = alerts
        const keep = {}
        for (const a of alerts) if (acked[a.title]) keep[a.title] = true
        acked = keep
    }

    readonly property real row: 42   // a 34 px notice and 8 px between it and the next
    implicitHeight: alerts.length === 0 ? 0 : row * shown.length + 8
    height: implicitHeight
    Behavior on height { enabled: !Theme.reduceMotion; SpringAnimation { spring: Theme.panelSpring; damping: Theme.panelDamping; mass: 1; epsilon: 0.25 } }
    clip: true

    Repeater {
        model: root.shown
        Rectangle {
            required property int index
            required property var modelData
            readonly property bool fault: modelData.level === "fault"
            readonly property color tone: fault ? Theme.fault : Theme.warn
            x: 8; y: 8 + index * root.row
            width: root.width - 16; height: root.row - 8
            color: Theme.card
            border { color: tone; width: 1 }
            Rectangle { width: 4; height: parent.height; color: parent.tone }   // the state's colour down the notice's edge
            StatusMark {
                x: 16; anchors.verticalCenter: parent.verticalCenter
                state: fault ? "fault" : "warn"
                label: fault ? "FAULT" : "CAUTION"
                labelColor: tone
                size: 12
                blink: !root.acked[modelData.title]
            }
            Text { x: 120; anchors.verticalCenter: parent.verticalCenter; width: parent.width - 134; elide: Text.ElideRight; text: modelData.text; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14 } }
            TapHandler { onTapped: { const a = Object.assign({}, root.acked); a[modelData.title] = true; root.acked = a } }
            Accessible.role: Accessible.AlertMessage
            Accessible.name: modelData.title + ". " + modelData.text
        }
    }
}
