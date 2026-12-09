#!/usr/bin/env bash
# Ask Neo4j to plan (EXPLAIN) every query the compiler tests produce. The
# tests only compare text; this checks that the text is Cypher a database
# accepts. Nothing is executed. Uses the container from neo4j-test.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
NAME=trail-neo4j-test
docker exec "$NAME" true 2>/dev/null || { echo "start the container first: scripts/neo4j-test.sh" >&2; exit 2; }

dump="$(mktemp)"
trap 'rm -f "$dump"' EXIT
TRAIL_DUMP_CYPHER="$dump" cargo test --quiet --test compile -- --test-threads=1 >/dev/null

total=0 failed=0 skipped=0 unknown=0 query=""
while IFS= read -r line; do
    if [[ "$line" != "----" ]]; then
        query+="$line"$'\n'
        continue
    fi
    total=$((total + 1))
    # Schema commands cannot be explained.
    if [[ "$query" == *" INDEX"* || "$query" == *" CONSTRAINT"* || "$query" == SHOW* ]]; then
        skipped=$((skipped + 1))
    elif ! out="$(echo "EXPLAIN ${query};" | docker exec -i "$NAME" cypher-shell --format plain 2>&1)"; then
        # Some tests call made-up functions and procedures on purpose, to
        # check that names pass through.
        if [[ "$out" == *"Unknown function"* || "$out" == *"no procedure with the name"* ]]; then
            unknown=$((unknown + 1))
        else
            failed=$((failed + 1))
            echo "FAIL"; echo "$query"; echo "$out" | head -5; echo
        fi
    fi
    query=""
done < "$dump"
echo "$total queries: $((total - failed - skipped - unknown)) planned, $skipped schema commands skipped, $unknown use functions this database lacks, $failed rejected"
[[ $failed -eq 0 ]]
