import AppKit

@main
struct dclip {
    static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let controller = ClipboardController()
        controller.start()
        app.run()
    }
}
