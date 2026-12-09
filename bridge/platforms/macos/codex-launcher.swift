// Ordinary GUI launches share the selected App's native executor. Other App
// installations/profiles and a removed gateway keep their own bundled CLI.
import Darwin
import Foundation

@_silgen_name("proc_pidpath")
func processPath(_ pid: Int32, _ buffer: UnsafeMutableRawPointer, _ size: UInt32) -> Int32

func canonical(_ path: String) -> String {
    URL(fileURLWithPath: path).standardizedFileURL.resolvingSymlinksInPath().path
}
func image(_ pid: Int32) -> String? {
    var buffer = [CChar](repeating: 0, count: 4096)
    guard processPath(pid, &buffer, UInt32(buffer.count)) > 0 else { return nil }
    return canonical(String(cString: buffer))
}
func bundle(_ path: String) -> String? {
    var result: String?
    var current = URL(fileURLWithPath: path)
    while current.path != "/" {
        if current.pathExtension == "app" { result = current.path }
        current.deleteLastPathComponent()
    }
    return result
}
func privateFile(_ path: String, directory: Bool = false) -> Bool {
    var info = stat()
    guard lstat(path, &info) == 0, info.st_uid == getuid(), info.st_mode & 0o077 == 0 else { return false }
    return info.st_mode & S_IFMT == (directory ? S_IFDIR : S_IFREG)
}
func privateRecord(_ path: String) -> [String: Any]? {
    guard privateFile(path), let bytes = try? Data(contentsOf: URL(fileURLWithPath: path)),
          bytes.count <= 65536 else { return nil }
    return (try? JSONSerialization.jsonObject(with: bytes)) as? [String: Any]
}
func execute(_ command: [String], _ arguments: [String]) -> Never {
    let values = (command + arguments).map { strdup($0) } + [nil]
    values.withUnsafeBufferPointer { _ = execv(command[0], $0.baseAddress!) }
    for value in values { free(value) }
    fputs("Codex launcher executable is unavailable\n", stderr)
    exit(127)
}

if CommandLine.arguments.dropFirst() == ["--self-check"] {
    print("Codex ordinary launch dispatcher ready")
    exit(0)
}
let own = URL(fileURLWithPath: canonical(CommandLine.arguments[0]))
let root = own.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().path
let recordPath = root + "/ordinary-launch.json"
var configuration: [String: Any]?
if privateFile(root, directory: true) {
    configuration = privateRecord(recordPath)
}
if CommandLine.arguments.dropFirst() == ["--register-environment"] {
    // launchd runs this without the gateway, at login and on its short interval.
    // Serialize with release/update, then re-read: an old job cannot reinstall
    // a superseded generation or undo a completed opt-out.
    guard privateFile(root, directory: true) else { exit(0) }
    let lock = open(root + "/ordinary-launch.lock", O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard lock >= 0 else { exit(1) }
    var lockInfo = stat()
    guard fstat(lock, &lockInfo) == 0, lockInfo.st_uid == getuid(),
          lockInfo.st_mode & S_IFMT == S_IFREG, lockInfo.st_mode & 0o077 == 0 else { exit(1) }
    guard flock(lock, LOCK_EX | LOCK_NB) == 0 else { exit(0) }
    configuration = privateRecord(recordPath)
    let takeoverPath = root + "/takeover.json"
    var takeoverInfo = stat()
    if lstat(takeoverPath, &takeoverInfo) == 0 {
        guard let takeover = privateRecord(takeoverPath), takeover["version"] as? Int == 1,
              takeover["home"] as? String == configuration?["home"] as? String,
              takeover["enabled"] as? Bool == true else { exit(0) }
    }
    guard let record = configuration, record["version"] as? Int == 1,
          record["enabled"] as? Bool != false,
          record["launcher"] == nil || record["launcher"] as? String == own.path,
          let command = record["command"] as? [String], !command.isEmpty,
          access(command[0], X_OK) == 0 else { exit(0) }
    let read = Process(), output = Pipe()
    read.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    read.arguments = ["getenv", "CODEX_CLI_PATH"]; read.standardOutput = output
    do { try read.run() } catch { exit(1) }
    let data = output.fileHandleForReading.readDataToEndOfFile(); read.waitUntilExit()
    guard read.terminationStatus == 0 || read.terminationStatus == 3 else { exit(1) }
    let previous = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .newlines) ?? ""
    if previous == own.path { exit(0) }
    if !previous.isEmpty {
        let old = URL(fileURLWithPath: previous)
        guard old.lastPathComponent == "codex-launcher",
              old.deletingLastPathComponent().deletingLastPathComponent().path == root + "/gui" else { exit(0) }
    }
    let write = Process()
    write.executableURL = URL(fileURLWithPath: "/bin/launchctl")
    write.arguments = ["setenv", "CODEX_CLI_PATH", own.path]
    do { try write.run(); write.waitUntilExit() } catch { exit(1) }
    exit(write.terminationStatus)
}
let arguments = Array(CommandLine.arguments.dropFirst())
let parentPID = getppid()
let parent = image(parentPID)
let parentBundle = parent.flatMap { bundle($0) }
var candidates = parentBundle.map { directory in
    ["Contents/Resources/codex-cli/bin/codex", "Contents/Resources/codex"].map { directory + "/" + $0 }
} ?? []
// Built-in tools may inherit/persist this entry without an App parent. They
// use the private record's native CLI and never enter Desktop sharing.
if let cli = configuration?["cli"] as? String { candidates.append(cli) }
guard let original = candidates.first(where: {
    access($0, X_OK) == 0 && canonical($0) != canonical(CommandLine.arguments[0])
}) else {
    fputs("Codex bundled executable is unavailable\n", stderr)
    exit(127)
}
if let record = configuration,
   record["version"] as? Int == 1,
   record["enabled"] as? Bool != false,
   let parent = parent, let parentBundle = parentBundle,
   let application = record["application"] as? String,
   let home = record["home"] as? String,
   let cli = record["cli"] as? String,
   let command = record["command"] as? [String], !command.isEmpty,
   let selectedBundle = bundle(application),
   selectedBundle == parentBundle, canonical(cli) == canonical(original),
   parent == canonical(application) || parent.hasPrefix(selectedBundle + "/Contents/Frameworks/"),
   access(command[0], X_OK) == 0 {
    let environment = ProcessInfo.processInfo.environment
    let userHome = environment["HOME"] ?? NSHomeDirectory()
    let currentHome = environment["CODEX_HOME"] ?? userHome + "/.codex"
    let sqliteHome = environment["CODEX_SQLITE_HOME"] ?? currentHome
    if canonical(currentHome) == canonical(home), canonical(sqliteHome) == canonical(home),
       image(parentPID) == parent, getppid() == parentPID {
        // A normal default-home App need not explicitly export CODEX_HOME.
        // Set it only after the selected App/profile is proven. Python then
        // verifies the complete App/host/process generation before sharing.
        if environment["CODEX_HOME"] == nil { setenv("CODEX_HOME", home, 1) }
        execute(command, arguments)
    }
}
setenv("CODEX_CLI_PATH", original, 1)
unsetenv("CMB_CODEX_DESKTOP_CONFIGURATION")
execute([original], arguments)
