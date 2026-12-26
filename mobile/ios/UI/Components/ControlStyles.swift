import SwiftUI

struct ActionStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    let palette: Palette
    enum Variant { case primary, outline, ghost }
    var variant: Variant = .outline
    var compact = false
    var fillsWidth = true

    func makeBody(configuration: Configuration) -> some View {
        let active = variant == .primary && configuration.role != .destructive
        let destructive = configuration.role == .destructive
        let solidDestructive = destructive && variant == .primary
        let foreground = active ? palette.primaryForeground
            : solidDestructive ? palette.destructiveForeground
            : destructive ? palette.destructive
            : variant == .ghost ? palette.accentForeground : palette.body
        let surface = active ? (configuration.isPressed && enabled ? palette.primaryPressed : palette.primary)
            : solidDestructive ? palette.destructive
            : destructive ? (configuration.isPressed && enabled ? palette.destructive.opacity(0.22) : palette.destructiveSurface)
            : configuration.isPressed ? palette.accent
            : variant == .ghost ? Color.clear : palette.field
        let outline = solidDestructive ? Color.clear
            : destructive ? palette.destructive.opacity(0.45)
            : variant != .outline ? Color.clear
            : configuration.isPressed ? palette.ring : palette.input
        return configuration.label
            .font(compact ? .callout.weight(.semibold) : .headline)
            .padding(.horizontal, compact ? 8 : 14)
            .padding(.vertical, 10)
            .frame(minWidth: MeridianSize.touch, minHeight: MeridianSize.touch)
            .frame(maxWidth: fillsWidth ? .infinity : nil)
            .foregroundStyle(foreground)
            .background(surface, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            .overlay {
                RoundedRectangle(cornerRadius: MeridianSize.radiusControl).strokeBorder(outline, lineWidth: 1)
            }
            .opacity(enabled ? 1 : 0.6)
            .contentShape(RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
    }
}

struct InputStyle: ViewModifier {
    let palette: Palette
    let focused: Bool

    func body(content: Content) -> some View {
        content
            .padding(MeridianSize.space3)
            .frame(minHeight: MeridianSize.touch)
            .background(palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            .overlay {
                RoundedRectangle(cornerRadius: MeridianSize.radiusControl)
                    .strokeBorder(focused ? palette.accentForeground : palette.input, lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
    }
}
