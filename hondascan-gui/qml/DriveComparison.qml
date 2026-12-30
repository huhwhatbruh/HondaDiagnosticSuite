import QtQuick
import com.hondascan.app

// Recorded observations and simulated outputs share a time axis and one scale.
// The backend keeps paired points, including both peaks and the largest residual.
Column {
    id: root
    required property var report
    spacing: 12
    property int selected: 0
    readonly property var series: report.plots[selected] || report.plots[0]
    readonly property var points: series.points
    property int cursor: 0
    readonly property var point: points[Math.min(cursor, points.length - 1)]
    property bool zoomed: false
    property real centerTime: 0
    readonly property real duration: zoomed ? Math.min(120, report.seconds) : report.seconds
    readonly property real startTime: zoomed ? Math.max(0, Math.min(centerTime - duration / 2, report.seconds - duration)) : 0
    function jump(index) {
        cursor = index
        centerTime = points[index][0]
    }
    onSeriesChanged: if (series) jump(series.peak)
    onCursorChanged: {
        if (zoomed && point && (point[0] < startTime || point[0] > startTime + duration))
            centerTime = point[0]
    }
    Component.onCompleted: cursor = series.peak

    function timeText(seconds) {
        const s = Math.round(seconds)
        return Math.floor(s / 60) + ":" + ("0" + (s % 60)).slice(-2)
    }
    // Comparison captures use Fahrenheit and mph. Errors are differences, with no temperature offset.
    readonly property bool metric: AppModel.metric === true
    readonly property bool temperature: metric && series.unit === "°F"
    readonly property bool pressure: series.unit === "kPa"
    function valueText(v, delta) {
        const n = temperature ? (v - (delta ? 0 : 32)) / 1.8 : pressure ? v * (metric ? 0.01 : 0.145037738) : Number(v)
        return n.toFixed(pressure ? (metric ? 3 : 2) : series.digits)
    }
    function reading(v, delta) {
        return valueText(v, delta) + " " + (temperature ? "°C" : pressure ? (metric ? "bar" : "psi") : series.unit)
    }
    function seek(x) {
        const t = startTime + Math.max(0, Math.min(1, x / plot.width)) * duration
        let l = 0, r = points.length - 1
        while (l < r) {
            const m = (l + r) >> 1
            if (points[m][0] < t) l = m + 1
            else r = m
        }
        const i = l > 0 && t - points[l - 1][0] < points[l][0] - t ? l - 1 : l
        if (points[i][0] >= startTime && points[i][0] <= startTime + duration) cursor = i
    }

    Flow {
        width: parent.width; spacing: 8
        Repeater {
            model: root.report.plots
            Chip {
                required property int index
                required property var modelData
                text: modelData.name; on: root.selected === index
                onClicked: root.selected = index
            }
        }
    }
    Row {
        width: parent.width
        Repeater {
            model: [
                ["Recorded", root.reading(root.point[1]), Theme.link],
                ["Simulated", root.reading(root.point[2]), Theme.foreground],
                ["Mean absolute error", root.reading(root.series.mae, true), Theme.foreground],
                ["Elapsed", root.timeText(root.point[0]), Theme.foreground]
            ]
            Column {
                required property var modelData
                width: parent.width / 4; spacing: 2
                Text { text: modelData[0]; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
                Text { text: modelData[1]; color: modelData[2]; font { family: Theme.sans; pixelSize: Theme.t20; weight: Font.DemiBold; features: Theme.figures } }
            }
        }
    }

    Item {
        width: parent.width; height: 184
        readonly property real floorY: Math.min(0, root.series.lo)
        readonly property real span: Math.max(1, root.series.hi - floorY)
        function ordinate(v) { return plot.height - 3 - (v - floorY) / span * (plot.height - 6) }
        Repeater {
            model: 5
            Item {
                required property int index
                width: parent.width; height: 1
                y: 8 + 3 + index * (plot.height - 6) / 4
                Rectangle { x: plot.x; width: plot.width; height: 1; color: Theme.border }
                Text {
                    width: plot.x - 8; anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignRight
                    text: root.valueText(parent.parent.floorY + parent.parent.span * (4 - parent.index) / 4, false)
                    color: Theme.mutedFg; font { family: Theme.mono; pixelSize: Theme.t12 }
                }
            }
        }
        Item {
            id: plot
            x: 58; y: 8; width: parent.width - x - 24; height: 150
            activeFocusOnTab: true
            Accessible.role: Accessible.Slider
            Accessible.name: root.series.name + " at " + root.timeText(root.point[0]) + ", recorded " + root.reading(root.point[1]) + ", simulated " + root.reading(root.point[2])
            Keys.onLeftPressed: root.cursor = Math.max(0, root.cursor - 1)
            Keys.onRightPressed: root.cursor = Math.min(root.points.length - 1, root.cursor + 1)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home || event.key === Qt.Key_End) {
                    root.cursor = event.key === Qt.Key_Home ? 0 : root.points.length - 1
                    event.accepted = true
                }
            }
            Canvas {
                id: trace
                anchors.fill: parent
                property real fromTime: root.startTime
                property real spanSeconds: root.duration
                onFromTimeChanged: requestPaint()
                onSpanSecondsChanged: requestPaint()
                property var channel: root.series
                property color measured: Theme.link
                property color predicted: Theme.foreground
                onChannelChanged: requestPaint()
                onMeasuredChanged: requestPaint()
                onPredictedChanged: requestPaint()
                onWidthChanged: requestPaint()
                onPaint: {
                    const ctx = getContext("2d")
                    ctx.clearRect(0, 0, width, height)
                    const rows = channel.points
                    for (let col = 2; col >= 1; --col) {
                        ctx.beginPath()
                        ctx.strokeStyle = col === 1 ? measured : predicted
                        ctx.lineWidth = col === 1 ? 1.6 : 1.2
                        ctx.globalAlpha = col === 1 ? 1 : 0.76
                        for (let i = 0; i < rows.length; ++i) {
                            const row = rows[i]
                            const x = (row[0] - fromTime) / spanSeconds * width
                            const y = plot.parent.ordinate(row[col])
                            if (i === 0 || row[3]) ctx.moveTo(x, y)
                            else ctx.lineTo(x, y)
                        }
                        ctx.stroke()
                    }
                }
            }
            Rectangle {
                id: cross
                x: (root.point[0] - root.startTime) / root.duration * plot.width
                width: 1; height: parent.height; color: Theme.outline
            }
            Repeater {
                model: [2, 1]
                Rectangle {
                    required property int modelData
                    width: 8; height: 8; radius: 4
                    x: cross.x - 4; y: plot.parent.ordinate(root.point[modelData]) - 4
                    color: modelData === 1 ? Theme.link : Theme.foreground
                    border.color: Theme.card; border.width: 1
                }
            }
            Repeater {
                model: 5
                Text {
                    required property int index
                    y: plot.height + 6; x: plot.width * index / 4 - width / 2
                    text: root.timeText(root.startTime + root.duration * index / 4)
                    color: Theme.mutedFg; font { family: Theme.mono; pixelSize: Theme.t12 }
                }
            }
            Rectangle { anchors.fill: parent; visible: plot.activeFocus; color: "transparent"; border.color: Theme.focus }
            MouseArea {
                anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.CrossCursor
                onPressed: mouse => { plot.forceActiveFocus(); root.seek(mouse.x) }
                onPositionChanged: mouse => root.seek(mouse.x)
            }
        }
    }
    Flow {
        width: parent.width; spacing: 8
        Chip {
            visible: root.report.seconds > 120
            text: root.zoomed ? "Full drive" : "Zoom to 2 min"
            onClicked: { root.centerTime = root.point[0]; root.zoomed = !root.zoomed }
        }
        Chip { text: "Recorded peak"; on: root.cursor === root.series.peak; onClicked: root.jump(root.series.peak) }
        Chip { text: "Largest error"; on: root.cursor === root.series.worst; onClicked: root.jump(root.series.worst) }
        Text {
            topPadding: 5; text: (root.metric ? (root.point[4] * 1.609344).toFixed(1) + " km/h" : root.point[4] + " mph") + "   ·   " + root.point[5] + " rpm   ·   " + (root.point[6] == null ? "Load unavailable" : root.point[6].toFixed(2) + " g/rev")
            color: Theme.mutedFg; font { family: Theme.mono; pixelSize: Theme.t12; features: Theme.figures }
        }
    }
    Rectangle { width: parent.width; height: 1; color: Theme.border }
    Column {
        width: parent.width; spacing: 4
        Repeater {
            model: root.report.notes
            Text {
                required property string modelData
                width: parent.width; wrapMode: Text.WordWrap; textFormat: Text.PlainText
                text: modelData; color: Theme.foreground
                font { family: Theme.sans; pixelSize: Theme.t14; features: Theme.figures }
            }
        }
        Text {
            width: parent.width; wrapMode: Text.WordWrap
            text: "CVT simulator model   ·   " + root.series.count + " paired readings   ·   Chart shows selected samples. Errors use all matched readings."
            color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 }
        }
    }
}
