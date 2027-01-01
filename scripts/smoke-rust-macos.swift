import AppKit
import ApplicationServices
import Carbon.HIToolbox
import CoreGraphics
import Darwin
import Foundation

struct SmokeFailure: Error, CustomStringConvertible {
    let description: String
}

func check(_ condition: @autoclosure () -> Bool, _ message: String) throws {
    if !condition() { throw SmokeFailure(description: message) }
}

func tick() {
    _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.05))
}

func waitForExit(_ child: Process, seconds: TimeInterval) -> Bool {
    let deadline = Date().addingTimeInterval(seconds)
    while child.isRunning && Date() < deadline { tick() }
    return !child.isRunning
}

// Cleanup is limited to the Process this fixture created. It never proves success.
func cleanup(_ child: Process) {
    if child.isRunning {
        child.terminate()
        if !waitForExit(child, seconds: 3) {
            kill(child.processIdentifier, SIGKILL)
            _ = waitForExit(child, seconds: 3)
        }
    }
}

func privateDirectory(_ url: URL) throws {
    try FileManager.default.createDirectory(
        at: url, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]
    )
}

func visibleWindow(_ pid: pid_t) -> [String: Any]? {
    guard let windows = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
    ) as? [[String: Any]] else { return nil }
    return windows.first { window in
        guard (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid,
              (window[kCGWindowLayer as String] as? NSNumber)?.intValue == 0,
              let bounds = window[kCGWindowBounds as String] as? [String: NSNumber]
        else { return false }
        return (bounds["Width"]?.doubleValue ?? 0) >= 200
            && (bounds["Height"]?.doubleValue ?? 0) >= 100
    }
}

func element(_ owner: AXUIElement, _ name: String) -> AXUIElement? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(owner, name as CFString, &value) == .success,
          let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return (value as! AXUIElement)
}

enum ExitAction: String {
    case normalQuit, closeButton, commandW

    func perform(_ running: NSRunningApplication) throws {
        let pid = running.processIdentifier
        switch self {
        case .normalQuit:
            try check(running.terminate(), "Native normal-quit request was not accepted")
        case .closeButton:
            let application = AXUIElementCreateApplication(pid)
            let deadline = Date().addingTimeInterval(5)
            while !running.isTerminated && Date() < deadline {
                if let window = element(application, kAXMainWindowAttribute),
                   let button = element(window, kAXCloseButtonAttribute) {
                    var owner: pid_t = 0
                    try check(AXUIElementGetPid(button, &owner) == .success && owner == pid,
                              "Unexpected owner of the window close button")
                    try check(AXUIElementPerformAction(button, kAXPressAction as CFString) == .success,
                              "Main window close button did not accept a press")
                    return
                }
                tick()
            }
            throw SmokeFailure(description: "Main window close button unavailable")
        case .commandW:
            let application = AXUIElementCreateApplication(pid)
            if !running.isActive {
                try check(AXUIElementSetAttributeValue(application, kAXFrontmostAttribute as CFString,
                                                       kCFBooleanTrue) == .success,
                          "Cannot activate the desktop for Command-W")
            }
            let deadline = Date().addingTimeInterval(5)
            while !running.isTerminated && Date() < deadline {
                if NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
                    && element(application, kAXFocusedWindowAttribute) != nil { break }
                tick()
            }
            try check(NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
                      "Desktop is not in the foreground")
            try check(element(application, kAXFocusedWindowAttribute) != nil,
                      "Desktop has no focused window")
            let key = CGKeyCode(kVK_ANSI_W)
            guard let down = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: true),
                  let up = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: false),
                  !running.isTerminated else {
                throw SmokeFailure(description: "Cannot prepare Command-W for the desktop")
            }
            // Keep the shortcut scoped to our child even if another app takes focus.
            down.flags = .maskCommand
            up.flags = .maskCommand
            down.postToPid(pid)
            up.postToPid(pid)
        }
    }
}

