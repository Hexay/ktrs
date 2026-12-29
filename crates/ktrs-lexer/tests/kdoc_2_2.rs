//! The Kotlin 2.2.21 KDoc lexer against the one in the ktlint 1.8.0 jar (`tools/ktlint-oracle/KDocLexerOracle.java`
//! writes the `.tokens`). `KDOC_2_2=<path without extension>` compares another `.kdocs`/`.tokens` pair.

use ktrs_lexer::tokenize_kdoc_as;
use ktrs_syntax::EmbeddedKotlin;

fn tokens_line(kdoc: &str) -> String {
    let mut offset = 0;
    let mut tokens = Vec::new();
    for token in tokenize_kdoc_as(kdoc, EmbeddedKotlin::V2_2_21) {
        let end = offset + token.len as usize;
        tokens.push(format!("{}:{}", token.kind.debug_name(), kdoc[offset..end].encode_utf16().count()));
        offset = end;
    }
    assert_eq!(offset, kdoc.len(), "tokens must cover {kdoc:?}");
    tokens.join(" ")
}

#[test]
fn tokens_match_the_jar() {
    let base = std::env::var("KDOC_2_2")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/kdoc_2_2").to_owned());
    let input = std::fs::read_to_string(format!("{base}.kdocs")).unwrap().replace("\r\n", "\n");
    let expected = std::fs::read_to_string(format!("{base}.tokens")).unwrap();
    let kdocs: Vec<&str> = input.split('\0').collect();
    assert_eq!(kdocs.len(), expected.lines().count());
    let failures: Vec<String> = kdocs
        .iter()
        .zip(expected.lines())
        .filter_map(|(kdoc, expected)| {
            let actual = tokens_line(kdoc);
            (actual != expected).then(|| format!("{kdoc:?}\n  jar  {expected}\n  ktrs {actual}"))
        })
        .collect();
    let shown = failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n");
    assert!(failures.is_empty(), "{} of {} KDocs differ:\n{shown}", failures.len(), kdocs.len());
}
