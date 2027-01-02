import UIKit
import BackgroundTasks
import AVFoundation
import UniformTypeIdentifiers

// File URLs, sample audio, and the permission to open a document stay in UIKit.
@MainActor
final class VoiceLibrary: NSObject, UIDocumentPickerDelegate {
    private var pending: (id: String, command: [String: String])?
    private var picker: UIDocumentPickerViewController?
    private var exporting: URL?
    private var waiting = false
    private var deliver: (() -> Void)?
    typealias Present = (UIViewController) -> Bool
    private let present: Present
    private let current: () -> Bool
    private let emit: (String, String, String) -> Void

    init(present: @escaping Present, current: @escaping () -> Bool, emit: @escaping (String, String, String) -> Void) {
        self.present = present
        self.current = current
        self.emit = emit
    }

    func cancel(_ id: String? = nil) {
        if let id, id != pending?.id { return }
        if let token = pending?.command["token"] { Self.discard(token) }
        pending = nil
        waiting = false
        deliver = nil
        cleanExport()
        picker?.delegate = nil
        picker = nil
    }

    private func cleanExport() {
        if let exporting { try? FileManager.default.removeItem(at: exporting.deletingLastPathComponent()) }
        exporting = nil
    }

    private static func discard(_ token: String) {
        Task.detached(priority: .utility) {
            _ = OfflineVoice.library(["op":"discard","token":token])
        }
    }

    func step(_ id: String, _ payload: String) -> Bool {
        guard waiting, pending?.id == id, let token = pending?.command["token"], current() else { return false }
        waiting = false
        execute(id, nil, ["op":"step","token":token,"payload":payload])
        return true
    }

    func resume() {
        guard current(), let task = deliver else { return }
        deliver = nil
        task()
    }

    // UIKit may call the action or picker delegate before its dismissal animation
    // starts. Don't try to present a second controller behind the first one.
    private func afterDismissal(_ controller: UIViewController?, _ id: String, _ action: @escaping () -> Void) {
        DispatchQueue.main.async { [weak self, weak controller] in
            guard let self, self.pending?.id == id else { return }
            let done = { [weak self] in
                guard let self, self.pending?.id == id else { return }
                self.deliver = action
                self.resume()
            }
            guard let controller, controller.presentingViewController != nil else { done(); return }
            if controller.isBeingDismissed, let coordinator = controller.transitionCoordinator,
               coordinator.animate(alongsideTransition: nil, completion: { _ in
                   DispatchQueue.main.async(execute: done)
               }) { return }
            controller.dismiss(animated: true, completion: done)
        }
    }

    private func finish(_ id: String, _ value: String) {
        guard pending?.id == id else { return }
        deliver = { [weak self] in
            guard let self, self.pending?.id == id else { return }
            let object = try? JSONSerialization.jsonObject(with: Data(value.utf8)) as? [String:Any]
            let state = object?["state"] as? String ?? ""
            self.waiting = self.pending?.command["token"] != nil && ["details","transfer"].contains(state)
            if !self.waiting { self.pending = nil }
            self.emit(id, self.waiting ? "next" : "result", value)
        }
        resume()
    }

    func command(_ value: String, tapped: Bool) -> Bool {
        guard current(), value.utf8.count <= 525000 else { return false }
        if value.hasPrefix("pack:") {
            let parts = value.split(separator: ":", maxSplits: 2)
            return parts.count == 3 && step(String(parts[1]),String(parts[2]))
        }
        guard value.utf8.count <= 4096,
              let args = try? JSONSerialization.jsonObject(with: Data(value.utf8)) as? [String: Any],
              let id = args["id"] as? String, id.range(of: "^[a-f0-9]{32}$", options: .regularExpression) != nil,
              let op = args["op"] as? String else { return false }
        if op == "cancel" { cancel(id); return true }
        return (op == "library" || tapped) && start(op, id, args)
    }

