import QtQuick
import QtQuick.Controls.Basic as C
import com.hondascan.app

// The last step before something that drives or changes the car: held, not clicked. Press and hold (pointer, or Space on the
// keyboard) for Theme.hold ms while the face fills; let go early and it drains back and nothing happens. Never the default
// button, never on Return, never the red primary look (that is for safe actions). `activated` fires once the fill is full.
C.AbstractButton {
    id: root
    signal activated
    property real progress: 0

    implicitWidth: Math.max(140, label.implicitWidth + 32)
    implicitHeight: 32
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    opacity: enabled ? 1 : 0.45
    Accessible.role: Accessible.Button
    Accessible.name: text + ", press and hold"
    Accessible.description: "Hold for " + (Theme.hold / 1000).toFixed(1) + " seconds to confirm"

    NumberAnimation {
        id: fill
        target: root; property: "progress"; to: 1
        duration: Theme.hold * (1 - root.progress)
        onFinished: if (root.progress >= 1 && root.down) { root.activated(); drain.stop() }
    }
    NumberAnimation { id: drain; target: root; property: "progress"; to: 0; duration: 180; easing.type: Easing.OutCubic }
    onPressed: { drain.stop(); fill.restart() }
    onReleased: { fill.stop(); if (progress < 1) drain.restart() }
    onCanceled: { fill.stop(); drain.restart() }
    onEnabledChanged: if (!enabled) { fill.stop(); progress = 0 }

    background: Rectangle {
        color: root.hovered ? Theme.hover : Theme.card
        border { color: Theme.fault; width: 1 }
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        Rectangle {   // the fill: grows from the left while held
            width: parent.width * root.progress; height: parent.height
            color: Theme.faultFill
        }
        Rectangle {
            anchors { fill: parent; margins: -3 }
            color: "transparent"
            border { color: Theme.focus; width: 2 }
            visible: root.visualFocus
        }
    }
    contentItem: Item {
        Text {   // the words twice: dark over the empty part, light over the filled part, cut at the fill's edge
            id: label
            anchors.centerIn: parent
            text: root.progress > 0 && root.progress < 1 ? "Hold…" : root.text
            color: Theme.fault
            font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.DemiBold }
        }
        Item {
            width: parent.width * root.progress; height: parent.height
            clip: true
            Text {
                x: label.x; y: label.y
                text: label.text
                color: Theme.onFill
                font: label.font
            }
        }
    }
    HoverHandler { enabled: root.enabled; cursorShape: Qt.PointingHandCursor }
    C.ToolTip.visible: hovered && enabled
    C.ToolTip.delay: 500
    C.ToolTip.text: "Press and hold to confirm"
}
