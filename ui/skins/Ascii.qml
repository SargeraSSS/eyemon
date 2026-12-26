pragma ComponentBehavior: Bound

import QtQuick

Item {
    id: ascii

    required property var view
    required property Item scene

    readonly property int cellHeight: Math.max(Math.round(height / 84), 8)
    readonly property int cellWidth: Math.max(Math.round(cellHeight * 0.52), 4)
    readonly property size grid: Qt.size(Math.max(Math.floor(width / cellWidth), 1), Math.max(Math.floor(height / cellHeight), 1))
    readonly property int glyphs: 95

    ShaderEffectSource {
        id: sceneTexture
        sourceItem: ascii.scene
        textureSize: Qt.size(ascii.grid.width * 4, ascii.grid.height * 6)
        hideSource: true
        smooth: true
        visible: false
    }

    Row {
        id: letters
        visible: false
        Repeater {
            model: ascii.glyphs
            Text {
                required property int index
                width: ascii.cellWidth
                height: ascii.cellHeight
                text: String.fromCharCode(32 + index)
                textFormat: Text.PlainText
                color: "white"
                font.family: ascii.view.iconFont || "monospace"
                font.pixelSize: ascii.cellWidth / 0.6
                font.bold: true
                renderType: Text.NativeRendering
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
            }
        }
    }

    ShaderEffectSource {
        id: atlasTexture
        sourceItem: letters
        textureSize: Qt.size(ascii.glyphs * ascii.cellWidth, ascii.cellHeight)
        smooth: false
        visible: false
    }

    ShaderEffectSource {
        id: shapeTexture
        width: ascii.glyphs
        height: 2
        textureSize: Qt.size(ascii.glyphs, 2)
        smooth: false
        visible: false
        sourceItem: ShaderEffect {
            width: ascii.glyphs
            height: 2
            blending: false
            property real glyphs: ascii.glyphs
            property var atlas: atlasTexture
            vertexShader: "../shaders/quad.vert.qsb"
            fragmentShader: "../shaders/shape.frag.qsb"
        }
    }

    ShaderEffectSource {
        id: cellTexture
        width: ascii.grid.width
        height: ascii.grid.height
        textureSize: ascii.grid
        smooth: false
        visible: false
        sourceItem: ShaderEffect {
            width: ascii.grid.width
            height: ascii.grid.height
            blending: false
            property real glyphs: ascii.glyphs
            property size grid: ascii.grid
            property color background: ascii.view.canvas
            property color foreground: ascii.view.foreground
            property var scene: sceneTexture
            property var shape: shapeTexture
            vertexShader: "../shaders/quad.vert.qsb"
            fragmentShader: "../shaders/match.frag.qsb"
        }
    }

    Rectangle {
        anchors.fill: parent
        color: ascii.view.background
    }

    ShaderEffect {
        width: ascii.grid.width * ascii.cellWidth
        height: ascii.grid.height * ascii.cellHeight
        x: Math.floor((ascii.width - width) / 2)
        y: Math.floor((ascii.height - height) / 2)
        blending: solid < 1
        property real solid: ascii.view.background.a
        property real glyphs: ascii.glyphs
        property size grid: ascii.grid
        property color background: ascii.view.canvas
        property var cells: cellTexture
        property var atlas: atlasTexture
        vertexShader: "../shaders/quad.vert.qsb"
        fragmentShader: "../shaders/ascii.frag.qsb"
    }
}