    private func start(_ op: String, _ id: String, _ args: [String: Any]) -> Bool {
        if op == "library" {
            Task { [weak self] in
                let system = args["system"] as? Bool == true
                let value = await Task.detached(priority: .utility) { OfflineVoice.library(["op": "library"], system: system) }.value
                self?.emit(id, "result", value)
            }
            return true
        }
        guard pending == nil else { return false }
        var command = ["op": op]
        let question: String
        switch op {
        case "erase", "export":
            command["item"] = args["item"] as? String
            question = op == "erase" ? "从本机删除这个音色或基础包？" : "将音色导出为 ZIP 文件？"
        case "acquire":
            command["op"] = "begin"
            command["base"] = args["base"] as? String
            command["background"] = args["background"] as? String
            question = "将音色下载到本机？优先通过网关获取，必要时手机会直接下载基础包。"
        case "import":
            command["op"] = "inspect"
            question = "选择语音包或有权使用的音色文件。文件只在本机处理。"
        default: return false
        }
        if op != "erase" { command["token"] = UUID().uuidString.lowercased().replacingOccurrences(of: "-", with: "") }
        pending = (id,command)
        // A WKWebView prompt must finish before another controller can be presented.
        DispatchQueue.main.async { [weak self] in
            guard let self, self.pending?.id == id else { return }
            guard self.current() else { self.finish(id, #"{"state":"cancelled"}"#); return }
            let alert = UIAlertController(title: nil, message: MobileStrings.text(question), preferredStyle: .alert)
            let after: (Bool) -> Void = { [weak self, weak alert] allowed in
                let proceed = {
                    guard let self, self.pending?.id == id else { return }
                    guard allowed, self.current() else { self.finish(id, #"{"state":"cancelled"}"#); return }
                    if op == "import" {
                        let pick = UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: false)
                        pick.allowsMultipleSelection = true
                        pick.delegate = self
                        self.picker = pick
                        if !self.present(pick) { self.finish(id, #"{"state":"error"}"#) }
                    } else { self.execute(id, nil) }
                }
                self?.afterDismissal(alert, id, proceed)
            }
            alert.addAction(UIAlertAction(title: MobileStrings.text("取消"), style: .cancel) { _ in after(false) })
            alert.addAction(UIAlertAction(title: MobileStrings.text("确定"),
                style: op == "erase" ? .destructive : .default) { _ in after(true) })
            if !self.present(alert) { self.finish(id, #"{"state":"error"}"#) }
        }
        return true
    }

    private func execute(_ id: String, _ urls: [URL]?, _ reply: [String:String]? = nil) {
        guard let job = pending, job.id == id else { return }
        let download = job.command["background"] != nil && reply == nil ? VoiceDownload() : nil
        Task { [weak self] in
            let value = await Task.detached(priority: .utility) {
                OfflineVoice.library(reply ?? job.command, files: urls ?? [])
            }.value
            download?.end(success: value.contains(#""state":"available""#))
            guard let self, self.pending?.id == id, self.pending?.command["token"] == job.command["token"] else {
                if let token = job.command["token"] { Self.discard(token) }
                return
            }
            if job.command["op"] == "export", let token = job.command["token"],
               let home = try? OfflineVoice.home(create: false) {
                self.saveExport(id, home.appendingPathComponent("outbox-" + token))
            } else { self.finish(id, value) }
        }
    }

    private func saveExport(_ id: String, _ output: URL) {
        let fm = FileManager.default
        let directory = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let url = directory.appendingPathComponent("voice.zip")
        do {
            try fm.createDirectory(at: directory, withIntermediateDirectories: false)
            exporting = url
            try fm.moveItem(at: output, to: url)
            let pick = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
            pick.delegate = self
            picker = pick
            if current(), present(pick) { return }
        } catch { try? fm.removeItem(at: output) }
        cleanExport()
        finish(id, #"{"state":"error"}"#)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        picked(controller, nil)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        picked(controller, urls)
    }

    private func picked(_ controller: UIDocumentPickerViewController, _ urls: [URL]?) {
        guard controller === picker, let id = pending?.id else { return }
        let done = { [weak self] in
            guard let self, self.pending?.id == id else { return }
            self.picker = nil
            if self.exporting != nil {
                self.cleanExport()
                self.finish(id, urls?.count == 1 ? #"{"state":"exported"}"# : #"{"state":"cancelled"}"#)
            } else if let urls, !urls.isEmpty, self.current() { self.execute(id, urls) }
            else { self.finish(id, #"{"state":"cancelled"}"#) }
        }
        afterDismissal(controller, id, done)
    }
}

// Continue an already confirmed download, never start a second transfer from
// a system callback. The short background grant covers older OS versions.
@MainActor
final class VoiceDownload {
    private static let identifier = (Bundle.main.bundleIdentifier ?? "CodexBridge") + ".voice.install"
    private static weak var active: VoiceDownload?
    private var background = UIBackgroundTaskIdentifier.invalid
    private var task: BGTask?
    private var reporting: Task<Void,Never>?

    static func register() {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: .main) { job in
                guard let active, let transfer = job as? BGContinuedProcessingTask else {
                    job.setTaskCompleted(success: false)
                    return
                }
                active.track(transfer)
            }
        }
        #endif
    }

    init() {
        Self.active = self
        background = UIApplication.shared.beginBackgroundTask(withName: "Voice download") { [weak self] in
            self?.releaseGrant()
        }
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            let request = BGContinuedProcessingTaskRequest(identifier: Self.identifier,
                title: MobileStrings.text("正在下载朗读音色"), subtitle: MobileStrings.text("正在准备音色包"))
            request.strategy = .fail
            try? BGTaskScheduler.shared.submit(request)
        }
        #endif
    }

    #if compiler(>=6.2)
    @available(iOS 26.0, *)
    private func track(_ transfer: BGContinuedProcessingTask) {
        task = transfer
        transfer.expirationHandler = { [weak self] in
            DispatchQueue.main.async { self?.end(success: false) }
        }
        transfer.progress.totalUnitCount = 100
        reporting = Task {
            while !Task.isCancelled {
                let raw = await Task.detached(priority: .utility) {
                    OfflineVoice.library(["op":"progress"])
                }.value
                guard !Task.isCancelled else { return }
                if let data = try? JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
                   let bytes = data["received"] as? Int64, let total = data["total"] as? Int64, total > 0 {
                    let current = min(99, bytes * 100 / total)
                    transfer.progress.completedUnitCount = max(transfer.progress.completedUnitCount,current)
                }
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
        releaseGrant()
    }
    #endif

    private func releaseGrant() {
        if background != .invalid { UIApplication.shared.endBackgroundTask(background); background = .invalid }
    }

    func end(success: Bool) {
        if Self.active === self { Self.active = nil }
        reporting?.cancel()
        task?.expirationHandler = nil
        task?.setTaskCompleted(success: success)
        task = nil
        releaseGrant()
    }
}

@_silgen_name("cmb_voice_call")
private func voiceCall(_ input: UnsafePointer<CChar>, _ directory: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
@_silgen_name("cmb_cloud_free")
private func voiceFree(_ output: UnsafeMutablePointer<CChar>)
@_silgen_name("cmb_voice_render")
private func renderAudio(_ input: UnsafePointer<CChar>, _ directory: UnsafePointer<CChar>, _ size: UnsafeMutablePointer<Int>) -> UnsafeMutableRawPointer?
@_silgen_name("cmb_voice_free")
private func releaseAudio(_ bytes: UnsafeMutableRawPointer, _ size: Int)

enum OfflineVoice {
    static func home(create: Bool) throws -> URL {
        let fm = FileManager.default
        guard var directory = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)
            .first?.appendingPathComponent("voice-v1", isDirectory: true) else { throw CocoaError(.fileNoSuchFile) }
        if create {
            try fm.createDirectory(at: directory, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try directory.setResourceValues(values)
        }
        return directory
    }

    static func invoke(_ request: [String: Any], _ directory: URL) throws -> Data {
        let data = try JSONSerialization.data(withJSONObject: request, options: .withoutEscapingSlashes)
        guard let input = String(data: data, encoding: .utf8),
              let answer = voiceCall(input, directory.path) else { throw CocoaError(.fileReadUnknown) }
        defer { voiceFree(answer) }
        return Data(bytes: answer, count: strlen(answer))
    }
}

extension OfflineVoice {
    static func library(_ request: [String: String], files: [URL] = [], system: Bool = false) -> String {
        let error = #"{"state":"error"}"#
        guard files.count <= 2 else { return #"{"state":"pair"}"# }
        var command: [String: Any] = request
        do {
            let directory = try home(create: !files.isEmpty || request["op"] == "begin")
            var temporary: [URL] = []
            defer { for file in temporary { try? FileManager.default.removeItem(at: file) } }
            if files.count == 2 { command["pair"] = files.map(\.lastPathComponent) }
            for (index, file) in files.enumerated() {
                let scoped = file.startAccessingSecurityScopedResource()
                defer { if scoped { file.stopAccessingSecurityScopedResource() } }
                guard let token = request["token"] else { return error }
                let destination = directory.appendingPathComponent("inbox-" + token + (index == 1 ? "-pair" : ""))
                let max = (files.count == 2 ? 4 : 180) * 1024 * 1024
                let input = try FileHandle(forReadingFrom: file)
                defer { try? input.close() }
                let attrs = try file.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
                guard attrs.isRegularFile == true, let bytes = attrs.fileSize, bytes > 0, bytes <= max,
                      FileManager.default.createFile(atPath: destination.path, contents: nil) else { return error }
                temporary.append(destination)
                let output = try FileHandle(forWritingTo: destination)
                defer { try? output.close() }
                var left = bytes
                while let buffer = try input.read(upToCount: 65536), !buffer.isEmpty {
                    left -= buffer.count
                    guard left >= 0 else { return error }
                    try output.write(contentsOf: buffer)
                }
                guard left == 0 else { return error }
            }
            let result = try invoke(command, directory)
            guard var object = try JSONSerialization.jsonObject(with: result) as? [String: Any],
                  object["wav"] == nil else { return error }
            if system {
                object["system"] = AVSpeechSynthesisVoice.speechVoices().filter {
                    $0.language.hasPrefix("en") || $0.language.hasPrefix("zh")
                }.prefix(80).map { ["id":$0.identifier, "name":$0.name, "lang":$0.language] }
                return String(data: try JSONSerialization.data(withJSONObject: object), encoding: .utf8) ?? error
            }
            return String(data: result, encoding: .utf8) ?? error
        } catch { return #"{"state":"error"}"# }
    }

    static func render(voice: String, text: String, speed: Float, pitch: Float) -> Data? {
        do {
            let request: [String: Any] = ["op": "pronounce", "voice": voice, "text": text, "speed": speed, "pitch": pitch]
            var size = 0
            let data = try JSONSerialization.data(withJSONObject: request)
            guard let input = String(data: data, encoding: .utf8),
                  let bytes = renderAudio(input, try home(create: false).path, &size) else { return nil }
            return Data(bytesNoCopy: bytes, count: size, deallocator: .custom { releaseAudio($0, $1) })
        } catch { return nil }
    }
}
