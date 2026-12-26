import QtQuick

ShaderEffect {
    id: logo

    required property var view
    required property Mood mood

    readonly property var marks: ({
            alpine: "\uf300", centos: "\uf304", coreos: "\uf305", debian: "\uf306", devuan: "\uf307",
            elementary: "\uf309", fedora: "\uf30a", gentoo: "\uf30d", linuxmint: "\uf30e", mageia: "\uf310",
            manjaro: "\uf312", nixos: "\uf313", opensuse: "\uf314", raspbian: "\uf315", rhel: "\uf316",
            slackware: "\uf318", ubuntu: "\uf31b", almalinux: "\uf31d", artix: "\uf31f", deepin: "\uf321",
            endeavouros: "\uf322", guix: "\uf325", kali: "\uf327", openbsd: "\uf328", parrot: "\uf329",
            pop: "\uf32a", rocky: "\uf32b", solus: "\uf32d", void: "\uf32e", zorin: "\uf32f",
            neon: "\uf331", garuda: "\uf337", hyperbola: "\uf33a", mx: "\uf33f", parabola: "\uf340",
            qubes: "\uf342", tails: "\uf343", trisquel: "\uf344", archcraft: "\uf345", arcolinux: "\uf346",
            vanilla: "\uf366", postmarketos: "\uf374", "opensuse-tumbleweed": "\uf37d", "opensuse-leap": "\uf37e",
            nobara: "\uf380", openwrt: "\uf382", cachyos: "\uf385", freebsd: "\uf30c", arch: "\u{f08c7}"
        })
    readonly property string mark: marks[(view.distroIds ?? []).find(id => id in marks)] ?? "\uf31a"

    property real time: mood.time
    property real drift: mood.drift
    property real alert: mood.alert
    property real critical: mood.critical
    property real life: mood.life
    property real shock: mood.shock
    property real breath: mood.breath
    property real orbits: 0
    property real solid: view.lettered ? 1 : view.background.a
    property size size: Qt.size(width, height)
    property vector3d turn: mood.turn
    property vector4d levels: mood.levels
    property color background: view.canvas
    property color foreground: view.foreground
    property color cpu: view.hues.cpu ?? view.foreground
    property color gpu: view.hues.gpu ?? view.foreground
    property color mem: view.hues.mem ?? view.foreground
    property color net: view.hues.net ?? view.foreground
    property color iris: view.hues.eye ?? view.foreground
    property color alertColor: view.statusColors.alert ?? view.foreground
    property color criticalColor: view.statusColors.critical ?? view.foreground
    property var field: ShaderEffectSource {
        width: 128
        height: 128
        textureSize: Qt.size(128, 128)
        smooth: true
        sourceItem: ShaderEffect {
            width: 128
            height: 128
            blending: false
            vertexShader: "../shaders/quad.vert.qsb"
            fragmentShader: "../shaders/distance.frag.qsb"
            property var glyph: ShaderEffectSource {
                width: 128
                height: 128
                textureSize: Qt.size(128, 128)
                smooth: true
                sourceItem: Item {
                    width: 128
                    height: 128
                    TextMetrics {
                        id: ink
                        font.family: logo.view.iconFont
                        font.pixelSize: 200
                        text: logo.mark
                    }
                    Text {
                        readonly property real fit: 104 / Math.max(ink.tightBoundingRect.width, ink.tightBoundingRect.height, 1)
                        text: logo.mark
                        textFormat: Text.PlainText
                        color: "white"
                        font: ink.font
                        renderType: Text.CurveRendering
                        transformOrigin: Item.TopLeft
                        scale: fit
                        x: 64 - (ink.tightBoundingRect.x + ink.tightBoundingRect.width / 2) * fit
                        y: 64 - (baselineOffset + ink.tightBoundingRect.y + ink.tightBoundingRect.height / 2) * fit
                    }
                }
            }
        }
    }

    blending: solid < 1
    vertexShader: "../shaders/quad.vert.qsb"
    fragmentShader: "../shaders/logo.frag.qsb"
}
