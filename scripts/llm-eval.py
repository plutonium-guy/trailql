#!/usr/bin/env python3
"""Ask a model the same questions in Trail and in Cypher, run both on Neo4j,
and count how often the rows match a reference query.

    scripts/neo4j-test.sh            # leaves the test container running
    scripts/llm-eval.py [model]      # model as accepted by `claude --model`
                                     # 34 questions over two schemas
    scripts/neo4j-test.sh --down

Needs the `claude` command. Each arm gets the same schema and one chance to
repair a rejected query: Trail from the compiler's errors, Cypher from the
database's. Rows are compared without regard to order or column names.
"""
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TRAIL = ROOT / "target/debug/trail"
CONTAINER = "trail-neo4j-test"
MODEL = sys.argv[1] if len(sys.argv) > 1 else "haiku"

# (question, reference Cypher)
MOVIES = [
    ("Titles of movies released after 1994.",
     "MATCH (m:Movie) WHERE m.released > 1994 RETURN m.title"),
    ("Names of the people who acted in the movie titled Apollo 13.",
     "MATCH (p:Person)-[:ACTED_IN]->(:Movie {title: 'Apollo 13'}) RETURN p.name"),
    ("For each movie: its title, then the name of its director.",
     "MATCH (d:Person)-[:DIRECTED]->(m:Movie) RETURN m.title, d.name"),
    ("For each person who acted in at least one movie: their name, then how many movies they acted in.",
     "MATCH (p:Person)-[:ACTED_IN]->(m:Movie) RETURN p.name, count(m)"),
    ("Names, without duplicates, of the people who directed a movie that Tom Hanks acted in.",
     "MATCH (:Person {name: 'Tom Hanks'})-[:ACTED_IN]->(m)<-[:DIRECTED]-(d) RETURN DISTINCT d.name"),
    ("Names, without duplicates, of the people who acted in a movie together with Tom Hanks. Do not include Tom Hanks.",
     "MATCH (t:Person {name: 'Tom Hanks'})-[:ACTED_IN]->(m)<-[:ACTED_IN]-(c) RETURN DISTINCT c.name"),
    ("Names of the people who have not acted in any movie.",
     "MATCH (p:Person) WHERE NOT (p)-[:ACTED_IN]->() RETURN p.name"),
    ("For each genre: its name, then the number of movies in it.",
     "MATCH (m:Movie)-[:IN_GENRE]->(g:Genre) RETURN g.name, count(m)"),
    ("Names of the people who follow someone who follows Tom Hanks.",
     "MATCH (a:Person)-[:FOLLOWS]->(:Person)-[:FOLLOWS]->(:Person {name: 'Tom Hanks'}) RETURN a.name"),
    ("One number: the length of the shortest chain of FOLLOWS relationships, in either direction, between Gary Sinise and Ron Howard.",
     "MATCH p = shortestPath((a:Person {name: 'Gary Sinise'})-[:FOLLOWS*]-(b:Person {name: 'Ron Howard'})) RETURN length(p)"),
    ("For every person, including those who directed nothing: their name, then the number of movies they directed.",
     "MATCH (p:Person) OPTIONAL MATCH (p)-[:DIRECTED]->(m) RETURN p.name, count(m)"),
    ("For each movie with more than one actor: its title, then its number of actors.",
     "MATCH (p)-[:ACTED_IN]->(m:Movie) WITH m, count(p) AS n WHERE n > 1 RETURN m.title, n"),
    ("Names of the people who acted in at least one Romance movie and also in at least one Drama movie.",
     "MATCH (p:Person) WHERE (p)-[:ACTED_IN]->()-[:IN_GENRE]->(:Genre {name: 'Romance'}) AND (p)-[:ACTED_IN]->()-[:IN_GENRE]->(:Genre {name: 'Drama'}) RETURN p.name"),
    ("The name of the person who was born earliest.",
     "MATCH (p:Person) RETURN p.name ORDER BY p.born LIMIT 1"),
    ("Names, without duplicates, of the people born from 1950 to 1959 who acted in a Drama movie.",
     "MATCH (p:Person)-[:ACTED_IN]->()-[:IN_GENRE]->(:Genre {name: 'Drama'}) WHERE p.born >= 1950 AND p.born <= 1959 RETURN DISTINCT p.name"),
    ("Pairs of people who acted together in more than one movie. Each pair once, as three columns: the name that sorts first alphabetically, the other name, the number of movies they share.",
     "MATCH (a:Person)-[:ACTED_IN]->(m)<-[:ACTED_IN]-(b:Person) WHERE a.name < b.name WITH a, b, count(m) AS n WHERE n > 1 RETURN a.name, b.name, n"),
    ("For each movie directed by Robert Zemeckis in which Tom Hanks acted: the title, then the list of roles Tom Hanks played in it.",
     "MATCH (:Person {name: 'Robert Zemeckis'})-[:DIRECTED]->(m)<-[r:ACTED_IN]-(:Person {name: 'Tom Hanks'}) RETURN m.title, r.roles"),
    ("For each director: their name, then the average release year of the movies they directed.",
     "MATCH (d:Person)-[:DIRECTED]->(m:Movie) RETURN d.name, avg(m.released)"),
]


