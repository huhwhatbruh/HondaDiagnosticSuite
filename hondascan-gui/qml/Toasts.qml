import QtQuick
import com.hondascan.app

// Notices from the app, bottom right. A notice with the same id replaces the one showing; each goes away after its time.
Column {
    id: root
    spacing: 8
    width: 360

    ListModel { id: items }

    function show(level, id, title, body, seconds) {
        for (let i = 0; i < items.count; ++i) if (items.get(i).nid === id) { items.remove(i); break }
        items.append({ nid: id, level: level, title: title, body: body, seconds: seconds })
    }

    Connections {
        target: AppModel
        function onToast(level, id, title, body, seconds) { root.show(level, id, title, body, seconds) }
    }

    Repeater {
        model: items
        Rectangle {
            id: card
            required property int index
            required property string nid
            required property int level
            required property string title
            required property string body
            required property real seconds
            width: root.width
            height: col.implicitHeight + 24
            color: Theme.popover
            border.color: Theme.outline
            border.width: 1
            // arrives from the right edge on a critically damped spring and fades in (with reduce motion, the fade alone)
            CriticalSpring { id: slide; to: 0; value: Theme.reduceMotion ? 0 : 32; duration: 0.32 }
            property real fadeIn: Theme.reduceMotion ? 0 : 1
            opacity: Theme.reduceMotion ? fadeIn : 1 - slide.value / 40
            Behavior on fadeIn { enabled: Theme.reduceMotion; NumberAnimation { duration: Theme.fade } }
            Component.onCompleted: if (Theme.reduceMotion) fadeIn = 1
            transform: Translate { x: slide.value }

            // the level as a badge at the head of the notice: its colour and its symbol, so it never rests on colour alone
            readonly property color tone: level === 3 ? Theme.fault : level === 2 ? Theme.warn : level === 1 ? Theme.ok : Theme.link
            Rectangle { width: 4; height: parent.height; color: card.tone }   // the level's colour down the edge
            StatusMark { x: 18; y: 17; state: card.level === 3 ? "fault" : card.level === 2 ? "warn" : card.level === 1 ? "ok" : "link"; size: 12 }
            Column {
                id: col
                x: 44; y: 14
                width: parent.width - 58
                spacing: 3
                Text {
                    width: parent.width
                    text: card.title
                    color: Theme.foreground
                    wrapMode: Text.WordWrap
                    font { family: Theme.sans; pixelSize: Theme.t14; weight: Font.DemiBold }
                }
                Text {
                    visible: card.body !== ""
                    width: parent.width
                    text: card.body
                    color: Theme.mutedFg
                    wrapMode: Text.WordWrap
                    font { family: Theme.sans; pixelSize: Theme.t12 }
                }
            }
            TapHandler { onTapped: items.remove(card.index) }
            Timer { interval: card.seconds * 1000; running: true; onTriggered: items.remove(card.index) }
            Accessible.role: Accessible.AlertMessage
            Accessible.name: card.body !== "" ? card.title + ": " + card.body : card.title
        }
    }
}
