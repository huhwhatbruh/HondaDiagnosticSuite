import QtQuick

// A figure's words, changed at most four times a second (MIL-STD-1472: 3-4 Hz for a value read for its trend; faster, the
// digits blur and the eye chases them). The first change shows at once, later ones wait out the 250 ms. The bar or the dial
// beside the figure moves freely: that is where a quick change is seen.
Item {
    id: root
    property string input: ""
    property string output: input
    visible: false
    onInputChanged: if (!gate.running) { output = input; gate.start() }
    Timer {
        id: gate
        interval: 250
        onTriggered: if (root.output !== root.input) { root.output = root.input; start() }
    }
}
