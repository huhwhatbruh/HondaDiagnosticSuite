import QtQuick
import com.hondascan.app

Column {
    id: root
    required property var groups
    property int groupIndex: 0
    property int caseIndex: 0
    property bool expanded: false
    readonly property var group: groups[groupIndex] || ({ cases: [] })
    readonly property var scenario: group.cases[caseIndex] || ({})
    spacing: 8

    Button {
        objectName: "examplesToggle"
        anchors.horizontalCenter: parent.horizontalCenter
        text: root.expanded ? "Hide service examples" : "Explore offline service examples"
        onClicked: root.expanded = !root.expanded
    }
    Rectangle {
        visible: root.expanded
        width: parent.width
        implicitHeight: content.implicitHeight + 28
        color: Theme.card
        border.color: Theme.edge
        Column {
            id: content
            x: 14; y: 14; width: parent.width - 28; spacing: 10
            Text {
                width: parent.width; wrapMode: Text.WordWrap
                text: "Simulated readings only. No commands are sent to a vehicle."
                color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t14 }
            }
            Flow {
                width: parent.width; spacing: 6
                Repeater {
                    model: root.groups
                    Button {
                        required property int index
                        required property var modelData
                        objectName: "serviceGroup" + index
                        text: modelData.title
                        primary: root.groupIndex === index
                        onClicked: { root.caseIndex = 0; root.groupIndex = index }
                    }
                }
            }
            Flow {
                width: parent.width; spacing: 6
                Repeater {
                    model: root.group.cases
                    Button {
                        required property int index
                        required property var modelData
                        objectName: "serviceCase" + index
                        text: modelData.name
                        primary: root.caseIndex === index
                        onClicked: root.caseIndex = index
                    }
                }
            }
            Text {
                width: parent.width; wrapMode: Text.WordWrap; textFormat: Text.PlainText
                text: root.scenario.sample || ""
                color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t14 }
            }
            Text {
                objectName: "exampleResult"
                width: parent.width; wrapMode: Text.WordWrap; textFormat: Text.PlainText
                text: root.scenario.result || ""
                color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.DemiBold }
            }
        }
    }
}