SHOP = [
    ("Names of the customers whose city is Berlin.",
     "MATCH (c:Customer {city: 'Berlin'}) RETURN c.name"),
    ("For each order: its id, then its total value (quantity times product price, summed over its lines).",
     "MATCH (o:Order)-[l:CONTAINS]->(p) RETURN o.id, sum(l.quantity * p.price)"),
    ("Names of the products that are not in any order.",
     "MATCH (p:Product) WHERE NOT (:Order)-[:CONTAINS]->(p) RETURN p.name"),
    ("For each customer who placed at least one order: their name, then their number of orders.",
     "MATCH (c:Customer)-[:PLACED]->(o) RETURN c.name, count(o)"),
    ("Names of the products supplied by a supplier whose country is SE.",
     "MATCH (p:Product)-[:SUPPLIED_BY]->(:Supplier {country: 'SE'}) RETURN p.name"),
    ("Names of the customers that the customer named Ana referred.",
     "MATCH (:Customer {name: 'Ana'})-[:REFERRED]->(c) RETURN c.name"),
    ("Name of the customer who referred the customer named Eli.",
     "MATCH (c)-[:REFERRED]->(:Customer {name: 'Eli'}) RETURN c.name"),
    ("For each product that has at least one review: its name, then its average rating.",
     "MATCH (r:Review)-[:ABOUT]->(p:Product) RETURN p.name, avg(r.rating)"),
    ("Names of the products whose category is a direct subcategory of the category named Electronics.",
     "MATCH (p:Product)-[:IN_CATEGORY]->()-[:SUBCATEGORY_OF]->(:Category {name: 'Electronics'}) RETURN p.name"),
    ("Names, without duplicates, of the customers who placed an order containing a product supplied by the supplier named Acme.",
     "MATCH (c:Customer)-[:PLACED]->()-[:CONTAINS]->()-[:SUPPLIED_BY]->(:Supplier {name: 'Acme'}) RETURN DISTINCT c.name"),
    ("For each supplier: its name, then the number of products it supplies.",
     "MATCH (p:Product)-[:SUPPLIED_BY]->(s:Supplier) RETURN s.name, count(p)"),
    ("Names, without duplicates, of the customers who wrote a review with a rating below 3.",
     "MATCH (c:Customer)-[:WROTE]->(r:Review) WHERE r.rating < 3 RETURN DISTINCT c.name"),
    ("For each warehouse: its city, then the total number of units it stocks across all products.",
     "MATCH (w:Warehouse)-[s:STOCKS]->() RETURN w.city, sum(s.units)"),
    ("Names of the customers who have placed no orders.",
     "MATCH (c:Customer) WHERE NOT (c)-[:PLACED]->() RETURN c.name"),
    ("Names of the products that were ordered by more than one distinct customer.",
     "MATCH (c:Customer)-[:PLACED]->()-[:CONTAINS]->(p:Product) WITH p, count(DISTINCT c) AS n WHERE n > 1 RETURN p.name"),
    ("Names of the customers who were referred by a customer that the customer named Ana referred.",
     "MATCH (:Customer {name: 'Ana'})-[:REFERRED]->()-[:REFERRED]->(c) RETURN c.name"),
]

# name: (schema file, fixture, questions)
SUITES = {
    "movies": ("examples/movies.schema.json", "tests/neo4j/fixture.cypher", MOVIES),
    "shop": ("examples/shop.schema.json", "tests/shop/fixture.cypher", SHOP),
}
SCHEMA = None
GUIDE = CYPHER_SYSTEM = ""


def sh(args, stdin=None):
    return subprocess.run(args, input=stdin, capture_output=True, text=True)


