pragma Singleton
import QtQuick
import com.hondascan.app

// The look: an instrument, not a poster. Two polarities from one set of names (the research behind it: positive polarity reads
// small figures faster, so Day is the workshop default; Night is for a dark garage or the road):
//   Day   "Championship White": a warm paper ground (never #FFFFFF) with charcoal ink and hairline rules.
//   Night "Crystal Black": a matte olive-charcoal ground (never #000000) with bone ink.
// Contrast (WCAG 2.2, measured on these values 2026-12-07): words at least 4.5:1 on what they sit on (ink 13-16:1, labels
// 6.8-8.8:1, state colours 5.6-8.7:1 on a pane, words on red, amber and the fault band 4.9-9.5:1); a control's edge and a
// pane's outline at least 3:1; the rules inside a pane are quieter on purpose (1.3-1.5:1), as `faint` is for disabled only
// (4.1-4.2:1). Grounds and inks are the research palette's (APCA-checked there). Hard edges (no corner radius), flat
// opaque surfaces (no gradient, no shadow, no blur), 1 px rules. Normal reads neutral; colour is kept for states (fault red,
// caution amber, action blue, a quiet green), and every state also carries a shape and a word (StatusMark), so it never
// rests on colour alone. Honda red is the one brand colour: where you are (the selection rail), the primary button, a tick.
QtObject {
    id: t
    // "night" (the default, and what shows until gui.json is read), "day", or "auto": the desktop's own setting, Night unless the
    // desktop says light. Saved in gui.json (settings.rs `look`).
    readonly property bool dark: AppModel.theme !== "day" && !(AppModel.theme === "auto" && Qt.styleHints.colorScheme === Qt.ColorScheme.Light)
    readonly property bool reduceMotion: AppModel.reduceMotion === true

    // grounds
    readonly property color background: dark ? "#13120e" : "#ede6d0"   // the window
    readonly property color panel: dark ? "#181712" : "#e2dbc3"        // the top bar and the sidebar
    readonly property color card: dark ? "#1c1b16" : "#f6f2e3"         // panes and cards
    readonly property color popover: dark ? "#272520" : "#f6f2e3"      // menus, toasts, dialogs (with a strong rule)
    readonly property color secondary: dark ? "#2a2822" : "#e2dbc3"    // a track or a resting face set into a pane
    readonly property color muted: dark ? "#23211c" : "#ebe4cc"        // a row's hover on a pane
    readonly property color hover: dark ? "#34322b" : "#d8d0b6"        // under the pointer (at least dL 0.034 from its ground)
    readonly property color accent: dark ? "#2b2620" : "#e6dcc2"       // the chosen row, with the red rail beside it

    // ink
    readonly property color foreground: dark ? "#e5e0d0" : "#17150f"   // figures and titles (Lc 87 / 90)
    readonly property color mutedFg: dark ? "#bab6a8" : "#49463d"      // labels, units, times (Lc 62 / 77)
    readonly property color faint: dark ? "#7f7c72" : "#767369"        // disabled and offline only

    // rules
    readonly property color edge: dark ? "#6c695f" : "#858074"         // a pane's outline (3:1 on a pane and on the ground)
    readonly property color outline: dark ? "#908c7f" : "#302e25"      // a control's edge (Lc 40 / 85: crisp, never a shadow)
    readonly property color border: dark ? "#33312a" : "#cfc7af"       // a rule inside a pane
    readonly property color tick: dark ? "#403e37" : "#aea999"         // a dial's minor ticks, a grid

    // states (IEC 60073): red fault, amber caution, blue action, green normal. On a dark ground red text is for 18 px bold and
    // marks only; smaller words in a fault go on `faultFill` instead.
    readonly property color fault: dark ? "#ff605c" : "#b6131d"
    readonly property color faultFill: dark ? "#bb151f" : "#b6131d"
    readonly property color warn: dark ? "#f7a830" : "#8e501c"         // caution as ink
    readonly property color warnFill: dark ? "#f7a830" : "#eea034"     // caution as a band
    readonly property color onWarn: dark ? "#13120e" : "#17150f"       // words on that band
    readonly property color link: dark ? "#4ec6ec" : "#155c86"         // an operator step, a bus in sync
    readonly property color ok: dark ? "#74c58b" : "#2d693d"
    readonly property color onFill: dark ? "#e5e0d0" : "#f6f2e3"       // words on red

    // Honda red: the brand, never a state
    readonly property color red: "#c8102e"
    readonly property color redHot: "#d91a39"
    readonly property color redPressed: "#a00c24"
    readonly property color redText: "#f6f2e3"                          // 5.3:1 on the red in both looks

    readonly property color focus: foreground                          // the keyboard focus ring: 2 px of ink
    readonly property color scrim: dark ? "#b30e0d0a" : "#8c17150f"      // dims the app behind a dialog: opaque matte, no blur
    readonly property color wire: dark ? "#e5e0d0" : "#17150f"          // the car drawing's lines (at a fraction of opacity)

    // Grid: a 4 px micro step and an 8 px macro step; every gap is one of these.
    readonly property int inset: 16                // the one inset of everything inside a pane, in line with its title

    // Type: a 1.2 (minor third) scale on 4 px line heights: 12/16 ids and units, 14/20 body, 18/24 headings, 20/28
    // sub-figures, 24/32 live figures, 30/40 hero figures.
    readonly property int t12: 12
    readonly property int t14: 14
    readonly property int t18: 18
    readonly property int t20: 20
    readonly property int t24: 24
    readonly property int t30: 30
    readonly property string sans: "Noto Sans"
    readonly property string display: "Barlow Semi Condensed"   // the dials' big figures, like an instrument cluster's numerals
    readonly property string mono: "Noto Sans Mono"
    readonly property var figures: ({ "tnum": 1, "zero": 1 })   // tabular digits that do not jitter, a zero unlike O

    // Motion: critically damped (no bounce: a panel that overshoots makes the eye read its words twice), interruptible, and
    // never in the way. `fast` is a colour crossfade under the pointer; a press inverts at once (0 ms). Springs for Qt's
    // SpringAnimation, fitted to the closed-form curves (mass 1; Qt has no `stiffness`): a panel, 0.32 s.
    // With reduce motion, spatial moves are off and what is left is a short fade.
    readonly property int fast: reduceMotion ? 0 : 90
    readonly property int normal: reduceMotion ? 100 : 220
    readonly property int fade: 100
    readonly property real panelSpring: 3.71
    readonly property real panelDamping: 0.428
    readonly property real pressScale: 0.985       // a pressed control, at once on pointer-down
    readonly property real pressDuration: 0.18     // its recovery (CriticalSpring), seconds
    readonly property int hold: 1200               // hold-to-confirm, ms

    // Set by Main: the moment the car has just come on (the dials sweep once, as an instrument cluster does at key-on; only in
    // this window, so revisiting a screen does not sweep again).
    property bool ignition: false

    // a figure's tone from the backend: 0 normal, 1 warning, 2 fault
    function tone(t) { return t === 2 ? fault : t === 1 ? warn : foreground }
}
