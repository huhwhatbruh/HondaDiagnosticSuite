import QtQuick
import QtQuick.Controls.Basic
import com.hondascan.app

// The question asked before every actuator test and every write: what will happen, what must hold, and a guard in two steps
// (MIL-STD-1472's protection against starting it by accident): a box the person ticks arms it, then the confirm button is held
// for Theme.hold ms (HoldButton) rather than clicked; it is never the default button and Return never presses it. It is off
// until the box is ticked (and while `blocked`); the Rust side refuses an unticked request too.
Sheet {
    id: root
    property string title
    property string body
    property var lines: []          // monospace facts: what is sent, what is read back
    property var notes: []          // quieter sentences
    property string conditionsLead: ""
    property var conditions: []
    property string statusLine: ""  // e.g. the VIN line
    property bool statusBad: false
    property string tick
    property string confirmText: "Start"
    property bool blocked: false
    property bool ticked: false
    signal confirmed(bool ticked)

    width: 520
    padding: 20
    onAboutToShow: { ticked = false; go.progress = 0 }


    contentItem: Column {
        spacing: 8
        Text { width: parent.width; text: root.title; wrapMode: Text.WordWrap; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t18; weight: Font.DemiBold } }
        Text { width: parent.width; text: root.body; wrapMode: Text.WordWrap; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t14 } }
        Repeater { model: root.lines; Text { required property string modelData; width: root.width - 40; text: modelData; wrapMode: Text.WordWrap; color: Theme.foreground; font { family: Theme.mono; pixelSize: Theme.t12; features: Theme.figures } } }
        Repeater { model: root.notes; Text { required property string modelData; width: root.width - 40; text: modelData; wrapMode: Text.WordWrap; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } } }
        Text { visible: root.conditionsLead !== ""; width: parent.width; text: root.conditionsLead; wrapMode: Text.WordWrap; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t12 } }
        Repeater { model: root.conditions; Row { required property string modelData; spacing: 8
            Rectangle { y: 6; width: 4; height: 4; color: Theme.mutedFg }
            Text { width: root.width - 56; text: parent.modelData; wrapMode: Text.WordWrap; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } } } }
        StatusMark {
            visible: root.statusLine !== ""
            width: parent.width
            state: root.statusBad ? "fault" : "link"
            label: root.statusLine
            labelColor: root.statusBad ? Theme.fault : Theme.mutedFg
        }

        Check {
            wrap: true
            width: parent.width
            text: root.tick
            checked: root.ticked
            onToggled: root.ticked = checked
        }

        Item { width: 1; height: 4 }
        Row {
            anchors.right: parent.right
            spacing: 8
            Button { text: "Cancel"; onClicked: root.close() }
            HoldButton {
                id: go
                text: root.confirmText
                enabled: root.ticked && !root.blocked
                onActivated: { root.confirmed(root.ticked); root.close() }
            }
        }
    }
}
