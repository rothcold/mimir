import SwiftUI

struct InstrumentLabel: View {
    let text: String
    let palette: Palette
    var foreground: Color? = nil

    var body: some View {
        Text(verbatim: text.uppercased())
            .font(.caption2.monospaced().weight(.medium))
            .tracking(0.7)
            .foregroundStyle(foreground ?? palette.mutedForeground)
    }
}

struct MeridianMark: View {
    var body: some View {
        Image("Meridian")
            .resizable()
            .scaledToFit()
            .frame(width: 28, height: 28)
            .accessibilityHidden(true)
    }
}

/// The numbered directory below the plot is its accessible, full-length index.
struct OrbitalPlate: View {
    let palette: Palette
    let label: String
    let count: Int
    var indexed = true
    @ScaledMetric(relativeTo: .caption2) private var height: CGFloat = 126

    var body: some View {
        Canvas { context, size in
            let width = size.width, height = size.height
            var grid = Path()
            for column in stride(from: CGFloat(14), to: width, by: 22) {
                grid.move(to: CGPoint(x: column, y: 0))
                grid.addLine(to: CGPoint(x: column, y: height))
            }
            for row in stride(from: CGFloat(15), to: height, by: 22) {
                grid.move(to: CGPoint(x: 0, y: row))
                grid.addLine(to: CGPoint(x: width, y: row))
            }
            context.stroke(grid, with: .color(palette.grid), lineWidth: 0.7)
            var stars = Path()
            for index in 0..<64 {
                let column = CGFloat((index * 63 + index * index) % 347) / 347 * width
                let row = CGFloat((index * 47 + index * index) % 131) / 131 * height
                stars.move(to: CGPoint(x: column, y: row))
                stars.addLine(to: CGPoint(x: column + 1.2, y: row))
            }
            context.stroke(stars, with: .color(palette.orbit), lineWidth: 1)
            var rings = Path()
            for scale in [0.18, 0.32, 0.49] {
                let radiusX = width * scale, radiusY = height * scale * 1.35
                rings.addEllipse(in: CGRect(x: width * 0.52 - radiusX, y: height * 0.61 - radiusY, width: 2 * radiusX, height: 2 * radiusY))
            }
            context.stroke(rings, with: .color(palette.orbit), lineWidth: 0.8)
            let points = [CGPoint(x: width * 0.18, y: height * 0.73), CGPoint(x: width * 0.51, y: height * 0.46),
                          CGPoint(x: width * 0.82, y: height * 0.48)].prefix(count)
            var route = Path()
            route.move(to: CGPoint(x: 0, y: height * 0.9))
            for point in points { route.addLine(to: point) }
            if points.count == 3 { route.addLine(to: CGPoint(x: width, y: height * 0.19)) }
            context.stroke(route, with: .color(palette.route), lineWidth: 1.4)
            for (index, point) in points.enumerated() {
                let dot = CGRect(x: point.x - 3, y: point.y - 3, width: 6, height: 6)
                context.fill(Path(ellipseIn: dot), with: .color(index == 0 ? palette.accentForeground : palette.waypoint))
                if index == 0 {
                    context.stroke(Path(ellipseIn: dot.insetBy(dx: -6, dy: -6)), with: .color(palette.accentForeground), lineWidth: 1)
                }
                if indexed {
                    context.draw(Text(indexLabel(index)).font(.caption2.monospaced()).foregroundStyle(palette.plotForeground),
                                 at: CGPoint(x: point.x + 10, y: point.y - 9), anchor: .bottomLeading)
                }
            }
        }
        .overlay(alignment: .topLeading) {
            InstrumentLabel(text: label, palette: palette, foreground: palette.plotForeground)
                .padding(8)
                .background(palette.plot, in: RoundedRectangle(cornerRadius: 6))
                .padding(4)
        }
        .frame(height: height)
        .background(palette.plot)
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .accessibilityHidden(true)
    }
}

func indexLabel(_ index: Int) -> String { String(format: "%02d", index + 1) }

struct WorkspacePrivacyCover: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let palette: Palette
    var protects = true

    func body(content: Content) -> some View {
        let covered = protects && scenePhase != .active
        content
            .opacity(covered ? 0 : 1)
            .accessibilityHidden(covered)
            .allowsHitTesting(!covered)
            .overlay {
                if covered { palette.background.ignoresSafeArea().accessibilityHidden(true) }
            }
    }
}

struct WorkspaceSheet<Content: View>: View {
    let title: String
    let section: String
    let palette: Palette
    let done: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: done) {
                Text("Done")
                    .font(.callout.weight(.semibold))
                    .padding(.horizontal, 12)
                    .frame(minWidth: 44, minHeight: 44)
                    .background(palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                    .overlay { RoundedRectangle(cornerRadius: MeridianSize.radiusControl).strokeBorder(palette.input).allowsHitTesting(false) }
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.horizontal, 16)
            .padding(.top, 22)
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    WorkspaceHeading(title, palette: palette, section: section)
                    content
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .foregroundStyle(palette.body)
        .modifier(WorkspacePrivacyCover(palette: palette))
        .presentationBackground(palette.background)
        .presentationDragIndicator(.visible)
    }
}

struct SheetRowStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled
    let palette: Palette

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .multilineTextAlignment(.leading)
            .foregroundStyle(enabled ? palette.body : palette.mutedForeground)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .padding(.vertical, 3)
            .padding(.horizontal, 8)
            .background(configuration.isPressed ? palette.accent : .clear)
            .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
            .contentShape(Rectangle())
    }
}
