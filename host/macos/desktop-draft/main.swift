import AppKit
import ApplicationServices
import Foundation

func reply(_ result: [String: Any]) {
    guard let encoded = try? JSONSerialization.data(withJSONObject: result) else { return }
    FileHandle.standardOutput.write(encoded + Data([0x0a]))
}

if CommandLine.arguments.dropFirst().elementsEqual(["--approval"]) {
    ApprovalTarget.run()
    exit(0)
}

if CommandLine.arguments.dropFirst().elementsEqual(["--submit"]) {
    SubmitKey.run()
    exit(0)
}

if CommandLine.arguments.dropFirst().elementsEqual(["--native-dictation"]) {
    NativeDictation.run()
    exit(0)
}

do {
    guard AXIsProcessTrusted() else {
        throw BridgeError("Разрешите VibeMic доступ в System Settings → Privacy & Security → Accessibility.")
    }
    let target = try Destination.focused()
    reply(["ok": true, "app": target.appInfo])
    if let command = readLine() {
        let text = try JSONDecoder().decode(String.self, from: Data(command.utf8))
        if !text.isEmpty {
            try target.insert(text)
            // The clipboard fallback restores the prior clipboard on this run loop.
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.55))
        }
        reply(["ok": true])
    }
} catch {
    reply(["ok": false, "error": error.localizedDescription])
    exit(1)
}
