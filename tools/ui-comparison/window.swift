// Only select a window owned by the exact process launched by the harness.
// Never fall back to capturing the screen or the current frontmost window.
import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let pid = Int(CommandLine.arguments[1]),
      let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                             kCGNullWindowID) as? [[String: Any]] else { exit(1) }
for window in info {
    guard window[kCGWindowOwnerPID as String] as? Int == pid,
          window[kCGWindowLayer as String] as? Int == 0,
          let bounds = window[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double, width >= 500,
          let height = bounds["Height"] as? Double, height >= 500,
          let id = window[kCGWindowNumber as String] as? Int else { continue }
    print(id)
    exit(0)
}
exit(2)
