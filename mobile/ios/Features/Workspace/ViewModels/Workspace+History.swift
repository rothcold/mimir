import Foundation

extension Workspace {
    func clearThreadHistory() {
        historyGeneration += 1
        agents.timeline = AgentTimeline()
        historyWindow = nil
        turns = []
        updates = [:]
        threadHistoryLoaded = false
        historyVerified = false
        loadingEarlierHistory = false
        openedActivityTurns = []
        if usesHistoryWindow, case .thread(let chat) = panel { drafts[.thread(chat)]?.approval = nil }
    }

    func currentHistory(_ chat: String, _ generation: Int) -> Bool {
        !historySuspended && generation == historyGeneration && panel == .thread(chat)
    }

    func projectHistory(_ chat: String) {
        let items = historyWindow?.rows ?? []
        let ids = Set(items.map(\.id))
        var projected = items.map(\.turn)
        if historyIncludesLatest {
            projected += historyCache.receipts(chat: chat).filter { !ids.contains($0.id) }.map(\.turn)
        }
        turns = projected
        threadHistoryLoaded = historyWindow != nil || !turns.isEmpty
        openedActivityTurns.formIntersection(ids)
        updates = updates.filter { ids.contains($0.key) }
    }

    func refreshHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        if var window = historyWindow {
            var cursors = Set<String>()
            delta: while true {
                guard cursors.insert(window.since).inserted else { throw APIError.incompatible }
                let result = try await api.historyChanges(chat: chat, since: window.since)
                guard currentHistory(chat, generation) else { return }
                switch result {
                case .reset:
                    historyCache.invalidate(chat: chat)
                    historyWindow = nil
                    historyVerified = false
                    updates = [:]
                    openedActivityTurns = []
                    seen.removeAll()
                    drafts[.thread(chat)]?.approval = nil
                    projectHistory(chat)
                    break delta
                case .changes(let items, let since, let more):
                    window = try applyHistoryChanges(window: window, items: items, since: since, more: more)
                    try historyCache.advance(chat: chat, since: since, items: items, more: more)
                    reconcileHistory(chat, items: items)
                    historyWindow = window
                    projectHistory(chat)
                    if !more { break delta }
                }
            }
        }
        if historyWindow == nil { try await fetchLatestHistory(chat, api: api, generation: generation) }
        guard currentHistory(chat, generation) else { return }
        if let replyTarget {
            var cursors = Set<String>()
            while !turns.contains(where: { $0.id == replyTarget.id }), let older = historyWindow?.older {
                guard cursors.insert(older).inserted else { throw APIError.incompatible }
                try await fetchEarlierHistory(chat, api: api, generation: generation)
                guard currentHistory(chat, generation) else { return }
            }
        }
        historyVerified = true
        try await loadWindowActivity(chat, api: api, generation: generation)
    }

    private func reconcileHistory(_ chat: String, items: [WindowTurn]) {
        historyCache.reconcile(chat: chat, items: items)
        let scope = DraftScope.thread(chat)
        if let request = pending[scope], items.contains(where: { $0.id == request.id }) {
            pending[scope] = nil
            drafts[scope] = nil
        }
    }

    private func fetchLatestHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        let page = try await api.latestHistory(chat: chat)
        guard currentHistory(chat, generation) else { return }
        historyWindow = try historyCache.put(chat: chat, page: page)
        reconcileHistory(chat, items: page.items)
        projectHistory(chat)
    }

    private func fetchEarlierHistory(_ chat: String, api: NativeAPI, generation: Int) async throws {
        guard let window = historyWindow, let older = window.older else { return }
        loadingEarlierHistory = true
        defer { if currentHistory(chat, generation) { loadingEarlierHistory = false } }
        let page = try await api.latestHistory(chat: chat, older: older)
        guard currentHistory(chat, generation) else { return }
        historyWindow = try prependHistory(window: window, page: page)
        reconcileHistory(chat, items: page.items)
        projectHistory(chat)
    }

    func loadEarlierHistory() async {
        guard usesHistoryWindow, hasEarlierHistory, case .thread(let chat) = panel else { return }
        await use { api in
            let generation = historyGeneration
            guard currentHistory(chat, generation) else { return }
            try await fetchEarlierHistory(chat, api: api, generation: generation)
            try await loadWindowActivity(chat, api: api, generation: generation)
        }
    }

    func jumpToFirstUnread() async {
        if multiAgent { await earlierAgentHistory(firstUnread: true); return }
        guard case .thread(let chat) = panel, let unread = entryUnread, !unread.isEmpty else { return }
        let generation = historyGeneration
        guard currentHistory(chat, generation), !usesHistoryWindow || historyVerified else { return }
        let answers = turns.lazy.filter { $0.answer != nil }
        if unread.isSubset(of: answers.map(\.id)), let first = answers.first(where: { unread.contains($0.id) }) {
            targetFirstUnread(first.id)
            return
        }
        await use { api in
            guard currentHistory(chat, generation), var window = historyWindow else { return }
            // Search off-screen: only the destination should become visible for read receipts.
            if !window.includesLatest {
                let latest = try await api.latestHistory(chat: chat)
                guard currentHistory(chat, generation) else { return }
                window = try historyCache.put(chat: chat, page: latest)
            }
            var remaining = unread
            var cursors = Set<String>()
            while true {
                remaining.subtract(window.rows.lazy.filter { $0.turn.answer != nil }.map(\.id))
                guard !remaining.isEmpty, let older = window.older else { break }
                guard cursors.insert(older).inserted else { throw APIError.incompatible }
                let page = try await api.latestHistory(chat: chat, older: older)
                guard currentHistory(chat, generation) else { return }
                window = try prependHistory(window: window, page: page)
            }
            guard let first = window.rows.first(where: { $0.turn.answer != nil && unread.contains($0.id) }) else { return }
            historyWindow = window
            reconcileHistory(chat, items: window.rows)
            projectHistory(chat)
            targetFirstUnread(first.id)
            try await loadWindowActivity(chat, api: api, generation: generation)
        }
    }

    private func targetFirstUnread(_ id: String) {
        openedActivityTurns.remove(id)
        replyTarget = .firstUnread(id)
    }

    func jumpToLatestHistory() async {
        guard usesHistoryWindow, !historyIncludesLatest, case .thread(let chat) = panel else { return }
        await use { api in
            guard !historySuspended else { return }
            clearThreadHistory()
            replyTarget = nil
            seen.removeAll()
            try await loadThread(chat, api: api)
        }
    }

    func toggleActivity(turnID: String) async {
        guard usesHistoryWindow, historyVerified, case .thread(let chat) = panel else { return }
        await use { api in
            let generation = historyGeneration
            guard currentHistory(chat, generation), let row = historyWindow?.rows.first(where: { $0.id == turnID }),
                  row.hasUpdates else { return }
            if openedActivityTurns.remove(turnID) != nil {
                if !isLiveActivity(row) { updates[turnID] = nil }
            } else {
                openedActivityTurns.insert(turnID)
                let activity = try await api.updates(chat: chat, turn: turnID)
                guard currentHistory(chat, generation) else { return }
                updates[turnID] = activity
            }
        }
    }

    private func isLiveActivity(_ row: WindowTurn) -> Bool {
        switch row.turn.state {
        case .accepted, .reserved, .unknown, .queued: row.hasUpdates
        case .released, .answered: false
        }
    }

    private func loadWindowActivity(_ chat: String, api: NativeAPI, generation: Int) async throws {
        guard currentHistory(chat, generation) else { return }
        let rows = (historyWindow?.rows ?? []).filter { $0.hasUpdates && (isLiveActivity($0) || openedActivityTurns.contains($0.id)) }
        var activity: [String: [TurnUpdate]] = [:]
        for row in rows {
            activity[row.id] = try await api.updates(chat: chat, turn: row.id)
            guard currentHistory(chat, generation) else { return }
        }
        updates = activity
    }
}

