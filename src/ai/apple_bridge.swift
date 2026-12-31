// Minimal Apple Intelligence bridge for pdfukei metadata suggestions.
//
// Compiled by build.rs only when the macOS SDK ships FoundationModels;
// otherwise the Rust side uses a stub that reports "unavailable".
// All entry points are defensively nil-checked: any failure (unsupported OS,
// disabled Apple Intelligence, inference error, timeout) returns NULL or an
// error JSON object so the Rust caller falls back to the heuristic engine with
// a recorded reason.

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
    private func buildMetadataSchema(categories: [String]) throws -> GenerationSchema {
        let categorySchema = DynamicGenerationSchema(
            name: "Category",
            description: "文書全体のカテゴリ",
            anyOf: categories
        )
        let rootSchema = DynamicGenerationSchema(
            name: "DocumentMetadata",
            description: "文書整理用メタデータ",
            properties: [
                DynamicGenerationSchema.Property(
                    name: "category",
                    description: "文書全体の分類",
                    schema: DynamicGenerationSchema(referenceTo: "Category")
                ),
                DynamicGenerationSchema.Property(
                    name: "suggested_filename",
                    description: "日本語ファイル名（年度または日付_発行元や学校名_文書種別や科目、拡張子なし）",
                    schema: DynamicGenerationSchema(type: String.self)
                ),
                DynamicGenerationSchema.Property(
                    name: "summary",
                    description: "文書全体を表す日本語1文（200字以内）",
                    schema: DynamicGenerationSchema(type: String.self)
                ),
            ]
        )
        return try GenerationSchema(root: rootSchema, dependencies: [categorySchema])
    }

    /// Shrink `text` to `limit` characters while preserving both opening (cover)
    /// and closing (answer sheet / colophon) sections.
    private func shrinkHeadTail(_ text: String, limit: Int) -> String {
        guard text.count > limit, limit > 40 else { return text }
        let headCount = (limit * 65) / 100
        let tailCount = limit - headCount - 1
        let head = String(text.prefix(headCount))
        let tail = String(text.suffix(tailCount))
        return "\(head)\n\(tail)"
    }

    private func encodeErrorJson(_ message: String) -> String? {
        guard
            let data = try? JSONSerialization.data(withJSONObject: ["error": message]),
            let json = String(data: data, encoding: .utf8)
        else { return nil }
        return json
    }

    @available(macOS 26.0, *)
    private func respondOnce(
        context: String,
        schema: GenerationSchema,
        instructions: String
    ) async throws -> String {
        let session = LanguageModelSession(instructions: instructions)
        // Use `sampling:` (macOS 26 SDK) rather than `samplingMode:` (only added as
        // a @backDeployed wrapper in the macOS 27 SDK) so macOS 26 runners compile
        // the bridge instead of degrading to the stub backend.
        let options = GenerationOptions(sampling: .greedy)
        let response = try await session.respond(
            to: context,
            schema: schema,
            includeSchemaInPrompt: true,
            options: options
        )
        return response.content.jsonString
    }

    @available(macOS 26.0, *)
    private func runSuggestion(
        context: String,
        categories: [String],
        instructions: String
    ) -> String? {
        let semaphore = DispatchSemaphore(value: 0)
        var output: String?
        Task {
            do {
                let schema = try buildMetadataSchema(categories: categories)
                do {
                    output = try await respondOnce(
                        context: context,
                        schema: schema,
                        instructions: instructions
                    )
                } catch LanguageModelSession.GenerationError.exceededContextWindowSize {
                    // Retry once with a tighter head+tail slice that fits the 4K-token window.
                    let compact = shrinkHeadTail(context, limit: 800)
                    output = try await respondOnce(
                        context: compact,
                        schema: schema,
                        instructions: instructions
                    )
                }
            } catch {
                output = encodeErrorJson(String(describing: error))
            }
            semaphore.signal()
        }
        // Bound the wait so the CLI can never hang indefinitely.
        let deadline = DispatchTime.now() + .seconds(120)
        if semaphore.wait(timeout: deadline) == .timedOut {
            return encodeErrorJson("timeout")
        }
        return output
    }
#endif

/// Run the on-device model over `inputJson` (`{"context": "...", "categories": [...],
/// "instructions": "..."}`) and return a `strdup`'d JSON object
/// `{"suggested_filename": ..., "category": ..., "summary": ...}` (or `{"error": "..."}`),
/// or NULL when unavailable. The caller releases the result with `pdfukei_fm_free`.
@_cdecl("pdfukei_fm_suggest")
public func pdfukeiFmSuggest(_ inputJson: UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? {
    guard let inputJson else { return nil }
    guard let raw = String(validatingUTF8: inputJson) else { return nil }
    #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            guard
                let data = raw.data(using: .utf8),
                let parsed = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                let context = parsed["context"] as? String,
                !context.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                let categories = parsed["categories"] as? [String],
                !categories.isEmpty,
                let instructions = parsed["instructions"] as? String,
                !instructions.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return nil }
            guard
                let result = runSuggestion(
                    context: context,
                    categories: categories,
                    instructions: instructions
                )
            else { return nil }
            let trimmed = result.trimmingCharacters(in: .whitespacesAndNewlines)
            guard trimmed.hasPrefix("{") else { return nil }
            return trimmed.withCString { strdup($0) }
        }
    #endif
    return nil
}
