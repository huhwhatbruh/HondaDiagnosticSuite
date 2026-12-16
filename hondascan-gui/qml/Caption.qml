import QtQuick
import com.hondascan.app

// A small label in capitals over a group of things (a pane's title, a list's heading), set in the mono face as a schematic's
// labels are: one look everywhere.
Text {
    color: Theme.mutedFg
    font { family: Theme.mono; pixelSize: Theme.t12; weight: Font.Medium; letterSpacing: 1.2; capitalization: Font.AllUppercase }
}
