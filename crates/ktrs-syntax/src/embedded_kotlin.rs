/// The Kotlin compiler a ktlint release embeds, where its KDoc lexer or PSI behaves differently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmbeddedKotlin {
    /// ktlint 1.8.0.
    V2_2_21,
    /// ktlint 2.0.0.
    #[default]
    V2_5_0,
}
