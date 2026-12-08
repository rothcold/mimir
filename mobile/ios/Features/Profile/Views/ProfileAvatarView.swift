import SwiftUI

struct ProfileAvatarView: View {
    let role: Workspace.IdentityRole
    let image: CGImage?
    let size: CGFloat
    let palette: Palette

    var body: some View {
        let shape = ProfileAvatarShape(role: role)
        ZStack {
            palette.field
            if let image {
                Image(decorative: image, scale: 1).resizable().scaledToFill()
            } else {
                Image(systemName: role == .agent ? "sparkle" : "person")
                    .font(.system(size: size / 2, weight: .medium))
                    .foregroundStyle(role == .agent ? palette.accentForeground : palette.foreground)
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .overlay { shape.stroke(palette.input, lineWidth: 1) }
        .accessibilityHidden(true)
    }
}

private struct ProfileAvatarShape: Shape {
    let role: Workspace.IdentityRole

    func path(in rect: CGRect) -> Path {
        guard role == .agent else {
            return RoundedRectangle(cornerRadius: rect.width * 0.22).path(in: rect)
        }
        let shoulder = rect.height / 4
        return Path { path in
            path.addLines([
                CGPoint(x: rect.midX, y: rect.minY), CGPoint(x: rect.maxX, y: rect.minY + shoulder),
                CGPoint(x: rect.maxX, y: rect.maxY - shoulder), CGPoint(x: rect.midX, y: rect.maxY),
                CGPoint(x: rect.minX, y: rect.maxY - shoulder), CGPoint(x: rect.minX, y: rect.minY + shoulder),
            ])
            path.closeSubpath()
        }
    }
}
