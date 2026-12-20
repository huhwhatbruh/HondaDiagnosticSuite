import QtQuick
import QtQuick.Shapes
import com.hondascan.app

// The car seen straight down, nose to the right: the model's wires over the body outline, and every found system a button
// at its place on it, its symbol (SystemIcon) in the colour of its trouble-code state with a count. Where the buttons stand is decided in car.rs.
Panel {
    id: root
    signal open(string key)

    title: "Vehicle"
    note: "Select a system for its codes and live data"

    readonly property real sc: Math.max(0.001, width / 1000)
    readonly property real side: Math.max(64, 52 / sc)     // a button's cell is at least 52 px on screen (the disc 42, its symbol 23)
    readonly property var wires: JSON.parse(AppModel.carWires)
    readonly property var body: JSON.parse(AppModel.carBody)
    readonly property var codes: JSON.parse(AppModel.dtcs)
    readonly property var keys: { AppModel.ecus; return JSON.parse(AppModel.carKeys(side)) }

    function stateOf(key) {
        const d = codes[key]
        if (!d || d.loading || d.dtcs === null || d.dtcs === undefined) return { n: 0, mark: "off", color: Theme.faint }
        const n = d.dtcs.length
        // normal reads neutral (ink); only a system with codes takes a state's colour (ISA-101)
        return { n: n, mark: d.dtcs.some(c => c.kind === "confirmed") ? "fault" : n > 0 ? "warn" : "ok",
                 color: d.dtcs.some(c => c.kind === "confirmed") ? Theme.fault : n > 0 ? Theme.warn : Theme.foreground }
    }

    // the pane's height with the drawing alone (Panel: the 40-point bar, its rule, the body, the foot); Overview makes the pane
    // as tall as the codes beside it, and the drawing is centred in what is left
    readonly property real naturalHeight: 41 + (width - 2) * 0.468 + 2

    Item {
        width: parent.width
        height: width * 0.468
        y: Math.max(0, (root.height - root.naturalHeight) / 2)
        clip: true

        // the frame: 1000 x 440 units, shown 14 units down (the viewBox 0 -14 1000 468)
        Item {
            id: frame
            y: 14 * root.sc
            scale: root.sc
            transformOrigin: Item.TopLeft
            width: 1000; height: 440

            Shape {   // the body outline (blueprint space, put in the frame by a matrix)
                x: root.body.b || 0; y: root.body.d || 0
                scale: root.body.a || 1
                transformOrigin: Item.TopLeft
                preferredRendererType: Shape.CurveRenderer
                ShapePath {
                    strokeColor: Qt.rgba(Theme.wire.r, Theme.wire.g, Theme.wire.b, 0.4); strokeWidth: 1.4 / ((root.body.a || 1) * root.sc)
                    fillColor: Theme.card
                    PathSvg { path: root.body.path || "" }
                }
            }
            Repeater {
                model: root.wires
                Shape {
                    required property var modelData
                    anchors.fill: parent
                    preferredRendererType: Shape.CurveRenderer   // anti-aliased by its own coverage at any scale
                    ShapePath {
                        // the ink colour at the group's baked strength (less on the light ground, where ink carries more), 0.75 px thin
                        strokeColor: Qt.rgba(Theme.wire.r, Theme.wire.g, Theme.wire.b, Math.min(1, modelData.strength * (Theme.dark ? 0.4 : 0.3)))
                        strokeWidth: 0.75 / root.sc
                        fillColor: "transparent"
                        PathSvg { path: modelData.path }
                    }
                }
            }

            Repeater {
                model: root.keys
                Item {
                    id: key
                    required property var modelData
                    readonly property var st: root.stateOf(modelData.key)
                    readonly property bool hot: tap.hovered || tap.visualFocus
                    x: modelData.x - root.side / 2; y: modelData.y - root.side / 2
                    width: root.side; height: root.side

                    // a module box over the drawing (a schematic's subsystem): flat, a 1 px edge in the state's colour, the
                    // system's symbol in it. Under the pointer the fill crossfades; pressed it inverts at once.
                    Rectangle {
                        id: disc
                        anchors.centerIn: parent
                        width: root.side * 0.72; height: width
                        color: tap.down ? Theme.foreground : key.hot ? Theme.hover : Theme.card
                        Behavior on color { enabled: !tap.down; ColorAnimation { duration: Theme.fast } }
                        border { color: key.st.n > 0 ? key.st.color : key.hot ? Theme.outline : Theme.edge; width: (key.st.n > 0 || key.hot ? 1.5 : 1) / root.sc }
                        SystemIcon {
                            anchors.centerIn: parent
                            width: parent.width * 0.56; height: width
                            zone: key.modelData.zone
                            color: tap.down ? Theme.background : key.st.n > 0 ? key.st.color : Theme.mutedFg
                        }
                    }
                    Rectangle {   // the count, on a block in the state's colour with its shape beside it
                        visible: key.st.n > 0
                        x: disc.x + disc.width - width / 2; y: disc.y - height / 2
                        width: cntRow.implicitWidth + 8 / root.sc; height: 18 / root.sc
                        color: key.st.mark === "fault" ? Theme.faultFill : Theme.warnFill
                        Row {
                            id: cntRow
                            anchors.centerIn: parent
                            spacing: 3 / root.sc
                            Rectangle { visible: key.st.mark === "warn"; anchors.verticalCenter: parent.verticalCenter; width: 6 / root.sc; height: width; rotation: 45; color: cnt.color }
                            Text { visible: key.st.mark === "fault"; anchors.verticalCenter: parent.verticalCenter; text: "▼"; color: cnt.color; font { family: Theme.sans; pixelSize: Math.round(8 / root.sc) } }
                            Text { id: cnt; text: key.st.n; color: key.st.mark === "fault" ? Theme.onFill : Theme.onWarn; font { family: Theme.mono; pixelSize: Math.round(12 / root.sc); weight: Font.Bold } }
                        }
                    }
                    Rectangle {   // the name, under the pointer
                        visible: key.hot
                        x: (parent.width - width) / 2
                        y: key.modelData.y > 300 ? -height - 4 : parent.height + 4   // above the disc where there is no room below it
                        width: nm.implicitWidth + 14; height: nm.implicitHeight + 8
                        color: Theme.popover; border.color: Theme.outline; border.width: 1 / root.sc
                        z: 10
                        Text { id: nm; anchors.centerIn: parent; text: key.modelData.name; color: Theme.foreground; font { family: Theme.sans; pixelSize: Math.round(13 / root.sc) } }
                    }
                    Tappable {
                        id: tap
                        anchors.centerIn: parent
                        width: root.side * 0.8; height: width
                        text: key.modelData.name + (key.st.n > 0 ? ", " + key.st.n + (key.st.n === 1 ? " code" : " codes") : "")
                        onClicked: root.open(key.modelData.key)
                    }
                }
            }
        }
    }
}
