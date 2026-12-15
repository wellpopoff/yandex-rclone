import QtQuick
import QtQuick.Effects
import org.kde.kirigami as Kirigami

// Символическая иконка состояния (yd-*.svg): контур и глиф следуют цвету
// текста темы (colorization), цветная точка состояния рисуется поверх и
// совпадает с точкой в SVG-исходнике.
Item {
    id: root

    property url source
    property color accent: "transparent"
    property color tint: Kirigami.Theme.textColor

    readonly property real iconSide: Math.min(width, height)

    Image {
        anchors.fill: parent
        source: root.source
        fillMode: Image.PreserveAspectFit
        smooth: true
        layer.enabled: true
        layer.effect: MultiEffect {
            colorization: 1.0
            colorizationColor: root.tint
        }
    }

    Rectangle {
        visible: root.accent.a > 0
        width: root.iconSide * 3.4 / 16
        height: width
        radius: width / 2
        color: root.accent
        x: (root.width - root.iconSide) / 2 + root.iconSide * 12.7 / 16 - width / 2
        y: (root.height - root.iconSide) / 2 + root.iconSide * 12.7 / 16 - height / 2
    }
}
