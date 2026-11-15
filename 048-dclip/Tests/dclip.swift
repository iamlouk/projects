import Testing
import Foundation
@testable import dclip

private func date(_ seconds: TimeInterval) -> Date {
    Date(timeIntervalSince1970: seconds)
}

@Test func historyAddsMostRecentFirst() {
    let history = ClipboardHistory()
    history.add("first", at: date(1))
    history.add("second", at: date(2))
    #expect(history.entries.map(\.text) == ["second", "first"])
    #expect(history.entries[0].timestamp == date(2))
}

@Test func duplicateMovesToTopWithFreshTimestamp() {
    let history = ClipboardHistory()
    history.add("a", at: date(1))
    history.add("b", at: date(2))
    history.add("a", at: date(3))
    #expect(history.entries.map(\.text) == ["a", "b"])
    #expect(history.entries[0].timestamp == date(3))
}

@Test func historyTrimsToMaxCount() {
    let history = ClipboardHistory(maxCount: 3)
    for i in 0..<5 {
        history.add("item \(i)", at: date(TimeInterval(i)))
    }
    #expect(history.entries.map(\.text) == ["item 4", "item 3", "item 2"])
    history.maxCount = 2
    #expect(history.entries.count == 2)
}

@Test func increasingMaxCountKeepsEntriesAndExactFitTrimsNothing() {
    let history = ClipboardHistory(maxCount: 2)
    history.add("a", at: date(1))
    history.add("b", at: date(2))
    history.maxCount = 5
    history.add("c", at: date(3))
    #expect(history.entries.count == 3)
    history.maxCount = 3
    #expect(history.entries.count == 3)
}

@Test func oversizedEntryKeepsNoTextButDeduplicatesByFingerprint() {
    let big = String(repeating: "x", count: Defaults.maxItemBytes + 1)
    let history = ClipboardHistory()
    history.add("small", at: date(1))
    history.add(big, at: date(2))
    history.add(big, at: date(3))
    #expect(history.entries.count == 2)
    #expect(history.entries[0].text == nil)
    #expect(history.entries[0].fingerprint != nil)
    #expect(history.entries[0].timestamp == date(3))
}

@Test func oversizedFingerprintIsStableAndNeverMatchesStoredText() {
    let big = String(repeating: "x", count: Defaults.maxItemBytes + 1)
    let other = String(repeating: "y", count: Defaults.maxItemBytes + 1)
    let history = ClipboardHistory()
    history.add(big, at: date(1))
    history.add(other, at: date(2))
    history.add(big, at: date(3))
    #expect(history.entries.count == 2)
    let fingerprints = history.entries.compactMap(\.fingerprint)
    #expect(fingerprints.count == 2)
    #expect(fingerprints[0] != fingerprints[1])
    let fresh = ClipboardHistory()
    fresh.add(big, at: date(4))
    #expect(fresh.entries[0].fingerprint == fingerprints[0])
    let mixed = ClipboardHistory()
    mixed.add(big)
    mixed.add("small")
    #expect(mixed.entries.count == 2)
}

@Test func historyEntryCodableRoundTrip() throws {
    let entries = [
        HistoryEntry(kind: .stored(text: "hello"), timestamp: date(1)),
        HistoryEntry(kind: .oversized(fingerprint: "abc123"), timestamp: date(2)),
    ]
    let decoded = try JSONDecoder().decode([HistoryEntry].self, from: JSONEncoder().encode(entries))
    #expect(decoded == entries)
}

@Test func clearEmptiesHistory() {
    let history = ClipboardHistory()
    history.add("a")
    history.clear()
    #expect(history.entries.isEmpty)
}

@Test func previewCollapsesWhitespaceAndTruncates() {
    #expect(MenuText.preview(of: "hello\n  world\t!", maxLength: 20) == "hello world !")
    let long = String(repeating: "a", count: 25)
    #expect(MenuText.preview(of: long, maxLength: 20) == String(repeating: "a", count: 20) + "…")
}

