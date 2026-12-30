//! ktlint 1.8 mode's grammar on the parser fixtures: hashes of the 2.2.21 compiler's dumps, with the node types renamed
//! since then under their new names. Regenerate from the oracle (never from our own dumps):
//! `PSI_KOTLIN=2.2.21 tools/psi-dump/psi-dump.sh tree testdata/kotlin/psi target/oracle-2.2.21/psi`, then
//! `UPDATE_KOTLIN_2_2=1 cargo test -p ktrs-parser --test kotlin_2_2`. To see a difference:
//! `cargo corpus-diff testdata/kotlin/psi --kotlin 2.2.21`.

use std::path::{Path, PathBuf};
use std::{env, fs};

use ktrs_parser::{FileKind, parse_file, parse_file_as};
use ktrs_syntax::{EmbeddedKotlin, psi_dump};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// FNV-1a.
fn hash(dump: &str) -> u64 {
    dump.trim_end().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn with_the_pins_names(dump: &str) -> String {
    let renamed = dump.lines().map(|line| {
        let name = line.trim_start();
        let new = match name {
            "FUN" => "FUNCTION",
            "CONTEXT_RECEIVER_LIST" => "CONTEXT_PARAMETER_LIST",
            _ => name,
        };
        format!("{}{new}\n", &line[..line.len() - name.len()])
    });
    renamed.collect()
}

fn update(hashes: &Path) {
    let oracle = root().join("target/oracle-2.2.21/psi");
    let mut dumps = Vec::new();
    collect(&oracle, &mut dumps);
    dumps.sort();
    let lines = dumps.iter().map(|path| {
        let name = path.strip_prefix(&oracle).unwrap().to_string_lossy().replace('\\', "/");
        let dump = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        format!("{:016x} {}\n", hash(&with_the_pins_names(&dump)), name.trim_end_matches(".txt"))
    });
    fs::write(hashes, lines.collect::<String>()).unwrap();
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { collect(&path, out) } else { out.push(path) }
    }
}

#[test]
fn trees_match_the_2_2_21_compiler() {
    let hashes = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/kotlin_2_2.hashes");
    if env::var_os("UPDATE_KOTLIN_2_2").is_some() {
        update(&hashes);
    }
    let hashes = fs::read_to_string(hashes).unwrap();
    let (mut differ, mut unlike_the_pin) = (Vec::new(), 0);
    for line in hashes.lines() {
        let (expected, name) = line.split_once(' ').unwrap();
        let text = fs::read_to_string(root().join("testdata/kotlin/psi").join(name)).unwrap().replace("\r\n", "\n");
        let file_name = name.rsplit('/').next().unwrap();
        let kind = FileKind::from_file_name(file_name);
        let dump = psi_dump(&parse_file_as(&text, kind, EmbeddedKotlin::V2_2_21), file_name);
        if format!("{:016x}", hash(&dump)) != expected {
            differ.push(name);
        }
        unlike_the_pin += usize::from(dump != psi_dump(&parse_file(&text, kind), file_name));
    }
    assert!(differ.is_empty(), "{} fixtures differ from 2.2.21: {differ:?}", differ.len());
    assert!(unlike_the_pin > 0, "no fixture tells the two grammars apart");
}
