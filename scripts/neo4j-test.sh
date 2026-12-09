#!/usr/bin/env bash
# Run every tests/neo4j/*.trail case against a real Neo4j in Docker.
#
#   scripts/neo4j-test.sh            compare results with the .expected files
#   scripts/neo4j-test.sh --bless    (re)write the .expected files
#   scripts/neo4j-test.sh --roundtrip  Trail -> Cypher -> Trail -> Cypher, then
#                                    run that and compare as usual
#   scripts/neo4j-test.sh --down     remove the container
#
# Beside NAME.trail: NAME.expected (rows), NAME.params (one `k => v` per line),
# NAME.flags (compiler flags), NAME.accept (do not compare rows).
#
# The container publishes no ports; queries go through `docker exec`.
set -euo pipefail

cd "$(dirname "$0")/.."
NAME=trail-neo4j-test
IMAGE=neo4j:5-community
CASES=tests/neo4j
SCHEMA=examples/movies.schema.json

if [[ "${1:-}" == "--down" ]]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    exit 0
fi

shell() { docker exec -i "$NAME" cypher-shell --format plain "$@"; }

if [[ -z "$(docker ps -q -f "name=^${NAME}$")" ]]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" -e NEO4J_AUTH=none "$IMAGE" >/dev/null
fi
for _ in $(seq 60); do
    shell "RETURN 1" >/dev/null 2>&1 && break
    sleep 2
done
shell "RETURN 1" >/dev/null || { echo "Neo4j did not become ready" >&2; exit 2; }

cargo build --quiet
# Files for the `load csv` cases go where Neo4j is allowed to read them.
for csv in "$CASES"/*.csv; do
    docker cp "$csv" "$NAME:/var/lib/neo4j/import/" >/dev/null
done
shell < "$CASES/fixture.cypher" >/dev/null

failed=0
skipped=0
for case in "$CASES"/*.trail; do
    base="${case%.trail}"
    label="$(basename "$base")"
    params=()
    if [[ -f "$base.params" ]]; then
        while IFS= read -r line; do
            [[ -n "$line" ]] && params+=(--param "$line")
        done < "$base.params"
    fi

    # NAME.flags holds extra compiler flags, e.g. --allow-write.
    flags=()
    if [[ -f "$base.flags" ]]; then
        read -r -a flags < "$base.flags"
    fi
    if ! cypher="$(./target/debug/trail compile "$case" -s "$SCHEMA" ${flags[@]+"${flags[@]}"} 2>&1)"; then
        echo "FAIL $label: did not compile"; echo "$cypher"; failed=1; continue
    fi
    if [[ "${1:-}" == "--roundtrip" ]]; then
        if ! back="$(echo "$cypher" | ./target/debug/trail from-cypher 2>&1)"; then
            if [[ "$back" == *"error[E301]"* ]]; then
                echo "skip $label: $(echo "$back" | head -1)"; skipped=$((skipped + 1)); continue
            fi
            echo "FAIL $label: Cypher did not convert back"; echo "$cypher"; echo "$back"
            failed=1; continue
        fi
        if ! cypher="$(echo "$back" | ./target/debug/trail compile ${flags[@]+"${flags[@]}"} 2>&1)"; then
            echo "FAIL $label: converted Trail did not compile"; echo "$back"; echo "$cypher"
            failed=1; continue
        fi
    fi
    if ! actual="$(echo "$cypher;" | shell ${params[@]+"${params[@]}"} 2>&1)"; then
        echo "FAIL $label: Neo4j rejected the query"; echo "$cypher"; echo "$actual"
        failed=1; continue
    fi
    # A case that may have changed the graph gets a fresh fixture after it.
    if [[ " ${flags[*]-} " == *" --allow-write "* || " ${flags[*]-} " == *" --allow-all "* ]]; then
        shell < "$CASES/fixture.cypher" >/dev/null
    fi

    # NAME.accept: the rows vary from run to run; running cleanly is the test.
    if [[ -f "$base.accept" ]]; then
        echo "ok   $label (accepted by Neo4j, rows not compared)"
        continue
    fi
    if [[ "${1:-}" == "--bless" ]]; then
        echo "$actual" > "$base.expected"
        echo "---- $label"; echo "$cypher" | sed 's/^/  | /'; echo "$actual"
    elif [[ ! -f "$base.expected" ]]; then
        echo "FAIL $label: no .expected file (run with --bless)"; failed=1
    elif [[ "$actual" != "$(cat "$base.expected")" ]]; then
        echo "FAIL $label: result differs"
        diff <(echo "$actual") "$base.expected" || true
        failed=1
    else
        echo "ok   $label"
    fi
done
[[ $skipped -gt 0 ]] && echo "$skipped skipped: no exact Trail form for the generated Cypher"
exit $failed
