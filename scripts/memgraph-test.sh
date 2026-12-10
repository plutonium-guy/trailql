#!/usr/bin/env bash
# Run the live cases against Memgraph, compiled with `--dialect memgraph`,
# to see how far the generated Cypher travels beyond Neo4j. Memgraph prints results differently, so a case
# passes when it runs and returns as many rows as Neo4j did (the .expected
# file). This is a compatibility report, not part of the test suite: it
# always exits 0 unless the database cannot be started.
#
#   scripts/memgraph-test.sh           run and report
#   scripts/memgraph-test.sh --down    remove the container
set -euo pipefail

cd "$(dirname "$0")/.."
NAME=trail-memgraph-test
IMAGE=memgraph/memgraph:latest

if [[ "${1:-}" == "--down" ]]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    exit 0
fi

shell() { docker exec -i "$NAME" mgconsole --output-format=csv; }

if [[ -z "$(docker ps -q -f "name=^${NAME}$")" ]]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" "$IMAGE" >/dev/null
fi
for _ in $(seq 30); do
    echo "RETURN 1;" | shell >/dev/null 2>&1 && break
    sleep 2
done
echo "RETURN 1;" | shell >/dev/null || { echo "Memgraph did not become ready" >&2; exit 2; }

cargo build --quiet
ran=0 same=0 differ=0 rejected=0 unsupported=0

suite() {
    local cases="$1" schema="$2"
    shell < "$cases/fixture.cypher" >/dev/null
    local case base label cypher actual key value line
    for case in "$cases"/*.trail; do
        base="${case%.trail}"
        label="$(basename "$cases")/$(basename "$base")"
        local flags=()
        if [[ -f "$base.flags" ]]; then
            read -r -a flags < "$base.flags"
        fi
        cypher="$(./target/debug/trail compile "$case" -s "$schema" --dialect memgraph ${flags[@]+"${flags[@]}"} 2>&1)" || { ran=$((ran + 1)); unsupported=$((unsupported + 1)); echo "NO FORM  $label: $(echo "$cypher" | head -1 | cut -c1-120)"; continue; }
        # mgconsole takes no parameters: write them into the query.
        if [[ -f "$base.params" ]]; then
            while IFS= read -r line; do
                [[ -z "$line" ]] && continue
                key="${line%% =>*}"; value="${line#*=> }"
                cypher="${cypher//\$$key/$value}"
            done < "$base.params"
        fi
        ran=$((ran + 1))
        if ! actual="$(echo "$cypher;" | shell 2>&1)"; then
            rejected=$((rejected + 1))
            echo "REJECTED $label: $(echo "$actual" | tr '\n' ' ' | cut -c1-150)"
        elif [[ -f "$base.accept" || ! -f "$base.expected" ]]; then
            same=$((same + 1))
        else
            # Both outputs start with a header line.
            local want got
            want=$(($(wc -l < "$base.expected") - 1))
            got=$(($(echo "$actual" | grep -c . || true) - 1))
            [[ $got -lt 0 ]] && got=0
            [[ $want -lt 0 ]] && want=0
            if [[ "$got" -eq "$want" ]]; then
                same=$((same + 1))
            else
                differ=$((differ + 1))
                echo "DIFFERS  $label: $got rows, Neo4j gave $want"
            fi
        fi
        if [[ " ${flags[*]-} " == *" --allow-"* ]]; then
            shell < "$cases/fixture.cypher" >/dev/null 2>&1 || true
        fi
    done
}

suite tests/neo4j examples/movies.schema.json
suite tests/shop examples/shop.schema.json
echo "Memgraph: $ran cases, $same ran with the same row count, $differ differed, $rejected rejected by Memgraph, $unsupported the compiler says Memgraph cannot do"
