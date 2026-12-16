import QtQuick
import com.hondascan.app

// The face of something to press: a flat block with a crisp 1 px edge, no shadow, no gradient, no rounding. Under the pointer
// its fill crossfades (90 ms); pressed it inverts at once (ink fill, 0 ms) so the press is felt before the release. `primary`
// is the Honda red one. `inverted` tells the caller's text to draw in the ground colour.
Rectangle {
    id: root
    property bool hovered: false
    property bool down: false
    property bool primary: false
    property bool focusRing: false
    readonly property bool inverted: down && enabled && !primary

    color: !enabled ? Theme.secondary
         : primary ? (down ? Theme.redPressed : hovered ? Theme.redHot : Theme.red)
         : down ? Theme.foreground : hovered ? Theme.hover : Theme.card
    Behavior on color { enabled: !root.down; ColorAnimation { duration: Theme.fast; easing.type: Easing.OutCubic } }
    border.width: 1
    border.color: !enabled ? Theme.border : primary ? Theme.redPressed : Theme.outline

    Rectangle {   // the focus ring, for the keyboard only: 2 px of ink, 2 px off the face
        anchors { fill: parent; margins: -4 }
        color: "transparent"
        border { color: Theme.focus; width: 2 }
        visible: root.focusRing
    }
}
