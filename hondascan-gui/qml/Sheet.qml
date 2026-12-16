import QtQuick
import QtQuick.Controls.Basic
import com.hondascan.app

// The base of every dialog: modal, centred, the app behind it dimmed by an opaque matte scrim (no blur: figures behind
// frosted glass lose their contrast, and a dialog is read, not looked through). The sheet settles in from 0.98 on a critically
// damped spring and fades in; with reduce motion it only fades. A dialog built on it only sets its width, padding and contents.
Popup {
    id: root
    modal: true
    anchors.centerIn: Overlay.overlay
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    background: Rectangle {
        color: Theme.popover
        border { color: Theme.outline; width: 1 }
        Rectangle { width: parent.width; height: 4; color: Theme.red }   // the brand's one stripe across the head of the sheet
    }

    Overlay.modal: Rectangle {
        color: Theme.scrim
        Behavior on opacity { NumberAnimation { duration: Theme.fade } }
    }
    transformOrigin: Item.Center
    enter: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.normal; easing.type: Easing.OutCubic }
            SpringAnimation { property: "scale"; from: Theme.reduceMotion ? 1 : 0.98; to: 1; spring: Theme.panelSpring; damping: Theme.panelDamping; mass: 1; epsilon: 0.002 }
        }
    }
    exit: Transition {
        NumberAnimation { property: "opacity"; to: 0; duration: Theme.fade }
    }
}
