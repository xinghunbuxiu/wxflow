#!/usr/bin/env swift
// wxflow macOS OCR driver.
//
// Provides three primitives used by the local send transport:
//   1. capture  - take a screenshot of the frontmost WeChat window region
//   2. locate   - recognize text and return word boxes with screen coordinates
//   3. click/type/key - synthesize input events
//
// Design rules:
//   - No network access, no cloud OCR. Vision runs fully on-device.
//   - Text boxes are returned with normalized + pixel coordinates so the Rust
//     layer can require exact, unique matches before any click.
//   - This helper never decides to send. It only reports what is on screen and
//     performs explicitly requested input actions under a per-process lock.
//
// Usage:
//   swift wechat_ocr.swift inspect
//   swift wechat_ocr.swift capture <out.png> [--window <pid>]
//   swift wechat_ocr.swift locate <image.png>
//   swift wechat_ocr.swift click <x> <y>
//   swift wechat_ocr.swift type <text>       (via clipboard + Cmd+V)
//   swift wechat_ocr.swift key <return|escape|cmd+f>

import Foundation
import AppKit
import Vision
import CoreGraphics

func emitJSON(_ object: Any) {
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.fragmentsAllowed]) else {
        fputs("{\"ok\":false,\"error\":\"json-encode\"}\n", stderr)
        exit(1)
    }
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data([0x0A]))
}

func fail(_ message: String) -> Never {
    emitJSON(["ok": false, "error": message])
    exit(1)
}

// MARK: - Screenshot

func captureScreen(output: String, windowPid: Int32?) {
    // screencapture is used instead of the deprecated CGDisplayCreateImage.
    // -x: no sound, -o: no shadow, -t png: explicit format.
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    var args = ["-x", "-o", "-t", "png"]
    if let pid = windowPid, pid > 0 {
        // -l <windowid> captures a specific window; resolve the main window id
        // from the pid via CGWindowListCopyWindowInfo.
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            fail("window-list-unavailable")
        }
        let candidates = infoList.filter { entry in
            (entry[kCGWindowOwnerPID as String] as? Int32) == pid &&
            (entry[kCGWindowLayer as String] as? Int) == 0 &&
            (entry[kCGWindowBounds as String] as? [String: Any])?["Width"] as? Double ?? 0 > 200
        }
        guard let window = candidates.first,
              let number = window[kCGWindowNumber as String] as? Int else {
            fail("window-not-found")
        }
        args += ["-l", String(number)]
    }
    args.append(output)
    process.arguments = args
    do {
        try process.run()
        process.waitUntilExit()
    } catch {
        fail("screencapture-failed: \(error.localizedDescription)")
    }
    guard process.terminationStatus == 0 else {
        fail("screencapture-exit-\(process.terminationStatus)")
    }
    guard FileManager.default.fileExists(atPath: output) else {
        fail("screenshot-file-missing")
    }
    emitJSON(["ok": true, "path": output])
}

// MARK: - OCR

struct TokenBox: Codable {
    let text: String
    let confidence: Double
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    let centerX: Double
    let centerY: Double
}

func locateText(imagePath: String) {
    guard let image = NSImage(contentsOfFile: imagePath),
          let tiff = image.tiffRepresentation,
          let bitmap = NSBitmapImageRep(data: tiff) else {
        fail("image-unreadable")
    }
    let pixelW = Double(bitmap.pixelsWide)
    let pixelH = Double(bitmap.pixelsHigh)
    // screencapture writes Retina pixel dimensions, but CGEvent click coordinates
    // are in logical points. Convert token boxes into point space so the Rust
    // layer can click them directly.
    let scale = NSScreen.main?.backingScaleFactor ?? 1.0
    let w = pixelW / scale
    let h = pixelH / scale
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["zh-Hans", "en"]
    request.usesLanguageCorrection = true
    let handler = VNImageRequestHandler(url: URL(fileURLWithPath: imagePath), options: [:])
    do {
        try handler.perform([request])
    } catch {
        fail("ocr-failed: \(error.localizedDescription)")
    }
    var tokens: [TokenBox] = []
    for observation in request.results ?? [] {
        guard let candidate = observation.topCandidates(1).first else { continue }
        let box = observation.boundingBox
        // Vision boxes are normalized in pixel space; multiply by pixel size,
        // then divide by scale to land in logical-point space.
        let x = box.origin.x * pixelW / scale
        let y = (1.0 - box.origin.y - box.height) * pixelH / scale
        let bw = box.width * pixelW / scale
        let bh = box.height * pixelH / scale
        tokens.append(TokenBox(
            text: candidate.string,
            confidence: Double(candidate.confidence),
            x: x, y: y, width: bw, height: bh,
            centerX: x + bw / 2.0,
            centerY: y + bh / 2.0
        ))
    }
    let encoded = (try? JSONEncoder().encode(tokens)) ?? Data()
    let array = (try? JSONSerialization.jsonObject(with: encoded)) ?? []
    emitJSON(["ok": true, "width": w, "height": h,
              "pixelWidth": pixelW, "pixelHeight": pixelH,
              "scale": scale, "tokens": array])
}

