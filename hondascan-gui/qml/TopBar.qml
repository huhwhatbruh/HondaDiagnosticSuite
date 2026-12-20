import QtQuick
import QtQuick.Controls.Basic
import com.hondascan.app

// The header: which adapter, connect / disconnect, and the car's VIN and link state.
Rectangle {
    id: root
    color: Theme.panel
    implicitHeight: 48
    // the window is drawn by the app (square, with its own controls at the right end): empty space drags it, double click zooms it
    signal closeRequested
    signal minimizeRequested
    signal zoomRequested
    signal sidebarToggled
    property bool sidebarShown: true

    // empty space drags the window and double click zooms it: only the space between the controls, so a press on a control never moves it
    Item {
        anchors { left: controls.right; right: status.left; top: parent.top; bottom: parent.bottom }
        DragHandler { target: null; onActiveChanged: if (active) root.Window.window.startSystemMove() }
        TapHandler { acceptedButtons: Qt.LeftButton; gesturePolicy: TapHandler.ReleaseWithinBounds; onDoubleTapped: root.zoomRequested() }
    }

    readonly property var list: JSON.parse(AppModel.adapters)
    property int choice: 0
    property string custom: "j2534:/usr/lib/libj2534.so"
    readonly property string spec: list.length === 0 ? "" : (list[Math.max(0, Math.min(choice, list.length - 1))].spec === "custom" ? custom.trim() : list[Math.max(0, Math.min(choice, list.length - 1))].spec)
    readonly property bool connected: AppModel.link === 2
    readonly property bool onKline: !!JSON.parse(AppModel.kline).mode

    // the adapter chosen or connected to since the app started ("custom": the typed one); it outlives a new list
    property string picked: ""

    // select that one, or else the one used last time, once the list and the settings are both here; one that is not in the list
    // goes into the custom row, so no other adapter takes its place
    function pickSaved() {
        if (list.length === 0) return
        const want = picked || AppModel.lastAdapter
        for (let i = 0; i < list.length; ++i) if (list[i].spec === want) { choice = i; return }
        if (want !== "") { choice = list.length - 1; custom = want }
    }
    onListChanged: pickSaved()
    Connections {
        target: AppModel
        function onLastAdapterChanged() { root.pickSaved() }
        // connected by the backend (HONDASCAN_ADAPTER) or the welcome button: show the adapter that is actually in use
        function onAdapterChanged() { root.picked = AppModel.adapter; root.pickSaved() }
    }

    Row {
        id: controls
        anchors { left: parent.left; leftMargin: 14; verticalCenter: parent.verticalCenter }
        spacing: 10

        Tappable {   // show / hide the sidebar (Ctrl+B): the HIG asks that people can hide it
            width: 32; height: 32
            text: root.sidebarShown ? "Hide sidebar" : "Show sidebar"
            hint: text + "  Ctrl+B"
            onClicked: root.sidebarToggled()
            anchors.verticalCenter: parent.verticalCenter
            Rectangle {   // a window with its sidebar: an outline and a rule a third of the way across
                anchors.centerIn: parent
                width: 16; height: 12
                color: "transparent"
                border { width: 1.5; color: parent.hovered ? Theme.foreground : Theme.mutedFg }
                Rectangle { x: 5; y: 0; width: 1.5; height: parent.height; color: parent.border.color; visible: root.sidebarShown }
            }
        }

        ComboBox {
            id: combo
            width: 330
            height: 32
            enabled: AppModel.link === 0
            model: root.list
            textRole: "label"
            currentIndex: root.choice
            // a new list puts a ComboBox back on its first row, and the binding alone does not run again while `choice` stays
            onModelChanged: currentIndex = Qt.binding(() => root.choice)
            onActivated:i => { root.choice = i; root.picked = root.list[i].spec }
            hoverEnabled: true
            background: ControlFace { id: comboFace; enabled: combo.enabled; hovered: combo.hovered; down: combo.pressed || combo.popup.visible; focusRing: combo.visualFocus }
            contentItem: Text {
                leftPadding: 12
                rightPadding: 32
                text: combo.displayText
                color: comboFace.inverted ? Theme.background : Theme.foreground
                font { family: Theme.sans; pixelSize: Theme.t14 }
                verticalAlignment: Text.AlignVCenter
                elide: Text.ElideRight
            }
            indicator: Glyph { x: combo.width - width - 12; anchors.verticalCenter: parent.verticalCenter; kind: "down"; color: comboFace.inverted ? Theme.background : Theme.mutedFg }
            delegate: ItemDelegate {
                width: combo.width
                height: 36
                highlighted: combo.highlightedIndex === index
                contentItem: Text { width: combo.width; elide: Text.ElideRight; text: modelData.label; color: Theme.foreground; font { family: Theme.sans; pixelSize: Theme.t14 } verticalAlignment: Text.AlignVCenter; leftPadding: 4 }
                background: Rectangle {
                    color: parent.highlighted ? Theme.hover : Theme.popover
                    Rectangle { width: 3; height: parent.height; color: Theme.red; visible: combo.currentIndex === index }
                }
            }
            popup: Popup {
                onAboutToShow: AppModel.refreshAdapters()   // an adapter plugged in since the last look is listed
                y: combo.height
                width: combo.width
                implicitHeight: Math.min(contentItem.implicitHeight, 360)
                padding: 0
                contentItem: ListView { clip: true; implicitHeight: contentHeight; model: combo.popup.visible ? combo.delegateModel : null; currentIndex: combo.highlightedIndex }
                background: Rectangle { color: Theme.popover; border.color: Theme.outline; border.width: 1 }
            }
        }

        Field {   // only while there is no connection: the field is the adapter to open, and the room is needed for the buttons
            visible: AppModel.link === 0 && root.list.length > 0 && root.list[Math.max(0, Math.min(root.choice, root.list.length - 1))].spec === "custom"
            width: 260
            text: root.custom
            onTextEdited: { root.custom = text; root.picked = "custom" }
            font { family: Theme.mono; pixelSize: Theme.t12 }
        }

        Button {
            text: AppModel.link === 1 ? "Connecting…" : root.connected ? "Disconnect" : "Connect"
            primary: !root.connected
            enabled: AppModel.link !== 1 && (root.connected || root.spec !== "")
            onClicked: root.connected ? AppModel.disconnect() : AppModel.connectAdapter(root.spec)
        }
        Button {
            visible: root.connected && !root.onKline   // the K-line screen has its own "Look again" / "Read again"
            text: AppModel.scanning ? "Scanning…" : "Scan again"
            enabled: !AppModel.scanning
            onClicked: AppModel.rescan()
        }
    }

    Row {
        id: status
        anchors { right: lights.left; rightMargin: 16; verticalCenter: parent.verticalCenter }
        spacing: 14
        Rectangle {   // a simulated car is on the other end: nothing shown or recorded is the person's car (an amber band, a diamond, words)
            visible: AppModel.link > 0 && (AppModel.adapter === "sim" || AppModel.adapter.indexOf("sim:") === 0)
            anchors.verticalCenter: parent.verticalCenter
            width: simRow.implicitWidth + 20; height: 24
            color: Theme.warnFill
            Accessible.role: Accessible.StaticText
            Accessible.name: "Simulated car: the readings are made up"
            Row {
                id: simRow
                anchors.centerIn: parent
                spacing: 6
                Rectangle { anchors.verticalCenter: parent.verticalCenter; width: 7; height: 7; rotation: 45; color: Theme.onWarn }
                Text { text: "SIMULATED CAR"; color: Theme.onWarn; font { family: Theme.mono; pixelSize: Theme.t12; weight: Font.DemiBold; letterSpacing: 0.8 } }
            }
        }
        Text {
            visible: AppModel.vin !== ""
            anchors.verticalCenter: parent.verticalCenter
            text: AppModel.vin
            color: Theme.mutedFg
            font { family: Theme.mono; pixelSize: Theme.t12; features: Theme.figures }
        }
        StatusMark {   // the link: a solid square connected, a circle while connecting (a step in progress), hollow when not
            anchors.verticalCenter: parent.verticalCenter
            state: root.connected ? "ok" : AppModel.link === 1 ? "link" : "off"
            label: root.connected ? "Connected" : AppModel.link === 1 ? "Connecting" : "Not connected"
            size: 9
        }
    }
    // minimise, zoom and close: three square cells at the right end, full height of the bar; close turns fault red under the pointer
    Row {
        id: lights
        anchors { right: parent.right; top: parent.top; bottom: parent.bottom; bottomMargin: 1 }
        spacing: 0
        Repeater {
            model: [ { kind: "min", name: "Minimise window", sig: 1 }, { kind: "zoom", name: "Zoom window", sig: 2 }, { kind: "close", name: "Close window", sig: 0 } ]
            Tappable {
                id: wc
                required property var modelData
                width: 44; height: parent.height
                text: modelData.name
                hint: modelData.name
                onClicked: modelData.sig === 0 ? root.closeRequested() : modelData.sig === 1 ? root.minimizeRequested() : root.zoomRequested()
                readonly property color ink: hovered && modelData.kind === "close" ? Theme.onFill : hovered ? Theme.foreground : Theme.mutedFg
                Rectangle {
                    anchors.fill: parent
                    color: wc.down ? Theme.foreground : wc.hovered ? (wc.modelData.kind === "close" ? Theme.faultFill : Theme.hover) : "transparent"
                    Behavior on color { enabled: !wc.down; ColorAnimation { duration: Theme.fast } }
                }
                Rectangle { visible: wc.modelData.kind === "min"; anchors.centerIn: parent; width: 10; height: 1.5; color: wc.down ? Theme.background : wc.ink }
                Rectangle { visible: wc.modelData.kind === "zoom"; anchors.centerIn: parent; width: 10; height: 10; color: "transparent"; border { width: 1.5; color: wc.down ? Theme.background : wc.ink } }
                Glyph { visible: wc.modelData.kind === "close"; anchors.centerIn: parent; width: 12; height: 12; kind: "cross"; color: wc.down ? Theme.background : wc.ink }
            }
        }
    }
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.border }
}
