// Test target for LaunchServices: writes one line when it is opened, then quits.
// It has no window and no Dock icon.
import AppKit

let log = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("open-target.log")

func note(_ text: String) {
    let line = Data((text + "\n").utf8)
    if let h = try? FileHandle(forWritingTo: log) {
        h.seekToEndOfFile(); h.write(line); try? h.close()
    } else {
        try? line.write(to: log)
    }
}

final class Delegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ n: Notification) {
        let boxed = ProcessInfo.processInfo.environment["APP_SANDBOX_CONTAINER_ID"] != nil
        note("opened, sandboxed=\(boxed)")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { NSApp.terminate(nil) }
    }
    func application(_ a: NSApplication, open urls: [URL]) {
        for u in urls { note("received url \(u.absoluteString)") }
    }
}
let d = Delegate()
NSApplication.shared.delegate = d
NSApplication.shared.run()
