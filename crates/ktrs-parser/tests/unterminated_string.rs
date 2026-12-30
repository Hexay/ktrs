//! A lazy block whose last token is an unterminated string: the compiler re-lexes the block's text, which ends before
//! the newline that gave the file's lexer a `DANGLING_NEWLINE` (found by `tools/fuzz/nightly.sh trees`).

use ktrs_parser::{FileKind, parse_file, parse_file_as};
use ktrs_syntax::EmbeddedKotlin;

#[test]
fn block_ending_in_an_unterminated_string_has_one_error() {
    let text = "fun f() {\n    when (a) {\n        2 -> \"b\n";
    // Both compilers' dumps (psi-dump.sh one): no "Expecting '}'" at the same offset.
    assert_eq!(parse_file(text, FileKind::Source).error_messages, ["Expecting '\"'"]);
    let parse = parse_file_as(text, FileKind::Source, EmbeddedKotlin::V2_2_21);
    assert_eq!(parse.error_messages, ["Expecting '\"'"]);
}
