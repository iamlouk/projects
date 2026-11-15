import Foundation
import CryptoKit

// Codable so a future persistence layer can just encode the entries array.
struct HistoryEntry: Codable, Equatable {
    enum Kind: Codable, Equatable {
        case stored(text: String)
        /// Text exceeded the size limit: only a fingerprint is kept, so
        /// duplicates are still detected without storing the text.
        case oversized(fingerprint: String)

        func matches(_ other: Kind) -> Bool {
            switch (self, other) {
            case (.stored(let a), .stored(let b)): return a == b
            case (.oversized(let a), .oversized(let b)): return a == b
            default: return false
            }
        }
    }

    let kind: Kind
    let timestamp: Date

    var text: String? {
        if case .stored(let text) = kind { return text }
        return nil
    }

    var fingerprint: String? {
        if case .oversized(let fingerprint) = kind { return fingerprint }
        return nil
    }
}

final class ClipboardHistory {
    private(set) var entries: [HistoryEntry] = []

    var maxCount: Int {
        didSet { trim() }
    }
    let maxItemBytes: Int

    init(maxCount: Int = Defaults.defaultHistorySize, maxItemBytes: Int = Defaults.maxItemBytes) {
        self.maxCount = maxCount
        self.maxItemBytes = maxItemBytes
    }

    @discardableResult
    func add(_ text: String, at timestamp: Date = Date()) -> HistoryEntry {
        let kind: HistoryEntry.Kind = text.utf8.count > maxItemBytes
            ? .oversized(fingerprint: Self.fingerprint(of: text))
            : .stored(text: text)
        let entry = HistoryEntry(kind: kind, timestamp: timestamp)
        if let index = entries.firstIndex(where: { $0.kind.matches(kind) }) {
            entries.remove(at: index)
        }
        entries.insert(entry, at: 0)
        trim()
        return entry
    }

    func clear() {
        entries.removeAll()
    }

    private func trim() {
        if entries.count > maxCount {
            entries.removeLast(entries.count - maxCount)
        }
    }

    private static func fingerprint(of text: String) -> String {
        SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
    }
}
