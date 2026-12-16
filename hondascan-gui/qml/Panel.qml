import QtQuick
import com.hondascan.app

// A pane: one hard box (things inside one outline belong together), a title strip (title left, note right, an optional
// action) over the content. Flat and opaque: no rounding, no gradient, no shadow.
Item {
    id: root
    property string title
    property string note
    default property alias content: body.data
    property alias action: actionSlot.data

    implicitHeight: bar.height + body.childrenRect.height + 2

    Rectangle {
        anchors.fill: parent
        color: Theme.card
        border.color: Theme.edge
        border.width: 1
    }
    Item {
        id: bar
        x: 1; y: 1
        width: parent.width - 2
        height: 40
        Rectangle { x: Theme.inset - 1; anchors.verticalCenter: parent.verticalCenter; width: 4; height: 12; color: Theme.foreground; visible: root.title !== "" }
        Caption { anchors { left: parent.left; leftMargin: Theme.inset + 8; verticalCenter: parent.verticalCenter } text: root.title }
        Row {
            id: actionSlot
            anchors { right: parent.right; rightMargin: Theme.inset; verticalCenter: parent.verticalCenter }
            spacing: 8
            Text {
                anchors.verticalCenter: parent.verticalCenter
                visible: root.note !== ""
                text: root.note
                color: Theme.mutedFg
                font { family: Theme.sans; pixelSize: Theme.t12 }
            }
        }
    }
    Rectangle { x: 1; y: bar.height; width: parent.width - 2; height: 1; color: Theme.border }
    Item {
        id: body
        x: 1; y: bar.height + 1
        width: parent.width - 2
        height: childrenRect.height
    }
}
