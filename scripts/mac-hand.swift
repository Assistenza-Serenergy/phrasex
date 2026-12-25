// The hands of mac-try.sh: the real mouse on what an app shows, and the keyboard.
//   hand <process id> click|right "text"           "icon" is the app's one in the menu bar
//   hand <process id> drag "text" "another text"
//   hand 0 layout com.apple.keylayout.US
//   hand 0 keys s11 17 13                          key codes, as a real keyboard sends them; s = with Shift held
import AppKit
import Carbon

let arguments = CommandLine.arguments
let app = AXUIElementCreateApplication(Int32(arguments[1]) ?? 0)

func get(_ element: AXUIElement, _ name: String) -> AnyObject? {
  var value: AnyObject?
  AXUIElementCopyAttributeValue(element, name as CFString, &value)
  return value
}

func list(_ element: AXUIElement, _ name: String) -> [AXUIElement] {
  return get(element, name) as? [AXUIElement] ?? []
}

func find(_ text: String, in elements: [AXUIElement], whole: Bool = true) -> AXUIElement? {
  for element in elements {
    for name in ["AXTitle", "AXDescription", "AXValue"] {
      if let has = get(element, name) as? String, whole ? has == text : has.hasPrefix(text) { return element }
    }
    if let found = find(text, in: list(element, "AXChildren"), whole: whole) { return found }
  }
  return nil
}

/// The middle of what has that text on it; waits for it, up to 10 seconds.
func center(_ text: String) -> CGPoint {
  for _ in 0..<20 {
    var found: AXUIElement?
    if text != "icon" {
      let windows = list(app, "AXWindows")
      // on a small screen the buttons show only their icon, and have the longer text of their tooltip
      found = find(text, in: windows) ?? find(text, in: windows, whole: false)
    } else if let bar = get(app, "AXExtrasMenuBar") {
      found = list(bar as! AXUIElement, "AXChildren").first
    }
    if let element = found, let at = get(element, "AXPosition"), let size = get(element, "AXSize") {
      var corner = CGPoint.zero
      var area = CGSize.zero
      AXValueGetValue(at as! AXValue, .cgPoint, &corner)
      AXValueGetValue(size as! AXValue, .cgSize, &area)
      return CGPoint(x: corner.x + area.width / 2, y: corner.y + area.height / 2)
    }
    usleep(500_000)
  }
  print("        not on the screen: \(text)")
  exit(1)
}

func mouse(_ type: CGEventType, _ at: CGPoint, _ button: CGMouseButton = .left) {
  CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: button)?.post(tap: .cghidEventTap)
  usleep(50_000)
}

switch arguments[2] {
case "layout":
  let wanted = ["TISPropertyInputSourceID": arguments[3]] as CFDictionary
  let layouts = TISCreateInputSourceList(wanted, true).takeRetainedValue() as! [TISInputSource]
  TISEnableInputSource(layouts[0])
  TISSelectInputSource(layouts[0])
case "keys":
  let source = CGEventSource(stateID: .hidSystemState)
  func key(_ code: UInt16, down: Bool) {
    CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)?.post(tap: .cghidEventTap)
    usleep(20_000)
  }
  for name in arguments[3...] {
    let shift = name.hasPrefix("s")
    let code = UInt16(name.replacingOccurrences(of: "s", with: "")) ?? 0
    if shift { key(56, down: true) }
    key(code, down: true)
    key(code, down: false)
    if shift { key(56, down: false) }
  }
case "drag":
  let from = center(arguments[3])
  let to = center(arguments[4])
  mouse(.mouseMoved, from)
  mouse(.leftMouseDown, from)
  usleep(300_000)
  for step in 1...20 {
    let part = CGFloat(step) / 20
    mouse(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * part, y: from.y + (to.y - from.y) * part))
  }
  usleep(500_000)
  mouse(.leftMouseUp, to)
case "right":
  let at = center(arguments[3])
  mouse(.mouseMoved, at)
  mouse(.rightMouseDown, at, .right)
  mouse(.rightMouseUp, at, .right)
default:
  let at = center(arguments[3])
  mouse(.mouseMoved, at)
  mouse(.leftMouseDown, at)
  mouse(.leftMouseUp, at)
}
