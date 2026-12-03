import SwiftUI

struct ActionStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    let palette: Palette
    var primary = false
    var compact = false

    func makeBody(configuration: Configuration) -> some View {
        let active = primary && enabled
        let destructive = enabled && configuration.role == .destructive
        let foreground = active ? palette.actionText : destructive ? palette.error : enabled ? palette.body : palette.secondary
        let surface = active ? (configuration.isPressed ? palette.actionPressed : palette.action)
            : destructive ? palette.errorSurface : (primary && !enabled ? palette.panel : palette.input)
        let outline = active ? Color.clear : configuration.isPressed ? palette.accent : palette.border
        return configuration.label
            .font(compact ? .callout.weight(.semibold) : .headline)
            .padding(.horizontal, compact ? 8 : 14)
            .padding(.vertical, 10)
            .frame(minWidth: 44, minHeight: 44)
            .frame(maxWidth: .infinity)
            .foregroundStyle(foreground)
            .background(surface, in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8).strokeBorder(outline, lineWidth: 1)
            }
            .contentShape(RoundedRectangle(cornerRadius: 8))
    }
}

struct InputStyle: ViewModifier {
    let palette: Palette
    let focused: Bool

    func body(content: Content) -> some View {
        content
            .padding(12)
            .frame(minHeight: 44)
            .background(palette.input, in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(focused ? palette.accent : palette.border, lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
    }
}
