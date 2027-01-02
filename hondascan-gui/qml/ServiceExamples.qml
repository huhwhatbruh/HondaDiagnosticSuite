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
    property int revision: 0
    property string answer: ""
    signal check(string readings, int revision)
    function showResult(token, message) {
        if (token === revision) answer = message
    }
    function submit() {
        const line = readings.text.trim()
        if (line.length === 0) return
        if (line.length > 1024 || line.split(/\s/)[0] !== group.input.split(" ")[0]) {
            answer = "Use the selected sample format and up to 1,024 characters."
            return
        }
        ++revision
        answer = "Checking readings…"
        check(line, revision)
    }
    onGroupChanged: readings.text = group.cases[0]?.input || group.input || ""
    onExpandedChanged: if (!expanded) {
        ++revision
        answer = ""
        readings.text = scenario.input || group.input || ""
    }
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
                        onClicked: {
                            root.caseIndex = index
                            readings.text = modelData.input || root.group.input || ""
                        }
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
            Rectangle { width: parent.width; height: 1; color: Theme.edge }
            Text {
                width: parent.width; wrapMode: Text.WordWrap
                text: "Check supplied readings offline"
                color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.DemiBold }
            }
            Text {
                objectName: "readingsFormat"
                width: parent.width; wrapMode: Text.WordWrap; textFormat: Text.PlainText
                text: root.group.format || ""
                color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t14 }
            }
            Field {
                id: readings
                objectName: "offlineReadings"
                width: parent.width
                Accessible.name: "Supplied readings"
                // Overlong input must fail intact, never accept a truncated frame.
                onTextChanged: { ++root.revision; root.answer = "" }
                onAccepted: root.submit()
            }
            Flow {
                width: parent.width; spacing: 6
                Button {
                    objectName: "checkReadings"
                    text: "Check readings"
                    enabled: readings.text.trim().length > 0
                    onClicked: root.submit()
                }
                Button {
                    text: "Restore sample"
                    onClicked: readings.text = root.scenario.input || root.group.input || ""
                }
                Button {
                    objectName: "appendPat"
                    text: "Add Element sample"
                    visible: root.group.input?.startsWith("pat ") ?? false
                    readonly property var samples: readings.text.trim().split(/\s*>\s*/)
                    readonly property string copyText: " > " + samples[samples.length - 1].replace(/^pat\s+/, "")
                    enabled: /^pat\s+05\s+[0-9a-f]{2}\s+71\s+(12|21|b5|b6)\s/i.test(readings.text.trim())
                        && !readings.text.includes("|") && !readings.text.includes("/") && samples.length < 8
                        && readings.text.length + copyText.length <= 1024
                    onClicked: readings.text += copyText
                }
                Button {
                    objectName: "comparePacket"
                    visible: !!root.scenario.input && root.scenario.input.startsWith("packet ")
                    text: "Compare two replies"
                    enabled: !readings.text.includes("/") && readings.text.trim().startsWith("packet ")
                    onClicked: {
                        const fields = readings.text.trim().split(/\s+/)
                        readings.text += " / " + fields.slice(2).join(" ")
                    }
                }
            }
            Text {
                objectName: "readingResult"
                width: parent.width; wrapMode: Text.WordWrap; textFormat: Text.PlainText
                visible: text.length > 0; text: root.answer
                color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14 }
            }
        }
    }
}
