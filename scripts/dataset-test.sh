#!/usr/bin/env bash
# Load two public datasets into Neo4j through Trail itself, build the schema
# file with `trail schema`, then answer a set of questions twice: in Trail,
# and in plain Python over the downloaded files. The two must agree, and so
# must each query after a round trip through `trail from-cypher`.
#
#   scripts/dataset-test.sh          flights (OpenFlights) and northwind
#   scripts/dataset-test.sh flights  one of them
#   scripts/dataset-test.sh --down   remove the container
#
# Needs Docker, curl and python3. The data is downloaded to target/datasets
# and is not part of this repository.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME=trail-data-test
PORT=17474
export NEO4J_PASSWORD=trail-test-pw
CACHE=target/datasets

if [[ "${1:-}" == "--down" ]]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    exit 0
fi

fetch() { # dataset, base url, files...
    local dir="$CACHE/$1" base="$2"; shift 2
    mkdir -p "$dir"
    for file in "$@"; do
        [[ -s "$dir/$file" ]] || curl -fsSL --retry 3 -m 300 -o "$dir/$file" "$base/$file"
    done
}

shell() { docker exec -i "$NAME" cypher-shell -u neo4j -p "$NEO4J_PASSWORD" --format plain "$@"; }

cargo build --quiet
failed=0
for set in ${@:-flights northwind}; do
    case "$set" in
        flights) fetch flights https://raw.githubusercontent.com/jpatokal/openflights/master/data \
                     airports.dat routes.dat ;;
        northwind) fetch northwind https://raw.githubusercontent.com/neo4j-contrib/northwind-neo4j/master/data \
                     categories.csv suppliers.csv products.csv customers.csv employees.csv orders.csv order-details.csv ;;
        *) echo "unknown dataset: $set" >&2; exit 2 ;;
    esac

    # A fresh database each time, so the schema read back is this dataset's.
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" -p "127.0.0.1:$PORT:7474" \
        -e "NEO4J_AUTH=neo4j/$NEO4J_PASSWORD" neo4j:5-community >/dev/null
    for _ in $(seq 60); do shell "RETURN 1" >/dev/null 2>&1 && break; sleep 2; done
    shell "RETURN 1" >/dev/null || { echo "Neo4j did not become ready" >&2; exit 2; }
    for file in "$CACHE/$set"/*; do
        docker cp "$file" "$NAME:/var/lib/neo4j/import/" >/dev/null
    done

    for step in "tests/datasets/$set"/[0-9]*.trail; do
        cypher="$(./target/debug/trail compile "$step" --allow-all)"
        echo "$cypher;" | shell >/dev/null
    done

    # The schema comes from the database; only the names of the ends of a
    # relationship between like nodes are added by hand.
    schema="$CACHE/$set.schema.json"
    ./target/debug/trail schema --url "http://localhost:$PORT" 2>/dev/null |
        python3 -c '
import json, sys
schema, roles = json.load(sys.stdin), json.load(open(sys.argv[1]))
for edge in schema["edges"]:
    if edge["type"] in roles:
        edge["roles"] = dict(zip(("from", "to"), roles[edge["type"]]))
json.dump(schema, sys.stdout, indent=2)' "tests/datasets/$set/roles.json" > "$schema"

    echo "## $set"
    python3 "tests/datasets/$set/check.py" "$CACHE/$set" "$schema" || failed=1
done
exit $failed
