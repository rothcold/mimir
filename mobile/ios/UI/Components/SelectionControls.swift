import SwiftUI

struct MeridianPicker: View {
    let title: String
    let options: [String]
    @Binding var selection: String
    let palette: Palette

    var body: some View {
        Menu {
            Picker(title, selection: $selection) {
                ForEach(options, id: \.self) { Text($0) }
            }
            .pickerStyle(.inline)
        } label: {
            HStack(spacing: MeridianSize.space2) {
                Text(verbatim: selection).font(.body).foregroundStyle(palette.foreground)
                Spacer(minLength: 0)
                Image(systemName: "chevron.up.chevron.down").font(.caption).accessibilityHidden(true)
            }
            .padding(.horizontal, MeridianSize.space3)
            .frame(minHeight: MeridianSize.touch)
            .background(palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            .overlay { RoundedRectangle(cornerRadius: MeridianSize.radiusControl).strokeBorder(palette.input).allowsHitTesting(false) }
        }
        .accessibilityLabel(title)
        .accessibilityValue(selection)
    }
}

struct MeridianSwitch: View {
    let title: String
    @Binding var isOn: Bool
    let palette: Palette

    var body: some View {
        Toggle(title, isOn: $isOn)
            .toggleStyle(.switch)
            .tint(palette.primary)
            .frame(minHeight: MeridianSize.touch)
    }
}

struct MeridianListRow: View {
    let index: Int?
    let title: String
    let detail: String?
    let palette: Palette
    var command = false
    var archived = false

    var body: some View {
        HStack(spacing: MeridianSize.space2) {
            if let index { InstrumentLabel(text: indexLabel(index), palette: palette).fixedSize() }
            VStack(alignment: .leading, spacing: MeridianSize.space1) {
                Text(verbatim: title).font(command ? .headline.monospaced() : .headline).foregroundStyle(palette.foreground)
                if let detail { Text(verbatim: detail).font(.caption).foregroundStyle(palette.mutedForeground) }
                if archived { MeridianBadge(text: "Archived", emphasized: false, palette: palette) }
            }
            Spacer(minLength: 0)
            Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
        }
        .multilineTextAlignment(.leading)
        .frame(minHeight: MeridianSize.touch)
        .contentShape(Rectangle())
    }
}

struct MeridianDisclosureLabel: View {
    let title: String
    var expanded: Bool?
    let palette: Palette

    var body: some View {
        HStack(spacing: MeridianSize.space2) {
            if let expanded {
                Image(systemName: expanded ? "chevron.down" : "chevron.right").accessibilityHidden(true)
            }
            Text(title).font(.callout.weight(.semibold)).foregroundStyle(palette.body)
        }
        .frame(minHeight: MeridianSize.touch)
    }
}
