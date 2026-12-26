import QtQuick
import com.hondascan.app

// All trouble codes of every system, in one list; nothing is read until the person chooses the systems (ReadCodesDialog).
Panel {
    id: root
    signal open(string key)
    signal readRequested

    readonly property var ecus: JSON.parse(AppModel.ecus)
    readonly property var state: JSON.parse(AppModel.dtcs)
    readonly property var rows: {
        let all = []
        for (const e of ecus) {
            const d = state[e.key]
            if (d && d.dtcs) for (const c of d.dtcs) all.push({ e: e, c: c })
        }
        return all
    }
    readonly property int confirmed: rows.filter(r => r.c.kind === "confirmed").length
    readonly property int pending: rows.filter(r => r.c.kind === "pending").length
    readonly property int stored: rows.filter(r => r.c.kind === "stored").length
    readonly property string countText: {
        const parts = []
        if (confirmed > 0) parts.push(confirmed + " confirmed")
        if (pending > 0) parts.push(pending + " pending")
        if (stored > 0) parts.push(stored + " stored")
        return parts.join(" · ")
    }
    readonly property bool reading: AppModel.scanning || ecus.some(e => (state[e.key] || {}).loading === true)
    readonly property var health: JSON.parse(AppModel.health)
    readonly property var unreadNames: health.unread || []
    readonly property var unavailable: health.unavailable || []

    title: "Trouble codes"
    note: ecus.length + (ecus.length === 1 ? " system" : " systems")
    action: [ Button { text: "Read codes"; enabled: root.ecus.length > 0; onClicked: root.readRequested() } ]

    readonly property color tone: reading ? Theme.mutedFg : confirmed > 0 ? Theme.fault : (rows.length > 0 || unreadNames.length > 0 || unavailable.length > 0 || ecus.length === 0) ? Theme.warn : Theme.ok
    readonly property string headline: reading ? "Reading…"
        : rows.length === 0 && unavailable.length > 0 ? "Partial scan"
        : ecus.length === 0 ? "No systems found"
        : rows.length === 0 && unreadNames.length === 0 ? "All clear"
        : rows.length === 0 ? unreadNames.length + " not read"
        : rows.length + " code" + (rows.length > 1 ? "s" : "")

    Column {
        width: parent.width
        Item {
            width: parent.width; height: 48
            Text { x: Theme.inset; anchors.verticalCenter: parent.verticalCenter; text: root.headline; color: root.tone; font { family: Theme.sans; pixelSize: Theme.t20; weight: Font.DemiBold } }
            Text {
                anchors { right: parent.right; rightMargin: Theme.inset; verticalCenter: parent.verticalCenter }
                visible: root.rows.length > 0 && root.countText !== ""
                text: root.countText
                color: Theme.mutedFg
                font { family: Theme.sans; pixelSize: Theme.t12 }
            }
        }
        Rectangle { width: parent.width; height: 1; color: Theme.border }
        Repeater {
            model: root.rows
            Rectangle {
                required property var modelData
                width: root.width - 2
                height: 34 + desc.implicitHeight
                color: tap.hovered ? Theme.muted : "transparent"
                StatusMark { x: Theme.inset; y: 15; size: 9; state: modelData.c.kind === "confirmed" ? "fault" : "warn" }
                Text { x: Theme.inset + 18; y: 8; text: modelData.c.full; color: Theme.foreground; font { family: Theme.mono; pixelSize: Theme.t14; weight: Font.DemiBold } }
                Text { anchors.right: parent.right; anchors.rightMargin: Theme.inset; y: 9; text: modelData.e.name; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
                Text { id: desc; x: Theme.inset + 18; y: 30; width: parent.width - 2 * Theme.inset - 18; text: modelData.c.text; color: Theme.mutedFg; wrapMode: Text.WordWrap; font { family: Theme.sans; pixelSize: Theme.t14 } }
                Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.border }
                Tappable { id: tap; anchors.fill: parent; text: modelData.c.full + ", " + modelData.e.name; onClicked: root.open(modelData.e.key) }
            }
        }
        Text {
            visible: root.unavailable.length > 0
            x: Theme.inset; width: parent.width - 2 * Theme.inset; topPadding: 12
            wrapMode: Text.WordWrap
            text: "Fault status unavailable for " + root.unavailable.join(", ") + "."
            color: Theme.warn
            font { family: Theme.sans; pixelSize: Theme.t12 }
        }
        Text {
            visible: root.unreadNames.length > 0 && !root.reading
            x: Theme.inset; width: parent.width - 2 * Theme.inset; topPadding: 12
            wrapMode: Text.WordWrap
            text: "Codes still unread for " + root.unreadNames.join(", ") + "."
            color: Theme.mutedFg
            font { family: Theme.sans; pixelSize: Theme.t12 }
        }
        Text {
            visible: root.ecus.length > 0 && root.rows.length === 0 && root.unreadNames.length === 0 && root.unavailable.length === 0 && !root.reading
            x: Theme.inset; topPadding: 12
            text: "No codes in the systems read."
            color: Theme.mutedFg
            font { family: Theme.sans; pixelSize: Theme.t12 }
        }
        Item { width: 1; height: 12 }
    }
}
