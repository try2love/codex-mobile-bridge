import AVFoundation

/// Keep a single phrase and ignore callbacks from earlier selections.
@MainActor
final class SystemReader: NSObject, AVSpeechSynthesizerDelegate, AVAudioPlayerDelegate {
    private lazy var engine: AVSpeechSynthesizer = {
        let speech = AVSpeechSynthesizer()
        speech.delegate = self
        return speech
    }()
    private var current: (id: String, phrase: AVSpeechUtterance, finish: (String, String, Int, Int) -> Void)?

    private var player: AVAudioPlayer?
    private var render: Task<Void, Never>?
    private var pack: (id: String, finish: (String, String, Int, Int) -> Void)?
    private var clock: Task<Void, Never>?
    private var usedPack = false
    private var timed = false, paused = false
    private var speed: Float = 1
    private var offset: Double = 0

    private func report() {
        guard timed, let player, let pack else { return }
        pack.finish(pack.id, "time", Int(player.currentTime * 1000), Int(player.duration * 1000))
    }

    private func updatePlayback() -> Bool {
        guard let player else { return true }  // Controls also apply while rendering.
        player.rate = speed
        if paused { player.pause() }
        else if !player.isPlaying && !player.play() { return false }
        report()
        clock?.cancel()
        if timed && !paused {
            clock = Task { [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(nanoseconds: 200_000_000) } catch { return }
                    guard let self, self.player?.isPlaying == true else { return }
                    self.report()
                }
            }
        }
        return true
    }

    func trim() {
        guard usedPack else { return }
        usedPack = false
        Task.detached(priority: .utility) { _ = OfflineVoice.library(["op":"standby"]) }
    }

    func stop() {
        clock?.cancel()
        clock = nil
        render?.cancel()
        render = nil
        pack = nil
        player?.stop()
        player = nil
        guard current != nil else { return }
        current = nil
        engine.stopSpeaking(at: .immediate)
    }

    func command(_ request: String, finish: @escaping (String, String, Int, Int) -> Void) -> String? {
        guard request.utf8.count <= 4096,
              let args = try? JSONSerialization.jsonObject(with: Data(request.utf8)) as? [String: Any],
              let id = args["id"] as? String, id.range(of: "^[0-9]{1,20}$", options: .regularExpression) != nil,
              let op = args["op"] as? String else { return nil }
        if op == "cancel" {
            if current?.id == id || pack?.id == id { stop() }
            return "queued"
        }
        if op == "prime", current == nil, pack == nil,
           let voice = args["voice"] as? String, voice.hasPrefix("pack:user:"),
           let text = args["text"] as? String, text.utf16.count <= 280 {
            usedPack = true
            Task.detached(priority: .utility) {
                _ = OfflineVoice.library(["op":"prime","voice":voice,"text":text])
            }
            return "queued"
        }
        if timed, pack?.id == id, op != "play" {
            switch op {
            case "pause", "resume":
                paused = op == "pause"
            case "seek":
                guard let value = args["value"] as? Double, (0...1).contains(value) else { return nil }
                offset = value
                if let player { player.currentTime = min(player.duration - 0.001, offset * player.duration) }
            case "speed":
                guard let value = args["value"] as? Float, (0.75...2).contains(value) else { return nil }
                speed = value
            default: return nil
            }
            return updatePlayback() ? "queued" : nil
        }
        guard op == "play", let text = args["text"] as? String, !text.isEmpty, text.utf16.count <= 512,
              let language = args["lang"] as? String, language.utf8.count <= 12,
              let rate = args["rate"] as? Float, (0.75...2).contains(rate) else { return nil }
        stop()
        if let voice = args["voice"] as? String, voice.hasPrefix("pack:") {
            offset = args["offset"] as? Double ?? 0
            guard (0...1).contains(offset) else { return nil }
            timed = args["clock"] as? Bool == true
            speed = rate
            paused = false
            let more = (args["upcoming"] as? [String] ?? []).prefix(4)
            let ahead = (["next", "after"].map { args[$0] as? String ?? "" } + more)
                .prefix { !$0.isEmpty && $0.utf16.count <= 280 }
            usedPack = true
            pack = (id, finish)
            render = Task { [weak self] in
                let wav = await Task.detached(priority: .userInitiated) {
                    OfflineVoice.render(voice: voice, text: text, speed: 1, pitch: 1)
                }.value
                guard let self, !Task.isCancelled, self.pack?.id == id else { return }
                guard let wav, let audio = try? AVAudioPlayer(data: wav) else {
                    self.stop()
                    finish(id, "noVoice", 0, 0)
                    return
                }
                self.player = audio
                audio.delegate = self
                audio.enableRate = true
                if self.offset > 0 { audio.currentTime = min(audio.duration - 0.001, self.offset * audio.duration) }
                guard self.updatePlayback() else { self.stop(); finish(id, "error", 0, 0); return }
                if !self.timed { finish(id, "ready", 0, Int(audio.duration * 1000)) }
                for phrase in ahead {
                    guard !Task.isCancelled, self.pack?.id == id else { break }
                    _ = await Task.detached(priority: .utility) {
                        OfflineVoice.library(["op":"prepare","voice":voice,"text":phrase])
                    }.value
                }
            }
            return timed ? "timed" : "queued"
        }
        let available = AVSpeechSynthesisVoice.speechVoices()
        let preferred = AVSpeechSynthesisVoice(language: language)
        let selected = available.first { "system:" + $0.identifier == (args["voice"] as? String) &&
            $0.language.prefix(2) == language.prefix(2) }
        guard let voice = selected ?? available.first(where: { $0.identifier == preferred?.identifier })
                ?? available.first(where: { $0.language.prefix(2) == language.prefix(2) })
                ?? available.first(where: { $0.language == AVSpeechSynthesisVoice.currentLanguageCode() })
        else {
            finish(id, "noVoice", 0, 0)
            return "queued"
        }
        let phrase = AVSpeechUtterance(string: text)
        phrase.voice = voice
        phrase.rate = min(AVSpeechUtteranceMaximumSpeechRate, AVSpeechUtteranceDefaultSpeechRate * rate)
        current = (id, phrase, finish)
        engine.speak(phrase)
        return "queued"
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        let key = ObjectIdentifier(player)
        Task { @MainActor [weak self] in
            guard let self, let active = self.player, ObjectIdentifier(active) == key, let item = self.pack else { return }
            self.stop()
            item.finish(item.id, flag ? "end" : "error", 0, 0)
        }
    }

    nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        audioPlayerDidFinishPlaying(player, successfully: false)
    }

    private func complete(_ phrase: ObjectIdentifier, _ status: String) {
        guard let item = current, ObjectIdentifier(item.phrase) == phrase else { return }
        current = nil
        item.finish(item.id, status, 0, 0)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer,
                                      willSpeakRangeOfSpeechString range: NSRange, utterance: AVSpeechUtterance) {
        let key = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in
            guard let item = self?.current, ObjectIdentifier(item.phrase) == key else { return }
            item.finish(item.id, "boundary", range.location, 0)
        }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        let key = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in self?.complete(key, "end") }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        let key = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in self?.complete(key, "interrupted") }
    }
}
