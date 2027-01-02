// Minimal Apple Intelligence bridge for pdfukei metadata suggestions.
//
// Compiled by build.rs only when the macOS SDK ships FoundationModels;
// otherwise the Rust side uses a stub that reports "unavailable".
// All entry points are defensively nil-checked: any failure (unsupported OS,
// disabled Apple Intelligence, model not ready, inference error, timeout)
// returns NULL or a structured error JSON object `{"code": "...", "error": "..."}`
// so the Rust caller falls back to the heuristic engine with a recorded reason.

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
/// actually enabled is checked via `SystemLanguageModel.availability` inside
/// `pdfukei_fm_suggest`.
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
    private let maxResponseTokens = 320
    private let systemSafetyMarginTokens = 450
    private let minContextChars = 80

    private struct RetryConfig {
        let useMinimalInstructions: Bool
        let includeSchemaInPrompt: Bool
        let fallbackRatio: Double
    }

    private let retryLadder: [RetryConfig] = [
        RetryConfig(useMinimalInstructions: false, includeSchemaInPrompt: true, fallbackRatio: 1.0),
        RetryConfig(useMinimalInstructions: false, includeSchemaInPrompt: true, fallbackRatio: 0.70),
        RetryConfig(
            useMinimalInstructions: true,
            includeSchemaInPrompt: true,
            fallbackRatio: 0.45 / 0.70
        ),
        RetryConfig(
            useMinimalInstructions: true,
            includeSchemaInPrompt: false,
            fallbackRatio: 0.25 / 0.45
        ),
    ]

    private enum ClassifiedError {
        case contextExceeded(actualTokens: Int?, contextSize: Int?, detail: String)
        case nonRetryable(code: String, detail: String)
    }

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

    /// Shrink `text` to at most `limit` characters along line boundaries,
    /// preserving both opening (cover) and closing (answer sheet / colophon)
    /// sections in a 65:35 ratio. Falls back to character slicing only when a
    /// single line alone exceeds its slice budget.
    private func shrinkHeadTailLines(_ text: String, limit: Int) -> String {
        guard text.count > limit else { return text }
        guard limit > 2 else { return String(text.prefix(max(0, limit))) }

        let lines = text.split(separator: "\n", omittingEmptySubsequences: true).map(String.init)
        guard lines.count > 1 else {
            let headBudget = (limit * 65) / 100
            let tailBudget = max(0, limit - headBudget - 1)
            if tailBudget == 0 {
                return String(text.prefix(limit))
            }
            return "\(text.prefix(headBudget))\n\(text.suffix(tailBudget))"
        }

        let headBudget = (limit * 65) / 100
        let tailBudget = max(0, limit - headBudget - 1)

        var headLines: [String] = []
        var headUsed = 0
        var headEnd = 0
        for (idx, line) in lines.enumerated() {
            let sep = headLines.isEmpty ? 0 : 1
            if headUsed + sep + line.count <= headBudget {
                headLines.append(line)
                headUsed += sep + line.count
                headEnd = idx + 1
            } else {
                break
            }
        }
        if headLines.isEmpty, let first = lines.first {
            let take = max(1, min(first.count, headBudget))
            headLines.append(String(first.prefix(take)))
            headUsed = take
            headEnd = 1
        }

        let remainingTailBudget = max(0, limit - headUsed - 1)
        let effectiveTailBudget = max(tailBudget, remainingTailBudget)
        var tailLines: [String] = []
        var tailUsed = 0
        if effectiveTailBudget > 0 && headEnd < lines.count {
            var idx = lines.count - 1
            while idx >= headEnd {
                let line = lines[idx]
                let sep = tailLines.isEmpty ? 0 : 1
                if tailUsed + sep + line.count <= effectiveTailBudget {
                    tailLines.append(line)
                    tailUsed += sep + line.count
                } else {
                    break
                }
                if idx == 0 { break }
                idx -= 1
            }
            tailLines.reverse()
            if tailLines.isEmpty, let last = lines.last, headEnd < lines.count {
                let room = max(0, limit - headUsed - 1)
                if room >= 2 {
                    let take = min(last.count, room)
                    tailLines.append(String(last.suffix(take)))
                }
            }
        }

        let combined: String
        if tailLines.isEmpty {
            combined = headLines.joined(separator: "\n")
        } else {
            combined = headLines.joined(separator: "\n") + "\n" + tailLines.joined(separator: "\n")
        }
        return combined.count > limit ? String(combined.prefix(limit)) : combined
    }

    private func encodeErrorJson(code: String, message: String) -> String? {
        guard
            let data = try? JSONSerialization.data(
                withJSONObject: ["code": code, "error": message]
            ),
            let json = String(data: data, encoding: .utf8)
        else { return nil }
        return json
    }

    private func extractFirstInt(pattern: String, in text: String) -> Int? {
        guard let regex = try? NSRegularExpression(pattern: pattern, options: [.caseInsensitive])
        else { return nil }
        let range = NSRange(text.startIndex..<text.endIndex, in: text)
        guard
            let match = regex.firstMatch(in: text, options: [], range: range),
            match.numberOfRanges >= 2,
            let numRange = Range(match.range(at: 1), in: text)
        else { return nil }
        return Int(text[numRange])
    }

    private func extractTokenCount(from text: String) -> Int? {
        extractFirstInt(pattern: "contains\\s+(\\d+)\\s+tokens", in: text)
            ?? extractFirstInt(pattern: "(\\d+)\\s+tokens", in: text)
    }

    private func extractContextSize(from text: String) -> Int? {
        extractFirstInt(pattern: "context\\s+size\\s+of\\s+(\\d+)", in: text)
    }

    @available(macOS 26.0, *)
    private func availabilityError(for model: SystemLanguageModel) -> (code: String, message: String)? {
        switch model.availability {
        case .available:
            return nil
        case .unavailable(.deviceNotEligible):
            return ("device_not_eligible", "Apple Intelligence is not supported on this device")
        case .unavailable(.appleIntelligenceNotEnabled):
            return ("not_enabled", "Apple Intelligence is not enabled in System Settings")
        case .unavailable(.modelNotReady):
            return ("model_not_ready", "Apple Intelligence model assets are not ready yet")
        case .unavailable:
            return ("unavailable", "Apple Intelligence is currently unavailable")
        @unknown default:
            return ("unavailable", "Apple Intelligence is currently unavailable")
        }
    }

    private func inputTokenBudget(contextSize: Int) -> Int {
        max(512, contextSize - maxResponseTokens - systemSafetyMarginTokens)
    }

    private func conservativeCharLimit(for text: String) -> Int {
        let total = max(1, text.unicodeScalars.count)
        let nonAscii = text.unicodeScalars.reduce(0) { count, scalar in
            count + (scalar.isASCII ? 0 : 1)
        }
        let ratio = Double(nonAscii) / Double(total)
        return ratio >= 0.3 ? 750 : 1100
    }

    @available(macOS 26.0, *)
    private func effectiveContextSize(for model: SystemLanguageModel) -> Int {
        #if PDFUKEI_FM_SDK_26_4
            return max(1024, model.contextSize)
        #else
            return 4096
        #endif
    }

    @available(macOS 26.0, *)
    private func fitContextToBudget(
        _ context: String,
        model: SystemLanguageModel,
        instructions: String,
        schema: GenerationSchema,
        includeSchemaInPrompt: Bool,
        budget: Int
    ) async -> String {
        #if PDFUKEI_FM_SDK_26_4
            if #available(macOS 26.4, *) {
                do {
                    let instrTokens = try await model.tokenCount(for: Instructions(instructions))
                    let schemaTokens = includeSchemaInPrompt
                        ? try await model.tokenCount(for: schema)
                        : 0
                    let fixedTokens = instrTokens + schemaTokens
                    var current = context
                    for _ in 0..<6 {
                        let promptTokens = try await model.tokenCount(for: Prompt(current))
                        if fixedTokens + promptTokens <= budget || current.count <= minContextChars {
                            return current
                        }
                        let avail = max(64, budget - fixedTokens)
                        let ratio = Double(avail) / Double(max(1, promptTokens))
                        let scaled = Int(Double(current.count) * ratio * 0.90)
                        let nextLimit = max(minContextChars, min(current.count - 1, scaled))
                        current = shrinkHeadTailLines(current, limit: nextLimit)
                    }
                    return current
                } catch {
                    return shrinkHeadTailLines(context, limit: conservativeCharLimit(for: context))
                }
            }
        #endif
        return shrinkHeadTailLines(context, limit: conservativeCharLimit(for: context))
    }

    @available(macOS 26.0, *)
    private func classifyError(_ error: Error) -> ClassifiedError {
        let detail = String(describing: error)

        // Layer 1: typed macOS 27 LanguageModelError when built with macOS 27 SDK.
        #if PDFUKEI_FM_SDK_27
            if #available(macOS 27.0, *), let lmErr = error as? LanguageModelError {
                switch lmErr {
                case .contextSizeExceeded(let info):
                    return .contextExceeded(
                        actualTokens: info.tokenCount,
                        contextSize: info.contextSize,
                        detail: detail
                    )
                case .guardrailViolation:
                    return .nonRetryable(code: "guardrail", detail: detail)
                case .refusal:
                    return .nonRetryable(code: "refusal", detail: detail)
                case .rateLimited:
                    return .nonRetryable(code: "rate_limited", detail: detail)
                case .timeout:
                    return .nonRetryable(code: "timeout", detail: detail)
                case .unsupportedLanguageOrLocale:
                    return .nonRetryable(code: "unsupported_locale", detail: detail)
                default:
                    return .nonRetryable(code: "inference_error", detail: detail)
                }
            }
        #endif

        // Layer 2: typed macOS 26 GenerationError.
        if let genErr = error as? LanguageModelSession.GenerationError {
            switch genErr {
            case .exceededContextWindowSize:
                return .contextExceeded(
                    actualTokens: extractTokenCount(from: detail),
                    contextSize: extractContextSize(from: detail),
                    detail: detail
                )
            case .guardrailViolation:
                return .nonRetryable(code: "guardrail", detail: detail)
            case .refusal:
                return .nonRetryable(code: "refusal", detail: detail)
            case .assetsUnavailable:
                return .nonRetryable(code: "model_not_ready", detail: detail)
            case .unsupportedLanguageOrLocale:
                return .nonRetryable(code: "unsupported_locale", detail: detail)
            default:
                return .nonRetryable(code: "inference_error", detail: detail)
            }
        }

        // Layer 3: cross-SDK runtime guard (e.g. macOS 26-built .app running on macOS 27).
        let combined = "\(detail) \(error.localizedDescription)"
        let lower = combined.lowercased()
        if lower.contains("exceeds the maximum allowed context size")
            || lower.contains("contextsizeexceeded")
            || lower.contains("exceededcontextwindowsize")
            || lower.contains("context window")
        {
            return .contextExceeded(
                actualTokens: extractTokenCount(from: combined),
                contextSize: extractContextSize(from: combined),
                detail: detail
            )
        }
        if lower.contains("guardrail") {
            return .nonRetryable(code: "guardrail", detail: detail)
        }
        if lower.contains("refusal") {
            return .nonRetryable(code: "refusal", detail: detail)
        }
        if lower.contains("rate limit") || lower.contains("ratelimited") {
            return .nonRetryable(code: "rate_limited", detail: detail)
        }
        if lower.contains("timed out") || lower.contains("timeout") {
            return .nonRetryable(code: "timeout", detail: detail)
        }
        if lower.contains("unsupported language")
            || lower.contains("unsupported locale")
            || lower.contains("unsupportedlanguageorlocale")
        {
            return .nonRetryable(code: "unsupported_locale", detail: detail)
        }
        return .nonRetryable(code: "inference_error", detail: detail)
    }

    @available(macOS 26.0, *)
    private func respondOnce(
        model: SystemLanguageModel,
        context: String,
        schema: GenerationSchema,
        instructions: String,
        includeSchemaInPrompt: Bool
    ) async throws -> String {
        let session = LanguageModelSession(model: model, instructions: instructions)
        // Use `sampling:` (macOS 26 SDK) rather than `samplingMode:` (only added as
        // a @backDeployed wrapper in the macOS 27 SDK) so macOS 26 runners compile
        // the bridge instead of degrading to the stub backend.
        var options = GenerationOptions(sampling: .greedy)
        options.maximumResponseTokens = maxResponseTokens
        let response = try await session.respond(
            to: context,
            schema: schema,
            includeSchemaInPrompt: includeSchemaInPrompt,
            options: options
        )
        return response.content.jsonString
    }

    @available(macOS 26.0, *)
    private func runSuggestion(
        context: String,
        categories: [String],
        instructions: String,
        minimalInstructions: String
    ) -> String? {
        let model = SystemLanguageModel(
            useCase: .general,
            guardrails: .permissiveContentTransformations
        )
        if let unavailable = availabilityError(for: model) {
            return encodeErrorJson(code: unavailable.code, message: unavailable.message)
        }

        let semaphore = DispatchSemaphore(value: 0)
        var output: String?
        Task {
            do {
                let schema = try buildMetadataSchema(categories: categories)
                let ctxSize = effectiveContextSize(for: model)
                let initialBudget = inputTokenBudget(contextSize: ctxSize)
                var current = await fitContextToBudget(
                    context,
                    model: model,
                    instructions: instructions,
                    schema: schema,
                    includeSchemaInPrompt: true,
                    budget: initialBudget
                )

                var lastOverflowDetail = "context window exceeded"
                for (attemptIdx, config) in retryLadder.enumerated() {
                    let activeInstructions = config.useMinimalInstructions
                        ? minimalInstructions
                        : instructions
                    do {
                        output = try await respondOnce(
                            model: model,
                            context: current,
                            schema: schema,
                            instructions: activeInstructions,
                            includeSchemaInPrompt: config.includeSchemaInPrompt
                        )
                        lastOverflowDetail = ""
                        break
                    } catch {
                        switch classifyError(error) {
                        case .contextExceeded(let actualTokens, let reportedCtx, let detail):
                            lastOverflowDetail = detail
                            let nextIdx = attemptIdx + 1
                            guard nextIdx < retryLadder.count else { break }
                            let nextConfig = retryLadder[nextIdx]
                            let budget = inputTokenBudget(contextSize: reportedCtx ?? ctxSize)
                            let ratio: Double
                            if let actual = actualTokens, actual > 0 {
                                ratio = min(0.70, max(0.25, (Double(budget) / Double(actual)) * 0.85))
                            } else {
                                ratio = nextConfig.fallbackRatio
                            }
                            let rawTarget = Int(Double(current.count) * ratio)
                            let target = current.count > minContextChars
                                ? max(minContextChars, min(current.count - 1, rawTarget))
                                : minContextChars
                            current = shrinkHeadTailLines(current, limit: target)
                        case .nonRetryable(let code, let detail):
                            output = encodeErrorJson(code: code, message: detail)
                            lastOverflowDetail = ""
                            semaphore.signal()
                            return
                        }
                    }
                }
                if output == nil && !lastOverflowDetail.isEmpty {
                    output = encodeErrorJson(code: "context_exceeded", message: lastOverflowDetail)
                }
            } catch {
                switch classifyError(error) {
                case .contextExceeded(_, _, let detail):
                    output = encodeErrorJson(code: "context_exceeded", message: detail)
                case .nonRetryable(let code, let detail):
                    output = encodeErrorJson(code: code, message: detail)
                }
            }
            semaphore.signal()
        }
        // Bound the wait so the CLI can never hang indefinitely.
        let deadline = DispatchTime.now() + .seconds(120)
        if semaphore.wait(timeout: deadline) == .timedOut {
            return encodeErrorJson(
                code: "timeout",
                message: "Apple Intelligence request timed out after 120s"
            )
        }
        return output
    }
#endif

/// Run the on-device model over `inputJson` (`{"context": "...", "categories": [...],
/// "instructions": "...", "minimal_instructions": "..."}`) and return a `strdup`'d JSON object
/// `{"suggested_filename": ..., "category": ..., "summary": ...}`
/// (or `{"code": "...", "error": "..."}`), or NULL when unavailable.
/// The caller releases the result with `pdfukei_fm_free`.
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
            let rawMinimal = (parsed["minimal_instructions"] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let minimalInstructions = (rawMinimal?.isEmpty == false) ? rawMinimal! : instructions
            guard
                let result = runSuggestion(
                    context: context,
                    categories: categories,
                    instructions: instructions,
                    minimalInstructions: minimalInstructions
                )
            else { return nil }
            let trimmed = result.trimmingCharacters(in: .whitespacesAndNewlines)
            guard trimmed.hasPrefix("{") else { return nil }
            return trimmed.withCString { strdup($0) }
        }
    #endif
    return nil
}
