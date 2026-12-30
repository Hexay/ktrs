#!/usr/bin/env bash
# One nightly differential fuzzing job (.github/workflows/fuzz.yml, research/24-fuzzing.md): mutates testdata/ from
# SEED and compares ktrs with the jars. Exits 1 on any difference; the same SEED and COUNT reproduce a run.
#
#   tools/fuzz/nightly.sh trees|ktfmt|ktlint-2.0|ktlint-1.8 SEED OUT
#
# trees: syntax trees, broken code included, vs the pinned compiler and vs 2.2.21 (ktlint 1.8 mode's grammar).
# The others: the binaries on code that parses, via tools/fuzz/diff.sh.
# Env: COUNT = inputs (default: trees 6000, else 1500); KTRS_BIN, KTFMT_JAR, KTLINT2, KTLINT1 as in diff.sh (KTLINT2
# defaults to the jar tools/sync-ktlint.sh fetches).
set -euo pipefail
(($# == 3)) || { sed -n 2,10p "$0"; exit 2; }
job=$1 seed=$2 out=$3
echo "job $job, seed $seed"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$out"; out=$(cd "$out" && pwd)
kgen=$repo/fuzz/target/release/kgen
[[ -n ${KGEN_BUILT:-} ]] || (cd "$repo/fuzz" && cargo +nightly build --locked --release --bin kgen)

# Drops the inputs that the ktfmt jar's older Kotlin parses differently from our pin: ktrs formats those the pin's way
# on purpose (docs/compatibility.md, research/24 finding 3).
drop_inputs_the_jar_parses_differently() {
  local jar=${KTFMT_JAR:-$repo/tools/ktfmt-oracle/lib/ktfmt-0.65.1-with-dependencies.jar} version f dropped=0
  version=$(unzip -p "$jar" META-INF/compiler.version)
  rm -rf "$out/psi" "$out/psi-jar"
  "$repo/tools/psi-dump/psi-dump.sh" tree "$out/in" "$out/psi"
  PSI_KOTLIN=$version "$repo/tools/psi-dump/psi-dump.sh" tree "$out/in" "$out/psi-jar"
  for f in "$out"/psi/*.txt; do
    # FUN's debug name changed.
    if ! cmp -s <(sed -E 's/^( *)FUN$/\1FUNCTION/' "$f") <(sed -E 's/^( *)FUN$/\1FUNCTION/' "$out/psi-jar/${f##*/}"); then
      f=${f##*/}; rm "$out/in/${f%.txt}"; dropped=$((dropped + 1))
    fi
  done
  echo "dropped $dropped inputs that Kotlin $version (the ktfmt jar's) parses differently"
}

if [[ $job != trees ]]; then
  rm -rf "$out/in"
  "$kgen" mutate "$repo/testdata" "$out/in" "${COUNT:-1500}" "$seed"
  [[ $job != ktfmt ]] || drop_inputs_the_jar_parses_differently
  tag=$(sed -n 's/^KTLINT_TAG=//p' "$repo/tools/sync-ktlint.sh")
  export KTLINT2=${KTLINT2:-java -jar $repo/tools/ktlint-oracle/lib/ktlint-cli-$tag-all.jar}
  "$repo/tools/fuzz/diff.sh" "$out/in" "$out/diff" "$job"
  [[ ! -s $out/diff/mismatches.tsv ]] || { cat "$out/diff/mismatches.tsv"; exit 1; }
  exit 0
fi

name=fuzz-$seed status=0
tree=$out/$name; rm -rf "$tree"
"$kgen" mutate-any "$repo/testdata" "$tree" "${COUNT:-6000}" "$seed"
cd "$repo"
for version in "" 2.2.21; do
  oracle=target/oracle${version:+-$version}/$name
  rm -rf "$oracle"
  PSI_KOTLIN=$version tools/psi-dump/psi-dump.sh tree "$tree" "$oracle"
  cargo corpus-diff "$tree" ${version:+--kotlin "$version"} || { status=1; cat target/corpus-diff.txt; }
  cp target/corpus-diff.txt "$out/trees${version:+-$version}.txt"
done
exit "$status"
