import QtQuick
import com.hondascan.app

// A critically damped spring (no overshoot) that follows `to`: `value` gets there in about `duration` seconds. Stepped by the
// display's own frames (FrameAnimation, so 60, 120 or 144 Hz alike) with the exact closed-form step, so it is stable at any
// frame time, and a new target mid-flight keeps the velocity it has (nothing jumps, nothing waits). `jump()` sets the value
// at once (a press that must answer on pointer-down). With reduce motion the value follows at once.
//   w = 2 pi / d;  e = x - to;  c = v + w e;  k = exp(-w dt);  x = to + (e + c dt) k;  v = (v - w c dt) k
FrameAnimation {
    id: root
    property real to: 0
    property real value: to
    property real velocity: 0
    property real duration: 0.32
    property real epsilon: 0.0005

    function jump(x) { value = x; velocity = 0 }

    running: value !== to
    onToChanged: if (Theme.reduceMotion) jump(to)
    onTriggered: {
        if (duration <= 0) { jump(to); return }
        const dt = Math.min(frameTime, 0.1)     // a stalled frame is not a reason to leap
        const w = 2 * Math.PI / duration
        const e = value - to
        const c = velocity + w * e
        const k = Math.exp(-w * dt)
        const x = to + (e + c * dt) * k
        velocity = (velocity - w * c * dt) * k
        if (Math.abs(x - to) < epsilon && Math.abs(velocity) < epsilon * 10) jump(to)
        else value = x
    }
}