func assertNoListener(_ child: Process) throws {
    try check(child.isRunning, "Desktop exited before the listener check")
    let probe = Process()
    probe.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
    probe.arguments = ["-nP", "-a", "-p", String(child.processIdentifier),
                       "-iTCP", "-sTCP:LISTEN", "-F", "n"]
    let output = Pipe()
    let errors = Pipe()
    probe.standardOutput = output
    probe.standardError = errors
    try probe.run()
    defer { cleanup(probe) }
    try check(waitForExit(probe, seconds: 5), "Listener inspection timed out")
    let stdout = output.fileHandleForReading.readDataToEndOfFile()
    let stderr = errors.fileHandleForReading.readDataToEndOfFile()
    try check(probe.terminationReason == .exit && probe.terminationStatus == 1
              && stdout.isEmpty && stderr.isEmpty,
              "Desktop opened a TCP listener, or listener inspection failed")
    try check(child.isRunning, "Desktop exited during the listener check")
}

func run() throws {
    try check(CommandLine.arguments.count == 3, "Expected app and private fixture paths")
    let files = FileManager.default
    let app = URL(fileURLWithPath: CommandLine.arguments[1]).resolvingSymlinksInPath()
    let fixture = URL(fileURLWithPath: CommandLine.arguments[2]).resolvingSymlinksInPath()
    let home = fixture.appendingPathComponent("home", isDirectory: true)
    try check(NSHomeDirectory() == home.path
              && files.homeDirectoryForCurrentUser.path == home.path,
              "Foundation home is not isolated; refusing to launch the desktop")
    for directory: FileManager.SearchPathDirectory in [.applicationSupportDirectory, .cachesDirectory] {
        guard let path = files.urls(for: directory, in: .userDomainMask).first?.path else {
            throw SmokeFailure(description: "Foundation data directory is unavailable")
        }
        try check(path.hasPrefix(home.path + "/"), "Foundation data directory is not isolated")
    }
    let console = try files.attributesOfItem(atPath: "/dev/console")
    try check((console[.ownerAccountID] as? NSNumber)?.uint32Value == geteuid(),
              "Run as the user of an active macOS desktop session")
    let info = try PropertyListSerialization.propertyList(
        from: Data(contentsOf: app.appendingPathComponent("Contents/Info.plist")),
        format: nil
    ) as? [String: Any]
    guard let identifier = info?["CFBundleIdentifier"] as? String,
          identifier == "io.github.try2love.codexmobilebridge",
          let executable = info?["CFBundleExecutable"] as? String,
          executable == "Codex Mobile Bridge",
          let version = info?["CFBundleShortVersionString"] as? String
    else { throw SmokeFailure(description: "Expected the Rust desktop candidate app") }
    let image = app.appendingPathComponent("Contents/MacOS/" + executable)
    let environment = [
        "HOME": home.path, "CFFIXED_USER_HOME": home.path, "PATH": "",
        "CODEX_HOME": home.appendingPathComponent(".codex").path,
        "TMPDIR": fixture.appendingPathComponent("tmp").path, "LANG": "en_US.UTF-8"
    ]
    let identity = Process()
    identity.executableURL = image
    identity.arguments = ["--version"]
    identity.environment = environment
    let identityOutput = Pipe()
    identity.standardOutput = identityOutput
    identity.standardError = FileHandle.nullDevice
    try identity.run()
    defer { cleanup(identity) }
    try check(waitForExit(identity, seconds: 10), "Candidate identity query timed out")
    let identityText = String(decoding: identityOutput.fileHandleForReading.readDataToEndOfFile(),
                              as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    try check(identity.terminationReason == .exit && identity.terminationStatus == 0
              && identityText == identifier + " " + version,
              "Expected the embedded Rust product identity")
    let codex = home.appendingPathComponent(".codex", isDirectory: true)
    let profile = home.appendingPathComponent(
        "Library/Application Support/org.codexmobilebridge.rust.preview/rust-gateway",
        isDirectory: true
    )
    try privateDirectory(codex)
    try privateDirectory(profile)
    try Data().write(to: profile.appendingPathComponent(".rust-gateway-v1"))
    let settings: [String: Any] = [
        "port": 58743, "lan": false, "lanInterfaces": NSNull(),
        "codexHome": codex.path, "autoStart": true, "language": "en",
        "username": "admin", "sessionHours": 12,
        "salt": String(repeating: "0", count: 32),
        "hash": String(repeating: "0", count: 64)
    ]
    let settingsPath = profile.appendingPathComponent("profile.json")
    try JSONSerialization.data(withJSONObject: settings).write(to: settingsPath)
    try files.setAttributes([.posixPermissions: 0o600], ofItemAtPath: settingsPath.path)
    let gatewayLog = profile.appendingPathComponent("gateway.log").path
    var attempts = [[String: Any]]()
    let trusted = AXIsProcessTrusted()
    var actions: [ExitAction] = [.normalQuit, .normalQuit]
    if trusted {
        actions.append(.closeButton)
        if CGPreflightPostEventAccess() { actions.append(.commandW) }
    }
    for (index, action) in actions.enumerated() {
        let attempt = index + 1
        let child = Process()
        child.executableURL = image
        child.environment = environment
        let log = fixture.appendingPathComponent("desktop-\(attempt).log")
        try Data().write(to: log)
        let logHandle = try FileHandle(forWritingTo: log)
        defer { try? logHandle.close() }
        child.standardOutput = logHandle
        child.standardError = logHandle
        try child.run()
        defer { cleanup(child) }
        let deadline = Date().addingTimeInterval(30)
        var window: [String: Any]?
        var running: NSRunningApplication?
        while child.isRunning && Date() < deadline {
            running = NSRunningApplication(processIdentifier: child.processIdentifier)
            window = visibleWindow(child.processIdentifier)
            if window != nil && running?.isFinishedLaunching == true { break }
            tick()
        }
        try check(child.isRunning && window != nil && running?.isFinishedLaunching == true,
                  "Desktop did not create an on-screen primary window")
        guard let running else { throw SmokeFailure(description: "Desktop registration missing") }
        try check(running.executableURL?.resolvingSymlinksInPath() == image
                  && running.bundleURL?.resolvingSymlinksInPath() == app
                  && running.bundleIdentifier == identifier, "Desktop process identity changed")
        try assertNoListener(child)
        try check(!files.fileExists(atPath: gatewayLog), "Desktop created a Gateway log")
        let quitStarted = Date()
        try action.perform(running)
        try check(waitForExit(child, seconds: 15), "Desktop did not exit after \(action.rawValue)")
        try check(child.terminationReason == .exit && child.terminationStatus == 0,
                  "Desktop did not exit cleanly")
        try check(!files.fileExists(atPath: gatewayLog), "Desktop created a Gateway log")
        attempts.append([
            "attempt": attempt, "pid": child.processIdentifier, "action": action.rawValue,
            "windowId": window?[kCGWindowNumber as String] ?? NSNull(),
            "normalQuitExitCode": child.terminationStatus,
            "quitSeconds": Date().timeIntervalSince(quitStarted), "tcpListeners": 0
        ])
    }
    let report: [String: Any] = [
        "platform": "macos", "productIdentifier": identifier,
        "productVersion": version, "accessibilityTrusted": trusted,
        "foundationHomeIsolated": true, "gatewayAutoStartSeeded": true,
        "gatewayLogCreated": false, "attempts": attempts,
        "closeButtonExercised": actions.contains(.closeButton),
        "keyboardShortcutExercised": actions.contains(.commandW)
    ]
    let data = try JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys])
    print(String(decoding: data, as: UTF8.self))
}

do { try run() } catch {
    fputs("macOS desktop smoke failed: \(error)\n", stderr)
    exit(1)
}
