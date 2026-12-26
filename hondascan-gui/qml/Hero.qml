import QtQuick
import com.hondascan.app

// The first thing on the Overview: one sentence about how the engine is doing, and the numbers that tell you
// (engine speed, coolant, spark advance, knock).
Rectangle {
    id: root
    color: Theme.card
    border.color: Theme.edge
    border.width: 1
    implicitHeight: col.implicitHeight + 46

    readonly property var ecus: JSON.parse(AppModel.ecus)
    readonly property var codeState: JSON.parse(AppModel.dtcs)
    readonly property var engine: JSON.parse(AppModel.engine)
    readonly property var alerts: { const s = JSON.parse(AppModel.status); return s.alerts ? s.alerts : [] }

    readonly property var codes: {
        let all = []
        for (const e of ecus) { const d = codeState[e.key]; if (d && d.dtcs) all = all.concat(d.dtcs) }
        return all
    }
    readonly property int confirmed: codes.filter(c => c.kind === "confirmed").length
    readonly property bool readingCodes: ecus.some(e => (codeState[e.key] || {}).loading === true)
    readonly property bool reading: AppModel.scanning || readingCodes
    readonly property var health: JSON.parse(AppModel.health)
    readonly property int unread: (health.unread || []).length
    readonly property var unavailable: health.unavailable || []
    readonly property bool running: !!engine.NE && engine.NE.v != null && engine.NE.v > 400

    readonly property string mark: alerts.length > 0 ? (alerts[0].level === "fault" ? "fault" : "warn")
        : reading ? "link" : confirmed > 0 ? "fault" : (codes.length > 0 || unread > 0 || unavailable.length > 0 || ecus.length === 0) ? "warn" : "ok"
    readonly property var words: {
        if (alerts.length > 0) {
            const more = alerts.length > 1 ? " (" + (alerts.length - 1) + " more warning" + (alerts.length > 2 ? "s" : "") + " in the bar above.)" : ""
            return [alerts[0].title + ".", alerts[0].text + more]
        }
        if (AppModel.scanning) return ["Scanning your car…", "Looking for control units."]
        if (readingCodes) return ["Reading trouble codes…", "Reading codes from the selected systems."]
        if (codes.length > 0) return [codes.length + " trouble code" + (codes.length > 1 ? "s" : "") + " to look at.", "Open one below for what Honda says can cause it."]
        if (unavailable.length > 0) return ["Partial scan", "Fault status unavailable for " + unavailable.join(", ") + "."]
        if (ecus.length === 0) return ["No systems found", "Check the connection and try scanning again."]
        if (unread > 0) return ["Codes not read yet in " + unread + " system" + (unread > 1 ? "s" : "") + ".",
                                "Choose systems under Read codes below, or open a system to read its codes."]
        if (running) return ["Nothing flagged right now.", "No active warnings or trouble codes — the bar above stays empty while all is well."]
        return ["Ignition on, engine off.", "Start it and these numbers come alive."]
    }

    Rectangle { width: parent.width; height: 4; color: Theme.red }   // the brand's stripe across the head of the first pane

    Column {
        id: col
        x: 24; y: 28
        width: parent.width - 48
        spacing: 4

        Row {
            spacing: 14
            StatusMark {   // the state as a shape as well as a colour
                anchors.verticalCenter: parent.verticalCenter
                state: root.mark
                size: 16
            }
            Text {
                width: col.width - 28
                elide: Text.ElideRight
                text: root.words[0]
                color: Theme.foreground
                renderType: Text.CurveRendering
                font { family: Theme.sans; pixelSize: Theme.t30; weight: Font.DemiBold; letterSpacing: -0.4 }
            }
        }
        Text {
            x: 30
            width: col.width - 30
            wrapMode: Text.WordWrap
            text: root.words[1]
            color: Theme.mutedFg
            font { family: Theme.sans; pixelSize: Theme.t14 }
        }
        Item { width: 1; height: 24 }

        // three dials and the knock meters share the width in equal cells, each centred in its own; the dials stay modest
        // (at most 196 wide): the car is the screen's picture
        Item {
            id: dials
            width: parent.width
            readonly property real cell: width / 4
            readonly property real dial: Math.max(0, Math.min(cell - 20, 196))
            height: speed.fitHeight(dial)
            Gauge { id: speed; x: (dials.cell - width) / 2; width: dials.dial; height: parent.height; label: "Engine speed"; fig: root.engine.NE || ({}); fallbackMax: 8000 }
            Gauge { x: dials.cell + (dials.cell - width) / 2; width: dials.dial; height: parent.height; label: "Coolant"; fig: root.engine.ECT || ({}); fallbackMin: 100; fallbackMax: 260 }
            Gauge { x: 2 * dials.cell + (dials.cell - width) / 2; width: dials.dial; height: parent.height; label: "Spark advance"; fig: root.engine.IG || ({}); fallbackMin: -10; fallbackMax: 50 }
            Knock { x: 3 * dials.cell + 12; width: dials.cell - 12; height: parent.height; captionY: speed.rowY; engine: root.engine }
        }
    }

    // Knock: one level meter per cylinder where the car has them, else one for the single figure it reports for the engine.
    // A meter runs from 0 to the fault threshold, coloured in tiers as macOS level indicators are (gauges.md, Desktop):
    // plain below warnAt, amber from it, red at faultAt. Its caption sits on the dials' name row, so the four cells line up.
    component Knock: Item {
        id: k
        property var engine: ({})
        property real captionY: height - 18
        readonly property real warnAt: 2    // deg; hondascan.alerts' KNOCK_WARN and KNOCK_FAULT: a single reading is only coloured
        readonly property real faultAt: 6
        readonly property bool perCylinder: !!engine.KNRTD1 && engine.KNRTD1.v != null
        readonly property var figs: perCylinder ? [1, 2, 3, 4].map(n => engine["KNRTD" + n] || ({})) : [engine.KNRTD || ({})]
        function colorOf(v) { return v >= faultAt ? Theme.fault : v >= warnAt ? Theme.warn : Theme.foreground }

        Column {
            width: Math.min(parent.width, 220)
            y: (k.captionY - height) / 2
            spacing: k.perCylinder ? 14 : 10
            Text {   // the single figure, large, where there is no breakdown
                visible: !k.perCylinder
                text: k.figs[0].text != null ? k.figs[0].text + "°" : "—"
                color: k.figs[0].v != null ? k.colorOf(k.figs[0].v) : Theme.foreground
                renderType: Text.CurveRendering
                font { family: Theme.display; pixelSize: 40; weight: Font.DemiBold; features: Theme.figures }
            }
            Repeater {
                model: k.figs.length
                Item {
                    id: meter
                    required property int index
                    readonly property var f: k.figs[index]
                    readonly property bool has: f.v !== undefined && f.v !== null
                    property real shown: has ? Math.max(0, f.v) : 0
                    Behavior on shown { enabled: !Theme.reduceMotion; SmoothedAnimation { velocity: k.faultAt * 2.5 } }
                    width: parent.width; height: 16
                    Accessible.role: Accessible.Indicator
                    Accessible.name: (k.perCylinder ? "Cylinder " + (index + 1) + " knock retard" : "Knock retard") + ": " + (has ? f.v.toFixed(1) + " degrees" : "no reading")
                    Text {
                        visible: k.perCylinder
                        anchors.verticalCenter: parent.verticalCenter
                        text: meter.index + 1
                        color: Theme.mutedFg
                        font { family: Theme.mono; pixelSize: Theme.t12 }
                    }
                    Rectangle {   // the track, with the warning threshold marked on it
                        id: track
                        x: k.perCylinder ? 18 : 0
                        width: parent.width - x - (k.perCylinder ? 52 : 0); height: 8
                        anchors.verticalCenter: parent.verticalCenter
                        color: Theme.secondary
                        Rectangle {
                            visible: meter.has && meter.shown > 0.01
                            width: Math.max(2, parent.width * Math.min(1, meter.shown / k.faultAt)); height: parent.height
                            color: meter.shown >= k.warnAt ? k.colorOf(meter.shown) : Theme.mutedFg
                            Behavior on color { ColorAnimation { duration: Theme.normal } }
                        }
                        Rectangle { x: parent.width * k.warnAt / k.faultAt; y: -4; width: 1; height: 16; color: Theme.outline }   // the caution line
                    }
                    Text {
                        visible: k.perCylinder
                        anchors { right: parent.right; verticalCenter: parent.verticalCenter }
                        text: meter.has ? meter.f.v.toFixed(1) + "°" : "—"
                        color: meter.has && meter.f.v >= k.warnAt ? k.colorOf(meter.f.v) : Theme.foreground
                        font { family: Theme.mono; pixelSize: Theme.t14; weight: meter.has && meter.f.v >= k.warnAt ? Font.DemiBold : Font.Normal; features: Theme.figures }
                    }
                }
            }
        }
        Text {
            y: k.captionY - 1
            text: "Knock retard"
            color: Theme.foreground
            opacity: 0.8
            font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.Medium }
        }
    }
}
