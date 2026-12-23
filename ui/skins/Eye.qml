import QtQuick

ShaderEffect {
    id: eye

    required property var view
    required property Mood mood

    property real texel: 1
    property real solid: view.lettered ? 1 : view.background.a
    property real time: mood.time
    property real drift: mood.drift
    property real open: mood.open
    property real pupil: mood.pupil
    property real alert: mood.alert
    property real critical: mood.critical
    property real haze: mood.haze
    property real life: mood.life
    property real tears: mood.tears
    property real shock: mood.shock
    property real breath: mood.breath
    property real jitter: mood.jitter
    property size size: Qt.size(width, height)
    property point gaze: mood.gaze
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
    property var noise: ShaderEffectSource {
        width: 256
        height: 256
        textureSize: Qt.size(256, 256)
        wrapMode: ShaderEffectSource.Repeat
        smooth: true
        hideSource: true
        sourceItem: ShaderEffect {
            width: 256
            height: 256
            blending: false
            vertexShader: "../shaders/quad.vert.qsb"
            fragmentShader: "../shaders/noise.frag.qsb"
        }
    }

    blending: solid < 1
    vertexShader: "../shaders/quad.vert.qsb"
    fragmentShader: "../shaders/eye.frag.qsb"
}