def ask(system, prompt):
    done = sh(["claude", "-p", "--model", MODEL, "--system-prompt", system, "--tools", "",
               "--disable-slash-commands", "--strict-mcp-config", "--setting-sources", ""],
              stdin=prompt)
    lines = [l for l in done.stdout.strip().splitlines() if not l.startswith("```")]
    return "\n".join(lines).strip()


def run(cypher):
    """Rows as a sorted list, or an error string."""
    done = sh(["docker", "exec", "-i", CONTAINER, "cypher-shell", "--format", "plain"],
              stdin=cypher.rstrip().rstrip(";") + ";")
    if done.returncode != 0:
        return None, done.stderr.strip()
    return sorted(done.stdout.strip().splitlines()[1:]), None


ONLY = ("\n\nWrite names and numbers from the question into the query as literals, not parameters."
        "\nReply with the query only: no explanation, no code fence.")


def trail_arm(question):
    """Returns (rows or None, attempts used, last query, first rejection)."""
    prompt = f"Write a Trail query for: {question}{ONLY}"
    first = None
    for attempt in (1, 2):
        query = ask(GUIDE, prompt)
        done = sh([str(TRAIL), "compile", "--json", "-s", str(SCHEMA)], stdin=query)
        report = json.loads(done.stdout)
        if report["ok"]:
            rows, error = run(report["cypher"])
            if rows is not None:
                return rows, attempt, query, first
            feedback = f"The database rejected it: {error}"
        else:
            feedback = "The compiler rejected it:\n" + json.dumps(report["errors"], indent=1)
        first = first or f"{query}\n{feedback}"
        prompt = (f"Write a Trail query for: {question}\n\nYour last attempt was:\n{query}\n\n"
                  f"{feedback}\n\nSend the corrected query.{ONLY}")
    return None, 2, query, first


def cypher_arm(question):
    prompt = f"Write a Cypher query for: {question}{ONLY}"
    first = None
    for attempt in (1, 2):
        query = ask(CYPHER_SYSTEM, prompt)
        rows, error = run(query)
        if rows is not None:
            return rows, attempt, query, first
        first = first or f"{query}\n{error}"
        prompt = (f"Write a Cypher query for: {question}\n\nYour last attempt was:\n{query}\n\n"
                  f"The database rejected it: {error}\n\nSend the corrected query.{ONLY}")
    return None, 2, query, first


def judge(item):
    question, reference = item
    want, error = run(reference)
    assert want is not None, (reference, error)
    out = {"question": question, "want": want}
    for name, arm in (("trail", trail_arm), ("cypher", cypher_arm)):
        rows, attempts, query, first = arm(question)
        out[name] = {"right": rows == want, "ran": rows is not None, "attempts": attempts,
                     "query": query, "rows": rows, "first": first}
    return out


results = []
for suite, (schema, fixture, questions) in SUITES.items():
    SCHEMA = ROOT / schema
    GUIDE = sh([str(TRAIL), "prompt", "-s", str(SCHEMA)]).stdout
    CYPHER_SYSTEM = ("You write graph queries in Cypher for Neo4j 5.\n"
                     + GUIDE[GUIDE.index("\nSchema\n"):])
    loaded = sh(["docker", "exec", "-i", CONTAINER, "cypher-shell"],
                stdin=(ROOT / fixture).read_text())
    assert loaded.returncode == 0, loaded.stderr
    with ThreadPoolExecutor(6) as pool:
        batch = list(pool.map(judge, questions))
    for r in batch:
        r["suite"] = suite
    results += batch

print(f"model: {MODEL}, questions: {len(results)}\n")
for suite in list(SUITES) + ["all"]:
    part = [r for r in results if suite in ("all", r["suite"])]
    for name in ("trail", "cypher"):
        first = sum(r[name]["right"] and r[name]["attempts"] == 1 for r in part)
        final = sum(r[name]["right"] for r in part)
        print(f"{suite:7} {name:7} right first try {first:2}/{len(part)}"
              f"   right after one repair {final:2}/{len(part)}")
print()
for i, r in enumerate(results, 1):
    for name in ("trail", "cypher"):
        if not r[name]["right"]:
            print(f"--- {i}. {name} wrong: {r['question']}")
            print(r[name]["query"])
            print(f"got  {r[name]['rows']}\nwant {r['want']}\n")
        if r[name]["first"]:
            print(f"--- {i}. {name} first attempt rejected: {r['question']}")
            print(r[name]["first"] + "\n")
