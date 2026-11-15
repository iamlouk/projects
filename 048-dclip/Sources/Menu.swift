import AppKit
import Foundation

enum MenuText {
    private static let timeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = Strings.timeFormat
        return formatter
    }()

    static func time(_ date: Date) -> String {
        timeFormatter.string(from: date)
    }

    static func preview(of text: String, maxLength: Int) -> String {
        let collapsed = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if collapsed.count > maxLength {
            return String(collapsed.prefix(maxLength)) + "…"
        }
        return collapsed
    }

    static func rowTitle(text: String?, timestamp: Date, previewLength: Int, maxItemBytes: Int) -> String {
        let body = text.map { preview(of: $0, maxLength: previewLength) }
            ?? String(format: Strings.oversizedRowFormat, maxItemBytes / Defaults.bytesPerKB)
        return "\(time(timestamp))\(Strings.rowSeparator)\(body)"
    }

    static func pollIntervalLabel(_ interval: TimeInterval) -> String {
        interval.truncatingRemainder(dividingBy: 1) == 0
            ? "\(Int(interval)) s"
            : "\(interval) s"
    }
}

enum MenuAppearance {
    static let timestampFontSize: CGFloat = 11

    static func attributedRowTitle(text: String?, timestamp: Date, previewLength: Int, maxItemBytes: Int) -> NSAttributedString {
        let plain = MenuText.rowTitle(text: text, timestamp: timestamp, previewLength: previewLength, maxItemBytes: maxItemBytes)
        let attributed = NSMutableAttributedString(string: plain)
        attributed.addAttributes(
            [
                .foregroundColor: NSColor.secondaryLabelColor,
                .font: NSFont.menuFont(ofSize: timestampFontSize)
            ],
            range: NSRange(location: 0, length: MenuText.time(timestamp).count)
        )
        return attributed
    }
}

final class ClipboardController: NSObject, NSMenuDelegate {
    private var config: Config
    private let history: ClipboardHistory
    private let statusItem: NSStatusItem
    private var timer: Timer?
    private var lastChangeCount = -1

    override init() {
        config = ConfigStore.shared.load()
        history = ClipboardHistory(maxCount: config.historySize, maxItemBytes: config.maxItemBytes)
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        super.init()
        statusItem.button?.image = NSImage(systemSymbolName: Defaults.statusIconSymbol, accessibilityDescription: "dclip")
        rebuildMenu()
    }

    func start() {
        startTimer()
        poll()
    }

    private func startTimer() {
        timer?.invalidate()
        timer = Timer.scheduledTimer(
            timeInterval: config.pollInterval,
            target: self,
            selector: #selector(poll),
            userInfo: nil,
            repeats: true
        )
    }

    @objc func poll() {
        let pasteboard = NSPasteboard.general
        guard pasteboard.changeCount != lastChangeCount else { return }
        lastChangeCount = pasteboard.changeCount
        if let text = pasteboard.string(forType: .string) {
            history.add(text)
            rebuildMenu()
        }
    }

    func menuWillOpen(_ menu: NSMenu) {
        rebuildMenu()
    }

    private func rebuildMenu() {
        let menu = buildMenu()
        menu.delegate = self
        statusItem.menu = menu
    }

    private func buildMenu() -> NSMenu {
        let menu = NSMenu()
        if history.entries.isEmpty {
            menu.addItem(disabledItem(title: Strings.emptyHistory))
        }
        for entry in history.entries {
            let item = NSMenuItem(title: "", action: #selector(selectEntry(_:)), keyEquivalent: "")
            item.attributedTitle = MenuAppearance.attributedRowTitle(
                text: entry.text,
                timestamp: entry.timestamp,
                previewLength: config.previewLength,
                maxItemBytes: config.maxItemBytes
            )
            item.target = self
            item.representedObject = entry.text
            item.isEnabled = entry.text != nil
            item.toolTip = entry.text
            menu.addItem(item)
        }
        menu.addItem(.separator())
        menu.addItem(settingsItem())
        return menu
    }

    private func settingsItem() -> NSMenuItem {
        let submenu = NSMenu()
        submenu.addItem(presetSubmenu(
            title: Strings.pollIntervalTitle,
            presets: Defaults.pollIntervalPresets,
            current: config.pollInterval,
            label: MenuText.pollIntervalLabel,
            action: #selector(setPollInterval(_:))
        ))
        submenu.addItem(presetSubmenu(
            title: Strings.historySizeTitle,
            presets: Defaults.historySizePresets,
            current: config.historySize,
            label: { String(format: Strings.historySizeEntryFormat, $0) },
            action: #selector(setHistorySize(_:))
        ))
        submenu.addItem(presetSubmenu(
            title: Strings.previewLengthTitle,
            presets: Defaults.previewLengthPresets,
            current: config.previewLength,
            label: { String(format: Strings.previewLengthEntryFormat, $0) },
            action: #selector(setPreviewLength(_:))
        ))
        submenu.addItem(actionItem(title: Strings.clearHistoryTitle, action: #selector(clearHistory(_:))))
        let loginItem = actionItem(title: Strings.startAtLoginTitle, action: #selector(toggleAutostart(_:)))
        loginItem.state = Autostart.isEnabled ? .on : .off
        submenu.addItem(loginItem)
        submenu.addItem(.separator())
        submenu.addItem(actionItem(title: Strings.quitTitle, action: #selector(quitApp(_:)), keyEquivalent: "q"))
        let item = NSMenuItem(title: Strings.settingsTitle, action: nil, keyEquivalent: "")
        item.image = NSImage(systemSymbolName: Strings.settingsIconSymbol, accessibilityDescription: Strings.settingsTitle)
        item.submenu = submenu
        return item
    }

    private func presetSubmenu<T: Equatable>(
        title: String,
        presets: [T],
        current: T,
        label: (T) -> String,
        action: Selector
    ) -> NSMenuItem {
        let submenu = NSMenu()
        for preset in presets {
            let item = NSMenuItem(title: label(preset), action: action, keyEquivalent: "")
            item.target = self
            item.representedObject = preset
            item.state = preset == current ? .on : .off
            submenu.addItem(item)
        }
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = submenu
        return item
    }

    private func disabledItem(title: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.isEnabled = false
        return item
    }

    private func actionItem(title: String, action: Selector, keyEquivalent: String = "") -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: keyEquivalent)
        item.target = self
        return item
    }

    @objc private func selectEntry(_ sender: NSMenuItem) {
        guard let text = sender.representedObject as? String else { return }
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc private func setPollInterval(_ sender: NSMenuItem) {
        guard let interval = sender.representedObject as? TimeInterval else { return }
        config.pollInterval = interval
        ConfigStore.shared.save(config)
        startTimer()
        rebuildMenu()
    }

    @objc private func setHistorySize(_ sender: NSMenuItem) {
        guard let size = sender.representedObject as? Int else { return }
        config.historySize = size
        history.maxCount = size
        ConfigStore.shared.save(config)
        rebuildMenu()
    }

    @objc private func setPreviewLength(_ sender: NSMenuItem) {
        guard let length = sender.representedObject as? Int else { return }
        config.previewLength = length
        ConfigStore.shared.save(config)
        rebuildMenu()
    }

    @objc private func clearHistory(_ sender: NSMenuItem) {
        history.clear()
        rebuildMenu()
    }

    @objc private func toggleAutostart(_ sender: NSMenuItem) {
        Autostart.setEnabled(!Autostart.isEnabled)
        rebuildMenu()
    }

    @objc private func quitApp(_ sender: NSMenuItem) {
        NSApp.terminate(nil)
    }
}
