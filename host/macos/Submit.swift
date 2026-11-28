import AppKit
import ApplicationServices

struct SubmitKey {
    static func run() {
        do {
            guard AXIsProcessTrusted() else {
                throw BridgeError("Разрешите VibeMic доступ в System Settings → Privacy & Security → Accessibility.")
            }
            guard let line = readLine(),
                  let request = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any] else {
                throw BridgeError("Некорректный запрос отправки.")
            }
            guard let app = NSWorkspace.shared.frontmostApplication,
                  !["dev.vibemic.desktop", "dev.vibemic.console"].contains(app.bundleIdentifier ?? ""),
                  app.processIdentifier != getppid() else {
                throw BridgeError("Сфокусируйте приложение, в которое нужно отправить сообщение.")
            }
            let bundle = app.bundleIdentifier ?? ""
            let apps = request["apps"] as? [String: String] ?? [:]
            let fallback = request["default"] as? String == "cmdEnter" ? "cmdEnter" : "enter"
            let choice = apps[bundle]
            let key = choice == "enter" || choice == "cmdEnter" ? choice! : fallback
            guard let source = CGEventSource(stateID: .privateState),
                  let down = CGEvent(keyboardEventSource: source, virtualKey: 36, keyDown: true),
                  let up = CGEvent(keyboardEventSource: source, virtualKey: 36, keyDown: false) else {
                throw BridgeError("Не удалось создать событие клавиши Enter.")
            }
            for event in [down, up] {
                event.flags = key == "cmdEnter" ? .maskCommand : []
                event.post(tap: .cghidEventTap)
            }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.05))
            reply(["ok": true, "key": key,
                   "app": ["bundleId": bundle, "name": app.localizedName ?? ""]])
        } catch {
            reply(["ok": false, "error": error.localizedDescription])
            exit(1)
        }
    }
}