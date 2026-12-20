import QtQuick
import QtQuick.Controls.Basic as C
import com.hondascan.app

// A button: a flat block (ControlFace); "primary" is the Honda red one, kept for safe actions (a write or a test is a
// HoldButton). A real Controls Button underneath, so Tab, Space and the screen reader come from Qt; this draws it. On
// pointer-down it inverts and shrinks to 0.985 at once, stays there while held, and comes back on a critically damped spring
// (0.18 s) when let go.
C.Button {
    id: root
    property bool primary: false
    property string hint

    implicitWidth: contentItem.implicitWidth + leftPadding + rightPadding
    implicitHeight: 32
    leftPadding: 16
    rightPadding: 16
    hoverEnabled: true
    opacity: enabled ? 1 : 0.45

    CriticalSpring { id: press; to: root.down && !Theme.reduceMotion ? Theme.pressScale : 1; duration: Theme.pressDuration }
    onDownChanged: if (down && !Theme.reduceMotion) press.jump(Theme.pressScale)   // at once on pointer-down; the spring brings it back on release
    scale: press.value

    background: ControlFace {
        id: face
        enabled: root.enabled
        hovered: root.hovered
        down: root.down
        primary: root.primary
        focusRing: root.visualFocus
    }
    contentItem: Text {
        text: root.text
        color: root.primary ? Theme.redText : face.inverted ? Theme.background : Theme.foreground
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.Medium }
    }
    HoverHandler { enabled: root.enabled; cursorShape: Qt.PointingHandCursor }
    C.ToolTip.visible: hovered && hint !== ""
    C.ToolTip.delay: 500
    C.ToolTip.text: hint
}
