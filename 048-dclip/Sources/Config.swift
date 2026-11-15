import Foundation
import Darwin
import Yams

enum Defaults {
    static let defaultHistorySize = 10
    static let historySizePresets = [5, 10, 25, 50, 100]
    static let maxItemBytes = 4 * 1024
    static let bytesPerKB = 1024
    static let defaultPollInterval: TimeInterval = 0.5
    static let pollIntervalPresets: [TimeInterval] = [0.1, 0.25, 0.5, 1, 2, 5]
    static let previewLength = 40
    static let previewLengthPresets = [20, 40, 60, 80]
    static let statusIconSymbol = "doc.on.clipboard"
}

struct Config: Equatable {
    var pollInterval: TimeInterval
    var historySize: Int
    var maxItemBytes: Int
    var previewLength: Int

    static let fallback = Config(
        pollInterval: Defaults.defaultPollInterval,
        historySize: Defaults.defaultHistorySize,
        maxItemBytes: Defaults.maxItemBytes,
        previewLength: Defaults.previewLength
    )
}

// Real YAML via Yams; only the `settings:` section is read, other top-level
// sections are ignored for future extensibility. Invalid values fall back
// per key; a malformed document falls back entirely.
enum YamlConfig {
    static func parse(_ text: String) -> Config {
        var config = Config.fallback
        guard let root = try? Yams.load(yaml: text) as? [String: Any],
              let settings = root["settings"] as? [String: Any] else {
            return config
        }
        if let seconds = number(settings["pollIntervalSeconds"]),
           Defaults.pollIntervalPresets.contains(seconds) {
            config.pollInterval = seconds
        }
        if let size = int(settings["historySize"]), Defaults.historySizePresets.contains(size) {
            config.historySize = size
        }
        if let bytes = int(settings["maxItemBytes"]), bytes > 0 {
            config.maxItemBytes = bytes
        }
        if let length = int(settings["previewLength"]), Defaults.previewLengthPresets.contains(length) {
            config.previewLength = length
        }
        return config
    }

    static func serialize(_ config: Config) -> String {
        (try? Yams.dump(object: [
            "settings": [
                "pollIntervalSeconds": config.pollInterval,
                "historySize": config.historySize,
                "maxItemBytes": config.maxItemBytes,
                "previewLength": config.previewLength,
            ] as [String: Any]
        ])) ?? ""
    }

    private static func number(_ value: Any?) -> TimeInterval? {
        if let double = value as? Double { return double }
        if let int = value as? Int { return TimeInterval(int) }
        return nil
    }

    private static func int(_ value: Any?) -> Int? {
        if let int = value as? Int { return int }
        if let double = value as? Double, double.truncatingRemainder(dividingBy: 1) == 0 {
            return Int(double)
        }
        return nil
    }
}

final class ConfigStore: Sendable {
    static let shared = ConfigStore()

    let fileURL: URL

    init(fileURL: URL = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent(Strings.configPath)) {
        self.fileURL = fileURL
    }

    func load() -> Config {
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            let config = Config.fallback
            save(config)
            return config
        }
        do {
            return YamlConfig.parse(try String(contentsOf: fileURL, encoding: .utf8))
        } catch {
            writeError("cannot read \(fileURL.path): \(error)")
            return Config.fallback
        }
    }

    func save(_ config: Config) {
        do {
            try FileManager.default.createDirectory(
                at: fileURL.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try YamlConfig.serialize(config).write(to: fileURL, atomically: true, encoding: .utf8)
        } catch {
            writeError("cannot write \(fileURL.path): \(error)")
        }
    }

    private func writeError(_ message: String) {
        FileHandle.standardError.write(Data("dclip: \(message)\n".utf8))
    }
}

// Login item via a LaunchAgent plist — chosen over SMAppService because this
// is a plain Swift binary, not an .app bundle.
enum Autostart {
    static let label = "lou.dclip"
    static let plistDirectory = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent(Strings.launchAgentsPath)
    static var plistURL: URL {
        plistDirectory.appendingPathComponent("\(label).plist")
    }

    static var isEnabled: Bool {
        FileManager.default.fileExists(atPath: plistURL.path)
    }

    static func setEnabled(_ enabled: Bool) {
        if enabled {
            enable()
        } else {
            disable()
        }
    }

    private static func enable() {
        guard let executablePath = Bundle.main.executableURL?.path else { return }
        try? FileManager.default.createDirectory(at: plistDirectory, withIntermediateDirectories: true)
        try? plistXML(executablePath: executablePath).write(to: plistURL, atomically: true, encoding: .utf8)
        runLaunchctl(["bootstrap", "gui/\(getuid())", plistURL.path])
    }

    private static func disable() {
        runLaunchctl(["bootout", "gui/\(getuid())/\(label)"])
        try? FileManager.default.removeItem(at: plistURL)
    }

    static func plistXML(executablePath: String) -> String {
        """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0">
        <dict>
            <key>Label</key>
            <string>\(label)</string>
            <key>ProgramArguments</key>
            <array>
                <string>\(executablePath)</string>
            </array>
            <key>RunAtLoad</key>
            <true/>
        </dict>
        </plist>

        """
    }

    private static func runLaunchctl(_ arguments: [String]) {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: Strings.launchctlPath)
        process.arguments = arguments
        try? process.run()
        process.waitUntilExit()
    }
}