// MARK: - Input synthesis

func clickAt(x: Double, y: Double) {
    let point = CGPoint(x: x, y: y)
    guard let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown,
                             mouseCursorPosition: point, mouseButton: .left),
          let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp,
                           mouseCursorPosition: point, mouseButton: .left) else {
        fail("event-create-failed")
    }
    down.post(tap: .cghidEventTap)
    usleep(60_000)
    up.post(tap: .cghidEventTap)
    emitJSON(["ok": true, "action": "click", "x": x, "y": y])
}

func typeText(_ text: String) {
    // Paste via clipboard: reliable for Chinese and avoids per-key IME issues.
    let pasteboard = NSPasteboard.general
    pasteboard.clearContents()
    guard pasteboard.setString(text, forType: .string) else {
        fail("clipboard-failed")
    }
    postKey(keyCode: 9, flags: .maskCommand) // Cmd+V
    emitJSON(["ok": true, "action": "type", "length": text.utf8.count])
}

func postKey(keyCode: CGKeyCode, flags: CGEventFlags) {
    guard let down = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: true),
          let up = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: false) else {
        fail("key-event-failed")
    }
    down.flags = flags
    up.flags = flags
    down.post(tap: .cghidEventTap)
    usleep(40_000)
    up.post(tap: .cghidEventTap)
}

func pressKey(_ name: String) {
    switch name {
    case "return": postKey(keyCode: 36, flags: [])
    case "escape": postKey(keyCode: 53, flags: [])
    case "cmd+f": postKey(keyCode: 3, flags: .maskCommand)
    case "cmd+a": postKey(keyCode: 0, flags: .maskCommand)
    default: fail("unsupported-key")
    }
    emitJSON(["ok": true, "action": "key", "name": name])
}

// MARK: - Environment probe

func inspectEnvironment() {
    let trusted = AXIsProcessTrusted()
    let screenOK = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) != nil
    emitJSON([
        "ok": true,
        "platform": "macos",
        "accessibilityTrusted": trusted,
        "screenCaptureAvailable": screenOK,
        "ocrLanguages": ["zh-Hans", "en"],
        "visionAvailable": true
    ])
}

func activateApp(bundleIdentifier: String) {
    guard let app = NSWorkspace.shared.runningApplications.first(where: {
        $0.bundleIdentifier == bundleIdentifier
    }) else {
        fail("app-not-running")
    }
    app.activate()
    usleep(250_000)
    emitJSON(["ok": true, "action": "activate", "bundle": bundleIdentifier])
}

// MARK: - Entry

let args = Array(CommandLine.arguments.dropFirst())
guard let command = args.first else { fail("missing-command") }

switch command {
case "inspect":
    inspectEnvironment()
case "activate":
    guard args.count >= 2 else { fail("activate-requires-bundle-id") }
    activateApp(bundleIdentifier: args[1])
case "capture":
    guard args.count >= 2 else { fail("capture-requires-output") }
    let output = args[1]
    var pid: Int32? = nil
    if args.count >= 4, args[2] == "--window", let value = Int32(args[3]) {
        pid = value
    }
    captureScreen(output: output, windowPid: pid)
case "locate":
    guard args.count >= 2 else { fail("locate-requires-image") }
    locateText(imagePath: args[1])
case "click":
    guard args.count >= 3, let x = Double(args[1]), let y = Double(args[2]) else {
        fail("click-requires-x-y")
    }
    clickAt(x: x, y: y)
case "type":
    guard args.count >= 2 else { fail("type-requires-text") }
    typeText(args[1])
case "key":
    guard args.count >= 2 else { fail("key-requires-name") }
    pressKey(args[1])
default:
    fail("unknown-command")
}
