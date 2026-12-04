import SwiftUI

struct ChangeServerButton: View {
    let workspace: Workspace
    let palette: Palette
    @Binding var form: ServerAccessForm
    var dismissFocus: () -> Void = {}

    var body: some View {
        Button(workspace.isOfficialSession ? "Use self-hosted server" : "Change server") {
            dismissFocus()
            form.clearSignIn()
            form.address = workspace.lastAddress
            form.pin = workspace.lastPin
            Task {
                if workspace.isOfficialSession { await workspace.useSelfHostedServer() }
                else { await workspace.changeServer() }
            }
        }
        .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
    }
}
