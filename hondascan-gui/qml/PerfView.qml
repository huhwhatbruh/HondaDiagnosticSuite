import QtQuick
import com.hondascan.app

// Performance: speed, engine speed and g now; power and temperatures (the numbers are made in perf.rs).
Column {
    id: root
    spacing: 12
    readonly property var d: JSON.parse(AppModel.perf)
    readonly property bool has: d.message === ""
    readonly property var runs: d.runs || []
    readonly property var stats: d.stats || []

    Panel {
        width: parent.width
        title: "Performance"
        note: root.has ? root.d.note : ""
        Item {
            width: parent.width
            height: root.has ? dials.height : 40
            Text {
                visible: !root.has
                x: Theme.inset; anchors.verticalCenter: parent.verticalCenter
                text: root.d.message || ""
                color: Theme.mutedFg
                font { family: Theme.sans; pixelSize: Theme.t14 }
            }
            Row {
                id: dials
                visible: root.has
                width: parent.width
                height: speed.fitHeight(side) + 56
                readonly property real cell: width / 3
                readonly property real side: Math.max(0, Math.min(cell - 2 * Theme.inset, 320))
                Item {
                    width: dials.cell; height: dials.height
                    Gauge { id: speed; anchors.centerIn: parent; width: dials.side; height: fitHeight(width); label: "Speed"; fig: root.d.speed || ({}); fallbackMax: 140 }
                }
                Item {
                    width: dials.cell; height: dials.height
                    GMeter { x: Theme.inset; y: 12; width: parent.width - 2 * Theme.inset; height: parent.height - 62; g: root.d.g || ({}) }
                    Column {
                        anchors { horizontalCenter: parent.horizontalCenter; bottom: parent.bottom; bottomMargin: 10 }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: (root.d.g && root.d.g.source) || ""; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t12 } }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; width: dials.cell - 16; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; text: (root.d.g && root.d.g.peaks) || ""; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
                    }
                }
                Item {
                    width: dials.cell; height: dials.height
                    Gauge { anchors.centerIn: parent; width: dials.side; height: fitHeight(width); label: "Engine"; fig: root.d.rpm || ({}); fallbackMax: 8000 }
                }
            }
        }
    }

    Panel {
        visible: root.has
        width: parent.width
        title: "Power and temperatures"
        Item {
            id: grid
            width: parent.width
            readonly property int cols: width > 900 ? 6 : 3
            height: Math.ceil(root.stats.length / cols) * 66
            Repeater {
                model: 6   // fixed, so the cells stay between updates
                Item {
                    id: cell
                    required property int index
                    readonly property var s: index < root.stats.length ? root.stats[index] : null
                    visible: s !== null
                    x: (index % grid.cols) * width
                    y: Math.floor(index / grid.cols) * 66
                    width: grid.width / grid.cols; height: 66
                    Text { x: Theme.inset; y: 12; text: cell.s ? cell.s.label : ""; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
                    Row {
                        x: Theme.inset; y: 30; spacing: 6
                        Text { id: val; text: cell.s ? cell.s.text : ""; color: Theme.tone(cell.s ? cell.s.tone : 0); font { family: Theme.sans; pixelSize: Theme.t20; weight: Font.DemiBold; features: Theme.figures } }
                        Text { text: cell.s ? cell.s.unit : ""; color: Theme.mutedFg; anchors.baseline: val.baseline; font { family: Theme.sans; pixelSize: Theme.t12 } }
                    }
                    Rectangle { visible: cell.index < root.stats.length - 1 && (cell.index + 1) % grid.cols !== 0; anchors.right: parent.right; width: 1; height: parent.height; color: Theme.border }
                    Rectangle { visible: grid.cols === 3 && cell.index < 3 && root.stats.length > 3; anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.border }
                    Accessible.name: s ? s.label + " " + s.text + " " + s.unit : ""
                    Accessible.description: s ? s.hint : ""
                }
            }
        }
    }

    Panel {
        visible: root.has
        width: parent.width
        title: "Timed runs"
        action: Button { objectName: "resetPeaks"; text: "Reset times and peaks"; implicitHeight: 28; onClicked: AppModel.perfReset(); hint: "Clear the times and peaks" }
        Column {
            width: parent.width
            Text {
                x: Theme.inset; width: parent.width - 2 * Theme.inset
                topPadding: 8; bottomPadding: 8
                verticalAlignment: Text.AlignVCenter
                wrapMode: Text.WordWrap
                text: "Each run starts and stops by itself: come to a stop, then go. Closed road or track only. ~ marks a run with a pause in the readings."
                color: Theme.mutedFg
                font { family: Theme.sans; pixelSize: Theme.t12 }
            }
            Item {
                width: parent.width; height: 24
                Caption { x: Theme.inset; text: "Run" }
                Caption { x: parent.width * 0.34; text: "Last" }
                Caption { x: parent.width * 0.67; text: "Best" }
            }
            Repeater {
                model: root.runs.length
                Item {
                    id: line
                    required property int index
                    readonly property var r: index < root.runs.length ? root.runs[index] : null
                    width: parent.width; height: 42
                    Rectangle { width: parent.width; height: 1; color: Theme.border }
                    Text { x: Theme.inset; anchors.verticalCenter: parent.verticalCenter; text: line.r ? line.r.name : ""; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14 } }
                    Text { x: line.width * 0.34; anchors.verticalCenter: parent.verticalCenter; text: line.r ? line.r.last : ""; color: line.r && line.r.running ? Theme.redHot : Theme.foreground; font { family: Theme.display; pixelSize: Theme.t20; weight: Font.DemiBold; features: Theme.figures } }
                    Text { x: line.width * 0.67; anchors.verticalCenter: parent.verticalCenter; text: line.r ? line.r.best : ""; color: Theme.foreground; font { family: Theme.display; pixelSize: Theme.t20; weight: Font.DemiBold; features: Theme.figures } }
                    Accessible.name: r ? r.name + ", last " + r.last + ", best " + r.best : ""
                }
            }
        }
    }
}