@Test func previewBoundaryAtExactlyMaxLength() {
    let exact = String(repeating: "a", count: 20)
    #expect(MenuText.preview(of: exact, maxLength: 20) == exact)
    #expect(MenuText.preview(of: exact + "b", maxLength: 20) == exact + "…")
}

@Test func rowTitleIsTimeWithSecondsThenPreview() {
    let title = MenuText.rowTitle(text: "hello world", timestamp: date(0), previewLength: 20, maxItemBytes: Defaults.maxItemBytes)
    #expect(title.range(of: #"^\d{2}:\d{2}:\d{2} · hello world$"#, options: .regularExpression) != nil)
    let oversized = MenuText.rowTitle(text: nil, timestamp: date(0), previewLength: 20, maxItemBytes: 8192)
    #expect(oversized.contains("larger than 8 KB"))
}

@Test func pollIntervalLabelCoversAllPresets() {
    #expect(MenuText.pollIntervalLabel(2) == "2 s")
    #expect(MenuText.pollIntervalLabel(0.5) == "0.5 s")
    for preset in Defaults.pollIntervalPresets {
        #expect(MenuText.pollIntervalLabel(preset).hasSuffix(" s"))
    }
}

@Test func autostartPlistContainsLabelExecutableAndRunAtLoad() {
    let xml = Autostart.plistXML(executablePath: "/tmp/dclip")
    #expect(xml.contains("<string>\(Autostart.label)</string>"))
    #expect(xml.contains("<string>/tmp/dclip</string>"))
    #expect(xml.contains("<key>RunAtLoad</key>"))
}

@Test func yamlRoundTrip() {
    var config = Config.fallback
    config.pollInterval = 2
    config.historySize = 25
    config.maxItemBytes = 8192
    config.previewLength = 60
    #expect(YamlConfig.parse(YamlConfig.serialize(config)) == config)
}

@Test func yamlParseFallsBackPerKeyOnMissingOrInvalidValues() {
    let parsed = YamlConfig.parse("""
    # comment
    settings:
      pollIntervalSeconds: 3
      historySize: 25
      maxItemBytes: -5
      previewLength: 33

    """)
    #expect(parsed.pollInterval == Config.fallback.pollInterval)
    #expect(parsed.historySize == 25)
    #expect(parsed.maxItemBytes == Config.fallback.maxItemBytes)
    #expect(parsed.previewLength == Config.fallback.previewLength)
}

@Test func yamlIgnoresUnknownKeysAndOtherSections() {
    let parsed = YamlConfig.parse("""
    futureSection:
      pollIntervalSeconds: 5
    settings:
      unknownKey: 1
      pollIntervalSeconds: 1
    pollIntervalSeconds: 2

    """)
    #expect(parsed.pollInterval == 1)
    #expect(parsed.historySize == Config.fallback.historySize)
}

@Test func yamlMalformedDocumentFallsBackEntirely() {
    let parsed = YamlConfig.parse("settings:\n  no colon in this line\n")
    #expect(parsed == Config.fallback)
}

@Test func yamlSerializeContainsSettingsSection() {
    let yaml = YamlConfig.serialize(Config.fallback)
    #expect(yaml.contains("settings:"))
    #expect(yaml.contains("pollIntervalSeconds"))
    #expect(YamlConfig.parse(yaml) == Config.fallback)
}

@Test func configStoreRoundTripsThroughTempFile() {
    let store = ConfigStore(fileURL: FileManager.default.temporaryDirectory
        .appendingPathComponent("dclip-test-\(UUID().uuidString)/dclip.yaml"))
    var config = Config.fallback
    config.historySize = 50
    store.save(config)
    #expect(FileManager.default.fileExists(atPath: store.fileURL.path))
    #expect(store.load() == config)
}

@Test func configStoreCreatesDefaultsWhenFileIsMissing() {
    let store = ConfigStore(fileURL: FileManager.default.temporaryDirectory
        .appendingPathComponent("dclip-test-\(UUID().uuidString)/dclip.yaml"))
    #expect(store.load() == Config.fallback)
    #expect(FileManager.default.fileExists(atPath: store.fileURL.path))
}
