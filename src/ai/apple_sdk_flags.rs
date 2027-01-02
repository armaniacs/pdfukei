// Detect `FoundationModels` SDK capabilities from `.swiftinterface` contents.
//
// Included directly by `build.rs` via `include!` and unit-tested from
// `src/ai/apple.rs` so the flag logic has a single source of truth.

/// Return the Swift `-D` compilation flags supported by the given
/// `FoundationModels` `.swiftinterface` text.
#[allow(dead_code)]
fn detect_foundation_models_flags(swiftinterface: &str) -> Vec<&'static str> {
    let mut flags = Vec::new();
    let has_token_count = swiftinterface.contains("func tokenCount(for ")
        || swiftinterface.contains("tokenCount(for:");
    let has_context_size = swiftinterface.contains("var contextSize");
    if has_token_count && has_context_size {
        flags.push("PDFUKEI_FM_SDK_26_4");
    }
    if swiftinterface.contains("enum LanguageModelError") {
        flags.push("PDFUKEI_FM_SDK_27");
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::detect_foundation_models_flags;

    #[test]
    fn macos26_0_has_no_extra_sdk_flags() {
        let iface = "public enum GenerationError : Error { case exceededContextWindowSize }";
        assert!(detect_foundation_models_flags(iface).is_empty());
    }

    #[test]
    fn macos26_4_enables_token_count_flag_only() {
        let iface = r#"
            extension SystemLanguageModel {
                nonisolated(nonsending) final public func tokenCount(for prompt: some PromptRepresentable) async throws -> Int
                final public var contextSize: Int { get }
            }
        "#;
        assert_eq!(
            detect_foundation_models_flags(iface),
            vec!["PDFUKEI_FM_SDK_26_4"]
        );
    }

    #[test]
    fn macos27_enables_both_sdk_flags() {
        let iface = r#"
            public func tokenCount(for instructions: Instructions) async throws -> Int
            final public var contextSize: Int { get }
            public enum LanguageModelError : LocalizedError {
                case contextSizeExceeded(ContextSizeExceeded)
            }
        "#;
        assert_eq!(
            detect_foundation_models_flags(iface),
            vec!["PDFUKEI_FM_SDK_26_4", "PDFUKEI_FM_SDK_27"]
        );
    }

    #[test]
    fn partial_token_count_without_context_size_does_not_enable_flag() {
        let iface =
            "public func tokenCount(for prompt: some PromptRepresentable) async throws -> Int";
        assert!(detect_foundation_models_flags(iface).is_empty());
    }
}
