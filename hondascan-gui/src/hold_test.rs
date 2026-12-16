//! The last step before an actuator test or a write, run for real: `qml/ConfirmDialog.qml` and its `HoldButton` in Qt's
//! `qmltestrunner`. A click, a short press, Return, or a hold with the box unticked must not confirm; a full hold with the box
//! ticked confirms once. QML behaviour, which no Rust test sees (the Rust side refuses an unticked request as well).

const APP_MODEL: &str = r#"
pragma Singleton
import QtQuick
QtObject {
    property string theme: ""
    property bool reduceMotion: false
}
"#;

const CASES: &str = r#"
import QtQuick
import QtTest
import com.hondascan.app

Item {
    id: top
    width: 800; height: 600
    ConfirmDialog { id: dlg; title: "Radiator fan"; body: "Switch it on"; tick: "The car is parked"; confirmText: "Switch on"; property int fired: 0; onConfirmed: fired++ }

    TestCase {
        name: "HoldToConfirm"; when: windowShown
        property var go
        function find(item) {
            if (item.activated !== undefined && item.progress !== undefined) return item
            for (const c of item.children) { const f = find(c); if (f) return f }
            return null
        }
        function init() {
            dlg.fired = 0
            dlg.open()
            tryVerify(() => dlg.opened)
            go = find(dlg.contentItem)
            verify(go !== null, "the dialog has a hold button")
        }
        function cleanup() { dlg.close(); tryVerify(() => !dlg.visible) }

        function test_it_is_off_until_the_box_is_ticked() {
            verify(!go.enabled)
            mousePress(go); wait(Theme.hold + 300); mouseRelease(go)
            compare(dlg.fired, 0)
        }
        function test_a_click_or_a_short_press_does_not_confirm() {
            dlg.ticked = true
            verify(go.enabled)
            mouseClick(go)
            mousePress(go); wait(Theme.hold / 2); mouseRelease(go)
            wait(300)
            compare(dlg.fired, 0)
            tryCompare(go, "progress", 0)   // let go early: it drains back
        }
        function test_return_does_not_confirm() {
            dlg.ticked = true
            go.forceActiveFocus()
            keyClick(Qt.Key_Return); keyClick(Qt.Key_Enter)
            wait(100)
            compare(dlg.fired, 0)
        }
        function test_a_full_hold_confirms_once() {
            dlg.ticked = true
            mousePress(go)
            tryCompare(dlg, "fired", 1, Theme.hold + 1500)
            mouseRelease(go)
            wait(200)
            compare(dlg.fired, 1)
        }
        function test_holding_space_confirms_too() {
            dlg.ticked = true
            go.forceActiveFocus()
            keyPress(Qt.Key_Space)
            tryCompare(dlg, "fired", 1, Theme.hold + 1500)
            keyRelease(Qt.Key_Space)
        }
    }
}
"#;

#[test]
fn a_test_or_a_write_starts_only_after_a_full_hold_with_the_box_ticked() {
    crate::qmltest::run("hold", APP_MODEL, CASES);
}
