import QtQuick
import QtQuick.Shapes
import com.hondascan.app

// A state as colour, shape and (optionally) a word, so it reads the same with any colour vision (IEC 60073 / ISA-101):
//   "fault"  red, a triangle standing on its point       "warn"    amber, a diamond
//   "link"   blue, a circle (an operator step, a sync)   "ok"      quiet green, a solid square
//   "off"    faint, a hollow square (not read, offline)
// `blink` flashes the mark while an alarm is not acknowledged: 2 Hz for a fault, 0.8 Hz for a caution, never faster than
// 5 Hz, never with reduce motion; the word never blinks.
Row {
    id: root
    property string state: "off"
    property string label: ""          // the word beside the mark; empty for the mark alone
    property real size: 10
    property bool blink: false
    property color labelColor: Theme.mutedFg
    property int labelSize: Theme.t12
    spacing: 6

    readonly property color tone: state === "fault" ? Theme.fault : state === "warn" ? Theme.warn
                                 : state === "link" ? Theme.link : state === "ok" ? Theme.ok : Theme.faint
    readonly property string word: state === "fault" ? "Fault" : state === "warn" ? "Caution" : state === "link" ? "Action"
                                  : state === "ok" ? "OK" : "Not read"
    Accessible.role: Accessible.StaticText
    Accessible.name: label !== "" ? label : word

    Item {
        id: mark
        width: root.size; height: root.size
        anchors.verticalCenter: parent.verticalCenter
        property bool lit: true
        Timer {
            running: root.blink && !Theme.reduceMotion && (root.state === "fault" || root.state === "warn")
            interval: root.state === "fault" ? 250 : 625      // half periods: 2 Hz and 0.8 Hz
            repeat: true
            onTriggered: mark.lit = !mark.lit
            onRunningChanged: mark.lit = true
        }
        opacity: lit ? 1 : 0.15

        Shape {
            anchors.fill: parent
            visible: root.state === "fault" || root.state === "warn"
            preferredRendererType: Shape.CurveRenderer
            ShapePath {
                strokeColor: "transparent"
                fillColor: root.tone
                PathSvg {
                    path: root.state === "fault"
                        ? "M0 " + (root.size * 0.08) + " L" + root.size + " " + (root.size * 0.08) + " L" + (root.size / 2) + " " + (root.size * 0.95) + " Z"
                        : "M" + (root.size / 2) + " 0 L" + root.size + " " + (root.size / 2) + " L" + (root.size / 2) + " " + root.size + " L0 " + (root.size / 2) + " Z"
                }
            }
        }
        Rectangle {   // circle, solid square or hollow square
            visible: root.state === "link" || root.state === "ok" || root.state === "off"
            anchors.centerIn: parent
            width: root.state === "ok" ? root.size * 0.8 : root.size * 0.86; height: width
            radius: root.state === "link" ? width / 2 : 0
            color: root.state === "off" ? "transparent" : root.tone
            border { color: root.tone; width: root.state === "off" ? 1.5 : 0 }
        }
    }
    Text {
        visible: root.label !== ""
        anchors.verticalCenter: parent.verticalCenter
        text: root.label
        color: root.labelColor
        font { family: Theme.sans; pixelSize: root.labelSize; weight: Font.Medium }
    }
}
