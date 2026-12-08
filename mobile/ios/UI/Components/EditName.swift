import SwiftUI

struct EditName: Identifiable {
    var id: String { title }
    let title: String
    var value: String
    let submit: @MainActor (String) async -> Void
}

extension View {
    func editName(_ edit: Binding<EditName?>) -> some View {
        modifier(WorkspaceNameAlert(edit: edit))
    }
}

private struct WorkspaceNameAlert: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let edit: Binding<EditName?>

    func body(content: Content) -> some View {
        content.alert(edit.wrappedValue?.title ?? "Edit name", isPresented: Binding(
            get: { edit.wrappedValue != nil }, set: { if !$0 { edit.wrappedValue = nil } }
        )) {
            TextField("Name", text: Binding(get: { edit.wrappedValue?.value ?? "" }, set: { edit.wrappedValue?.value = $0 }))
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                guard let field = edit.wrappedValue else { return }
                let name = field.value.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !name.isEmpty else { return }
                Task { await field.submit(name) }
            }
        }
        .onChange(of: scenePhase) { _, phase in if phase != .active { edit.wrappedValue = nil } }
    }
}
