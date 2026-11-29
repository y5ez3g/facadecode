import AppKit
import CoreGraphics
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard args.count >= 3, let id = UInt32(args[1]),
      let app = NSWorkspace.shared.frontmostApplication,
      app.bundleIdentifier == "com.apple.Terminal",
      let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], 0)
        as? [[String: Any]],
      let window = windows.first(where: {
          ($0[kCGWindowLayer as String] as? Int) == 0 &&
          ($0[kCGWindowAlpha as String] as? Double ?? 0) > 0.05
      }), (window[kCGWindowNumber as String] as? CGWindowID) == id,
      (window[kCGWindowOwnerPID as String] as? pid_t) == app.processIdentifier,
      let bounds = window[kCGWindowBounds as String] as? NSDictionary,
      let rect = CGRect(dictionaryRepresentation: bounds),
      CGPreflightPostEventAccess(),
      let source = CGEventSource(stateID: .combinedSessionState)
else { fail("The exact Terminal QA window or Quartz event access is unavailable") }

switch args[2] {
case "line", "pixel":
    guard args.count == 4, let delta = Int32(args[3]),
          let event = CGEvent(scrollWheelEvent2Source: source,
              units: args[2] == "line" ? .line : .pixel,
              wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0)
    else { fail("Could not create the wheel event") }
    event.location = CGPoint(x: rect.midX, y: rect.midY)
    let lines = event.getIntegerValueField(.scrollWheelEventDeltaAxis1)
    let fixed = event.getIntegerValueField(.scrollWheelEventFixedPtDeltaAxis1)
    let points = event.getIntegerValueField(.scrollWheelEventPointDeltaAxis1)
    print("\(args[2]) \(delta) window=\(id) lines=\(lines) fixed=\(fixed) points=\(points)")
    event.post(tap: .cghidEventTap)
case "x", "down", "detach":
    let keys: [String: CGKeyCode] = ["x": 7, "down": 125, "detach": 30]
    let key = keys[args[2]]!
    guard let down = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: true),
          let up = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: false)
    else { fail("Could not create the keyboard event") }
    down.flags = args[2] == "detach" ? .maskControl : []
    up.flags = down.flags
    down.postToPid(app.processIdentifier)
    usleep(28_000)
    up.postToPid(app.processIdentifier)
default:
    fail("Unknown action")
}
