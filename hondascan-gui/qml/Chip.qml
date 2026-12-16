import QtQuick
import com.hondascan.app

// A choice in a row of choices (a map's signal, a kind of service marker): the chosen one is inverted (ink block, ground-coloured
// words), a decisive change rather than a tint. Reachable by keyboard.
Rectangle {
    id: root
    property string text
    property bool on: false
    property bool dim: false
    signal clicked

    width: label.implicitWidth + 24
    height: 28
    color: on ? Theme.foreground : tap.hovered ? Theme.hover : Theme.card
    Behavior on color { enabled: !tap.down; ColorAnimation { duration: Theme.fast } }
    border.color: Theme.outline
    border.width: 1
    opacity: dim ? 0.55 : 1
    Text { id: label; anchors.centerIn: parent; text: root.text; color: root.on ? Theme.background : Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t12; weight: root.on ? Font.DemiBold : Font.Normal } }
    Tappable {
        id: tap
        anchors.fill: parent
        text: root.text
        Accessible.checkable: true
        Accessible.checked: root.on
        onClicked: root.clicked()
    }
}
