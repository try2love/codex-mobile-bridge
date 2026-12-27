import AVFoundation

/// System playback only. Keep a single phrase and ignore callbacks from earlier selections.
@MainActor
final class SystemReader: NSObject, AVSpeechSynthesizerDelegate {
    private lazy var engine: AVSpeechSynthesizer = {
        let speech = AVSpeechSynthesizer()
        speech.delegate = self
        return speech
    }()
    private var current: (id: String, phrase: AVSpeechUtterance, finish: (String, String) -> Void)?

    func stop() {
        guard current != nil else { return }
        current = nil
        engine.stopSpeaking(at: .immediate)
    }

    func command(_ request: String, finish: @escaping (String, String) -> Void) -> Bool {
        guard request.utf8.count <= 4096,
              let args = try? JSONSerialization.jsonObject(with: Data(request.utf8)) as? [String: Any],
              let id = args["id"] as? String, id.range(of: "^[0-9]{1,20}$", options: .regularExpression) != nil,
              let op = args["op"] as? String else { return false }
        if op == "cancel" {
            if current?.id == id { stop() }
            return true
        }
        guard op == "play", let text = args["text"] as? String, !text.isEmpty, text.utf16.count <= 512,
              let language = args["lang"] as? String, language.utf8.count <= 12,
              let rate = args["rate"] as? Float, (0.75...2).contains(rate) else { return false }
        let available = AVSpeechSynthesisVoice.speechVoices()
        let preferred = AVSpeechSynthesisVoice(language: language)
        guard let voice = available.first(where: { $0.identifier == preferred?.identifier })
                ?? available.first(where: { $0.language.prefix(2) == language.prefix(2) })
                ?? available.first(where: { $0.language == AVSpeechSynthesisVoice.currentLanguageCode() })
        else {
            finish(id, "noVoice")
            return true
        }
        stop()
        let phrase = AVSpeechUtterance(string: text)
        phrase.voice = voice
        phrase.rate = min(AVSpeechUtteranceMaximumSpeechRate, AVSpeechUtteranceDefaultSpeechRate * rate)
        current = (id, phrase, finish)
        engine.speak(phrase)
        return true
    }

    private func complete(_ phrase: ObjectIdentifier, _ status: String) {
        guard let item = current, ObjectIdentifier(item.phrase) == phrase else { return }
        current = nil
        item.finish(item.id, status)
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
