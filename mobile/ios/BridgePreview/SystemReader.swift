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

    func stop() {
        render?.cancel()
        render = nil
        pack = nil
        player?.stop()
        player = nil
        guard current != nil else { return }
        current = nil
        engine.stopSpeaking(at: .immediate)
    }

    func command(_ request: String, finish: @escaping (String, String, Int, Int) -> Void) -> Bool {
        guard request.utf8.count <= 4096,
              let args = try? JSONSerialization.jsonObject(with: Data(request.utf8)) as? [String: Any],
              let id = args["id"] as? String, id.range(of: "^[0-9]{1,20}$", options: .regularExpression) != nil,
              let op = args["op"] as? String else { return false }
        if op == "cancel" {
            if current?.id == id || pack?.id == id { stop() }
            return true
        }
        if op == "prime", current == nil, pack == nil,
           let voice = args["voice"] as? String, voice.hasPrefix("pack:user:"),
           let text = args["text"] as? String, text.utf16.count <= 280 {
            Task.detached(priority: .utility) {
                _ = OfflineVoice.library(["op":"prime","voice":voice,"text":text])
            }
            return true
        }
        guard op == "play", let text = args["text"] as? String, !text.isEmpty, text.utf16.count <= 512,
              let language = args["lang"] as? String, language.utf8.count <= 12,
              let rate = args["rate"] as? Float, (0.75...2).contains(rate) else { return false }
        stop()
        if let voice = args["voice"] as? String, voice.hasPrefix("pack:") {
            let next = args["next"] as? String ?? ""
            pack = (id, finish)
            render = Task { [weak self] in
                let wav = await Task.detached(priority: .userInitiated) {
                    OfflineVoice.render(voice: voice, text: text, speed: rate, pitch: 1)
                }.value
                guard let self, !Task.isCancelled, self.pack?.id == id else { return }
                guard let wav, let audio = try? AVAudioPlayer(data: wav) else {
                    self.stop()
                    finish(id, "noVoice", 0, 0)
                    return
                }
                self.player = audio
                audio.delegate = self
                guard audio.play() else { self.stop(); finish(id, "error", 0, 0); return }
                finish(id, "ready", 0, Int(audio.duration * 1000))
                if !next.isEmpty {
                    Task.detached(priority: .utility) {
                        _ = OfflineVoice.library(["op":"prepare","voice":voice,"text":next])
                    }
                }
            }
            return true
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
            return true
        }
        let phrase = AVSpeechUtterance(string: text)
        phrase.voice = voice
        phrase.rate = min(AVSpeechUtteranceMaximumSpeechRate, AVSpeechUtteranceDefaultSpeechRate * rate)
        current = (id, phrase, finish)
        engine.speak(phrase)
        return true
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
