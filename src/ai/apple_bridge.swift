// Minimal Apple Intelligence bridge for pdfukei metadata suggestions.
//
// Compiled by build.rs only when the macOS SDK ships FoundationModels;
// otherwise the Rust side uses a stub that reports "unavailable".
// All entry points are defensively nil-checked: any failure (unsupported OS,
// disabled Apple Intelligence, inference error, timeout) returns NULL and the
// Rust caller falls back to the heuristic engine with a recorded reason.

import Darwin
import Dispatch
import Foundation

#if canImport(FoundationModels)
    import FoundationModels
#endif

/// Free a string previously returned by `pdfukei_fm_suggest`.
@_cdecl("pdfukei_fm_free")
public func pdfukeiFmFree(_ ptr: UnsafeMutablePointer<CChar>?) {
    guard let ptr else { return }
    free(ptr)
}

/// `true` when this binary can attempt on-device inference (macOS 26+ with
/// the linked FoundationModels framework). Whether Apple Intelligence is
/// actually enabled is only known after an inference attempt.
@_cdecl("pdfukei_fm_available")
public func pdfukeiFmAvailable() -> Bool {
    #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            return true
        }
    #endif
    return false
}

#if canImport(FoundationModels)
    @available(macOS 26.0, *)
    private func runSuggestion(prompt: String) -> String? {
        let semaphore = DispatchSemaphore(value: 0)
        var output: String?
        var failed = false
        Task {
            do {
                let session = LanguageModelSession()
                let response = try await session.respond(to: prompt)
                output = response.content
            } catch {
                failed = true
            }
            semaphore.signal()
        }
        // Bound the wait so the CLI can never hang indefinitely.
        let deadline = DispatchTime.now() + .seconds(120)
        if semaphore.wait(timeout: deadline) == .timedOut {
            return nil
        }
        if failed {
            return nil
        }
        return output
    }
#endif

/// Run the on-device model over `inputJson` (`{"context": "..."}`) and return
/// a `strdup`'d JSON object `{"suggested_filename": ..., "category": ...,
/// "summary": ...}`, or NULL when unavailable. The caller releases the result
/// with `pdfukei_fm_free`.
@_cdecl("pdfukei_fm_suggest")
public func pdfukeiFmSuggest(_ inputJson: UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? {
    guard let inputJson else { return nil }
    guard let raw = String(validatingUTF8: inputJson) else { return nil }
    #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            guard
                let data = raw.data(using: .utf8),
                let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: String],
                let context = parsed["context"],
                !context.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return nil }
            let prompt = """
                You organize scanned documents. Reply with ONLY a JSON object (no markdown, no explanation) \
                with exactly these string keys: "suggested_filename" (a short filesystem-safe base name, \
                no extension, no path separators), "category" (one of: 請求書, 領収書, 契約書, 教材, 書籍, \
                論文, その他), "summary" (one Japanese sentence, max 200 characters). Document text:\n\(context)
                """
            guard let result = runSuggestion(prompt: prompt) else { return nil }
            let trimmed = result.trimmingCharacters(in: .whitespacesAndNewlines)
            // Tolerate code-fence wrapping from the model.
            let json = trimmed
                .replacingOccurrences(of: "^```(?:json)?\\s*", with: "", options: .regularExpression)
                .replacingOccurrences(of: "\\s*```$", with: "", options: .regularExpression)
            guard json.hasPrefix("{") else { return nil }
            return json.withCString { strdup($0) }
        }
    #endif
    return nil
}
