import QtQuick
import com.hondascan.app

// A g circle (its rings are the one round thing left in the look: they are the measurement): rings at half a g and one g, the reading as a dot with the last few behind it, fading. Up is accelerating.
// `g` as the model publishes it: lat, lon (in g, null when there is no reading), trail [[lat, lon]], source.
Item {
    id: root
    property var g: ({})
    readonly property real rad: Math.max(20, Math.min(width, height) / 2 - 14)
    readonly property bool has: !!g && g.lon != null
    readonly property var trail: (g && g.trail) || []
    function px(lat) { return width / 2 + Math.max(-1.2, Math.min(1.2, lat)) * rad }
    function py(lon) { return height / 2 - Math.max(-1.2, Math.min(1.2, lon)) * rad }

    Accessible.role: Accessible.Indicator
    Accessible.name: has ? "g meter: " + g.lon.toFixed(2) + " g along the car" + (g.lat != null ? ", " + g.lat.toFixed(2) + " g lateral" : "") : "g meter: no reading"

    Repeater {
        model: [1, 0.5]
        Rectangle {
            required property real modelData
            anchors.centerIn: parent
            width: root.rad * 2 * modelData; height: width; radius: width / 2
            color: "transparent"
            border { color: modelData === 1 ? Theme.outline : Theme.tick; width: 1 }   // round on purpose: a ring of equal g, a measurement, not chrome
        }
    }
    Rectangle { anchors.centerIn: parent; width: root.rad * 2; height: 1; color: Theme.border }
    Rectangle { anchors.centerIn: parent; width: 1; height: root.rad * 2; color: Theme.border }
    Text { x: root.width / 2 + 4; y: root.py(1) + 3; text: "1 g"; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
    Text { x: root.width / 2 + 4; y: root.py(0.5) + 3; text: "0.5"; color: Theme.mutedFg; font { family: Theme.sans; pixelSize: Theme.t12 } }
    Repeater {
        model: 24
        Rectangle {
            required property int index
            readonly property var p: index < root.trail.length ? root.trail[index] : null
            visible: root.has && p !== null
            width: 6; height: 6; radius: 3
            x: p ? root.px(p[0]) - 3 : 0; y: p ? root.py(p[1]) - 3 : 0
            color: Theme.red
            opacity: 0.08 + 0.5 * (index + 1) / Math.max(1, root.trail.length)
        }
    }
    Rectangle {
        visible: root.has
        width: 16; height: 16; radius: 8
        x: root.px(root.has && root.g.lat != null ? root.g.lat : 0) - 8; y: root.py(root.has ? root.g.lon : 0) - 8
        color: Theme.redHot
        border { color: Theme.foreground; width: 2 }
        Behavior on x { NumberAnimation { duration: Theme.fast } }
        Behavior on y { NumberAnimation { duration: Theme.fast } }
    }
    Text {
        anchors { right: parent.right; bottom: parent.bottom }
        text: root.has ? Math.hypot(root.g.lat || 0, root.g.lon).toFixed(2) + " g" : "—"
        color: Theme.foreground
        font { family: Theme.display; pixelSize: Theme.t24; weight: Font.DemiBold; features: Theme.figures }
    }
}
