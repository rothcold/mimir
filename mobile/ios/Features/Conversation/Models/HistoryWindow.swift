import Foundation

struct HistoryWindowState: Sendable {
    var rows: [WindowTurn]
    var older: String?
    var since: String
    var deltaCutoff: Int64
    var includesLatest: Bool
    // Carry admission through the last page even if a cap truncates the latest window mid-batch.
    fileprivate var admitsUnseenInDelta = false
}

struct ReceiptedTurn: Sendable {
    let id: String
    let text: String
    let attachments: [NativeAttachment]
    let sentAt: Int64?

    var turn: Turn { Turn(id: id, text: text, state: .queued, answer: nil, attachments: attachments, sentAt: sentAt) }
}

private let historyPageSize = 20
private let historyPageBytes = 512 * 1024

private func validateHistoryItems(_ items: [WindowTurn], ordered: Bool) throws {
    guard items.count <= historyPageSize, Set(items.map(\.id)).count == items.count,
          Set(items.map(\.orderSeq)).count == items.count, items.allSatisfy({ $0.orderSeq > 0 }),
          !ordered || zip(items, items.dropFirst()).allSatisfy({ $0.orderSeq < $1.orderSeq }) else {
        throw APIError.incompatible
    }
}

func latestWindow(from page: LatestHistoryPage) throws -> HistoryWindowState {
    try validateHistoryItems(page.items, ordered: true)
    return boundedWindow(HistoryWindowState(rows: page.items, older: page.older, since: page.since,
                                            deltaCutoff: page.items.last?.orderSeq ?? 0, includesLatest: true))
}

func prependHistory(window: HistoryWindowState, page: LatestHistoryPage) throws -> HistoryWindowState {
    try validateHistoryItems(page.items, ordered: true)
    guard page.older == nil || page.older != window.older else { throw APIError.incompatible }
    let loaded = Dictionary(uniqueKeysWithValues: window.rows.map { ($0.id, $0.orderSeq) })
    let head = window.rows.first?.orderSeq
    let earlier = try page.items.filter { row in
        if let sequence = loaded[row.id] {
            guard sequence == row.orderSeq else { throw APIError.incompatible }
            return false
        }
        guard head.map({ row.orderSeq < $0 }) ?? true else { throw APIError.incompatible }
        return true
    }
    var next = window
    next.rows = earlier + window.rows
    next.older = page.older
    return boundedWindow(next)
}

func applyHistoryChanges(window: HistoryWindowState, items: [WindowTurn], since: String,
                         more: Bool) throws -> HistoryWindowState {
    try validateHistoryItems(items, ordered: false)
    guard !more || since != window.since else { throw APIError.incompatible }
    var changes = Dictionary(uniqueKeysWithValues: items.map { ($0.id, $0) })
    var next = window
    next.since = since
    next.rows = try window.rows.map { row in
        guard let newer = changes.removeValue(forKey: row.id) else { return row }
        guard newer.orderSeq == row.orderSeq else { throw APIError.incompatible }
        return newer
    }
    let admitsUnseen = window.includesLatest || window.admitsUnseenInDelta
    if admitsUnseen {
        next.rows += changes.values.filter { $0.orderSeq > window.deltaCutoff }
        next.rows.sort { $0.orderSeq < $1.orderSeq }
    }
    // Revision pages can deliver new turns out of insertion order; keep the initial cutoff until the last page.
    next.admitsUnseenInDelta = more && admitsUnseen
    if !more { next.deltaCutoff = max(window.deltaCutoff, next.rows.last?.orderSeq ?? 0) }
    return boundedWindow(next)
}

private func boundedWindow(_ window: HistoryWindowState) -> HistoryWindowState {
    var bytes = cursorBytes(window)
    var next = window
    for (index, row) in window.rows.enumerated() {
        bytes += turnBytes(row.turn)
        if index >= 160 || bytes > 4 * 1024 * 1024 {
            next.rows = Array(window.rows.prefix(index))
            next.includesLatest = false
            break
        }
    }
    return next
}

private func cursorBytes(_ window: HistoryWindowState) -> Int {
    128 + window.since.utf8.count + (window.older?.utf8.count ?? 0)
}

private func turnBytes(_ turn: Turn) -> Int {
    let attachmentBytes = turn.attachments.reduce(0) { bytes, item in
        bytes + 128 + item.id.utf8.count + item.filename.utf8.count + item.mime.utf8.count + item.kind.utf8.count
    }
    return 256 + turn.id.utf8.count + turn.text.utf8.count + (turn.answer?.utf8.count ?? 0) + attachmentBytes
}

/// In-memory projections for one authorized connection; never stores live activity or credentials.
struct HistorySessionCache {
    private var pages: [String: HistoryWindowState] = [:]
    private var leastRecentChats: [String] = []
    private var recentReceipts: [(chat: String, receipt: ReceiptedTurn, bytes: Int)] = []

    mutating func get(chat: String) -> HistoryWindowState? {
        guard let window = pages[chat] else { return nil }
        leastRecentChats.removeAll { $0 == chat }
        leastRecentChats.append(chat)
        return window
    }

    @discardableResult
    mutating func put(chat: String, page: LatestHistoryPage) throws -> HistoryWindowState {
        let window = try latestWindow(from: page)
        store(chat: chat, window: window)
        return window
    }

    mutating func advance(chat: String, since: String, items: [WindowTurn], more: Bool) throws {
        guard let window = pages[chat] else { return }
        let next = try applyHistoryChanges(window: window, items: items, since: since, more: more)
        // Dropping the head would make its opaque older cursor unusable.
        store(chat: chat, window: next)
    }

    mutating func invalidate(chat: String) {
        pages.removeValue(forKey: chat)
        leastRecentChats.removeAll { $0 == chat }
    }

    mutating func recordReceipt(chat: String, receipt: ReceiptedTurn) {
        recentReceipts.removeAll { $0.chat == chat && $0.receipt.id == receipt.id }
        recentReceipts.append((chat, receipt, turnBytes(receipt.turn) + chat.utf8.count))
        while recentReceipts.count > historyPageSize || recentReceipts.reduce(0, { $0 + $1.bytes }) > historyPageBytes {
            recentReceipts.removeFirst()
        }
    }

    func receipts(chat: String) -> [ReceiptedTurn] {
        recentReceipts.filter { $0.chat == chat }.map(\.receipt)
    }

    mutating func reconcile(chat: String, items: [WindowTurn]) {
        let ids = Set(items.map(\.id))
        recentReceipts.removeAll { $0.chat == chat && ids.contains($0.receipt.id) }
    }

    mutating func clear() { self = Self() }

    private mutating func store(chat: String, window: HistoryWindowState) {
        invalidate(chat: chat)
        guard window.includesLatest, window.rows.count <= historyPageSize,
              pageBytes(chat: chat, window: window) <= historyPageBytes else { return }
        pages[chat] = window
        leastRecentChats.append(chat)
        while leastRecentChats.count > 6 || pages.reduce(0, { $0 + pageBytes(chat: $1.key, window: $1.value) }) > 2 * 1024 * 1024 {
            guard let oldest = leastRecentChats.first else { break }
            invalidate(chat: oldest)
        }
    }

    private func pageBytes(chat: String, window: HistoryWindowState) -> Int {
        window.rows.reduce(cursorBytes(window) + chat.utf8.count) { $0 + turnBytes($1.turn) }
    }
}
