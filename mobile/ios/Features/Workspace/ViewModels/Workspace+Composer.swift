import Foundation

extension Workspace {
    func draft(_ scope: DraftScope) -> Draft { drafts[scope] ?? Draft() }
    func awaitingReceipt(_ scope: DraftScope) -> Bool { pending[scope] != nil }
    func discardPending(_ scope: DraftScope) { if !busy { pending[scope] = nil; agents.pending[scope] = nil } }

    func setText(_ text: String, scope: DraftScope) {
        guard pending[scope] == nil else { return }
        var draft = draft(scope)
        if !isSlash(text) { draft.approval = nil }
        else if !isSlash(draft.text), case .thread = scope {
            let cards = updates.values.flatMap { $0 }.filter { !$0.choices.isEmpty }
            draft.approval = cards.count == 1 ? cards.first?.id : nil
        }
        draft.text = text
        drafts[scope] = draft
    }

    func removeAttachment(_ id: String, scope: DraftScope) {
        guard !busy, pending[scope] == nil else { return }
        drafts[scope]?.attachments.removeAll { $0.id == id }
    }

    func attach(_ files: [URL], scope: DraftScope) async {
        guard pending[scope] == nil else { return }
        guard draft(scope).attachments.count + files.count <= 8 else { message = "A message can have up to eight files."; return }
        await use(transfer: true) { api in
            for file in files {
                let attachment = try await api.upload(file, purpose: .turn, mime: nil)
                var updated = draft(scope)
                updated.attachments.append(attachment)
                drafts[scope] = updated
            }
        }
    }

    func send(_ scope: DraftScope) async {
        let draft = draft(scope)
        guard draft.hasContent else { return }
        if multiAgent { await sendAgentMessage(scope); return }
        if let choice = approvalCommand(draft.text) {
            guard case .thread(let chat) = scope, let id = draft.approval, draft.attachments.isEmpty,
                  updates.values.flatMap({ $0 }).contains(where: { $0.id == id && $0.choices.contains(choice) }) else {
                message = "Use a currently displayed approval card for this decision. It was not sent."
                return
            }
            await decide(chat: chat, id: id, choice: choice, clearDraft: true)
            return
        }
        await use { api in
            let value = pending[scope] ?? WireMessage(id: UUID().uuidString.lowercased(), text: draft.text,
                                                     attachments: draft.attachments.map(\.id))
            pending[scope] = value
            do { try await enqueue(value, in: scope, attachments: draft.attachments, api: api) }
            catch APIError.rejected(let code, let detail) {
                if code != .unauthorized { pending[scope] = nil }
                throw APIError.rejected(code, detail)
            }
            pending[scope] = nil
            drafts[scope] = nil
            try await refreshWorkspace(api)
        }
    }

    private func enqueue(_ value: WireMessage, in scope: DraftScope, attachments: [NativeAttachment], api: NativeAPI) async throws {
        let chat: String
        let sentAt: Int64?
        let fresh: Bool
        switch scope {
        case .category(let category):
            let receipt: CreatedThread = try await api.call(.startThread(channel: category, message: value), .threadStarted)
            guard receipt.id == value.id else { throw APIError.incompatible }
            chat = receipt.id
            sentAt = receipt.sentAt
            fresh = receipt.fresh
            setPanel(.thread(chat))
        case .thread(let thread):
            let receipt: QueuedTurn = try await api.call(.sendTurn(chat: thread, message: value), .turnSent)
            guard receipt.id == value.id else { throw APIError.incompatible }
            chat = thread
            sentAt = receipt.sentAt
            fresh = receipt.fresh
        }
        if fresh, usesHistoryWindow, !historySuspended {
            if panel == .thread(chat), !historyIncludesLatest {
                clearThreadHistory()
                replyTarget = nil
                seen.removeAll()
            }
            historyCache.recordReceipt(chat: chat, receipt: ReceiptedTurn(id: value.id, text: value.text, attachments: attachments,
                                                                         sentAt: sentAt))
            if panel == .thread(chat) { projectHistory(chat) }
        }
    }
}

