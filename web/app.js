import init, { trail_to_cypher, cypher_to_trail, format_trail, version } from "./pkg/trail_wasm.js";

const $ = (id) => document.getElementById(id);
const panes = {
  trail: { box: $("trail"), lines: $("trail-lines"), problems: $("trail-problems"), role: $("trail-role") },
  cypher: { box: $("cypher"), lines: $("cypher-lines"), problems: $("cypher-problems"), role: $("cypher-role") },
};
const other = (side) => (side === "trail" ? "cypher" : "trail");

const MOVIES = `{
  "nodes": {
    "Person": { "name": "string", "born": "int" },
    "Movie": { "title": "string", "released": "int", "tagline": "string" },
    "Genre": { "name": "string" }
  },
  "edges": [
    { "type": "ACTED_IN", "from": "Person", "to": "Movie", "props": { "roles": "list" } },
    { "type": "DIRECTED", "from": "Person", "to": "Movie" },
    { "type": "IN_GENRE", "from": "Movie", "to": "Genre" },
    { "type": "FOLLOWS", "from": "Person", "to": "Person" }
  ]
}`;

const EXAMPLES = [
  {
    name: "Trail: who directed films an actor played in",
    side: "trail",
    schema: MOVIES,
    text: `from actor: Person {name: $name}
join actor ACTED_IN film DIRECTED director
where film.released >= 1990
select director.name as director, count(film) as films
having films >= 2
order by films desc
limit 10`,
  },
  {
    name: "Trail: written in SQL order",
    side: "trail",
    schema: MOVIES,
    text: `select g.name, count(m) as movies
from m: Movie
join m IN_GENRE g
where m.released between 1990 and 1999
group by g.name
order by movies desc`,
  },
  {
    name: "Trail: people with no films, and who they follow",
    side: "trail",
    schema: MOVIES,
    text: `from p: Person
where not exists(join p ACTED_IN _)
select p.name, collect(join p out FOLLOWS f select f.name) as follows`,
  },
  {
    name: "Trail: add a person and a role (changes data)",
    side: "trail",
    schema: MOVIES,
    allow: ["write"],
    text: `from m: Movie {title: "The Matrix"}
merge p: Person {name: "Carrie-Anne Moss"}
  on create set p.born = 1967
merge link p ACTED_IN m {roles: ["Trinity"]}
select p.name, m.title`,
  },
  {
    name: "Cypher: co-actors of an actor",
    side: "cypher",
    text: `MATCH (a:Person {name: $name})-[:ACTED_IN]->(m:Movie)<-[:ACTED_IN]-(co:Person)
WHERE m.released > 1995
RETURN co.name AS coActor, collect(m.title) AS films
ORDER BY size(films) DESC
LIMIT 5`,
  },
  {
    name: "Cypher: shortest chain of follows",
    side: "cypher",
    text: `MATCH p = shortestPath((a:Person {name: $from})-[:FOLLOWS*..6]-(b:Person {name: $to}))
RETURN length(p) AS steps, [n IN nodes(p) | n.name] AS names`,
  },
  {
    name: "Cypher: optional patterns that match as one",
    side: "cypher",
    text: `MATCH (p:Person)
OPTIONAL MATCH (p)-[:ACTED_IN]->(m), (p)-[:DIRECTED]->(d)
RETURN p.name, m.title, d.title`,
  },
  {
    name: "Cypher: one that Trail refuses, with the reason",
    side: "cypher",
    text: `MATCH p = SHORTEST 3 (a:Person {name: $from})-[:FOLLOWS]-+(b:Person {name: $to})
RETURN length(p) AS steps`,
  },
  {
    name: "Cypher: optional chain and a quantified path",
    side: "cypher",
    text: `MATCH (p:Person {name: $name})
OPTIONAL MATCH (p)-[:ACTED_IN]->(m)<-[:DIRECTED]-(d)
MATCH (p) ((x)-[:FOLLOWS]->(y) WHERE y.born >= x.born){1,3} (q)
RETURN p.name, d.name, q.name`,
  },
];

let source = "trail";

function gutter(side, badLines = []) {
  const { box, lines } = panes[side];
  const count = box.value.split("\n").length;
  lines.innerHTML = Array.from({ length: count }, (_, i) =>
    badLines.includes(i + 1) ? `<span class="bad">${i + 1}</span>` : `${i + 1}`
  ).join("\n");
  box.style.height = "auto";
  box.style.height = `${box.scrollHeight}px`;
}

function jump(side, line, column) {
  const { box } = panes[side];
  const rows = box.value.split("\n");
  const at = rows.slice(0, line - 1).reduce((n, row) => n + row.length + 1, 0) + column - 1;
  box.focus();
  box.setSelectionRange(at, Math.min(at + 1, box.value.length));
}

function showProblems(side, errors) {
  const list = panes[side].problems;
  list.replaceChildren(
    ...errors.map((e) => {
      const li = document.createElement("li");
      const where = document.createElement("button");
      where.type = "button";
      where.textContent = `line ${e.line}:${e.column}`;
      where.title = "Go to this place in the query";
      where.addEventListener("click", () => jump(side, e.line, e.column));
      li.append(where, `${e.message} (${e.code})`);
      if (e.hint) {
        const hint = document.createElement("span");
        hint.className = "hint";
        hint.textContent = e.hint;
        li.append(hint);
      }
      return li;
    })
  );
}

function convert() {
  const target = other(source);
  const text = panes[source].box.value;
  panes[source].role.textContent = "you type here";
  $("blaze").classList.toggle("to-trail", target === "trail");
  $("schema-error").textContent = "";
  for (const side of ["trail", "cypher"]) {
    panes[side].box.closest(".pane").classList.remove("stale");
  }
  showProblems(target, []);

  if (!text.trim()) {
    panes[target].box.value = "";
    panes[target].role.textContent = "";
    showProblems(source, []);
    gutter(source);
    gutter(target);
    return;
  }

  const report = JSON.parse(
    source === "trail"
      ? trail_to_cypher(
          text,
          $("schema").value,
          $("allow-write").checked,
          $("allow-call").checked,
          $("allow-load").checked,
          $("allow-schema").checked
        )
      : cypher_to_trail(text)
  );

  if (report.ok) {
    panes[target].box.value = report.output;
    panes[target].role.textContent = "converted";
    showProblems(source, []);
    gutter(source);
  } else {
    // Keep the last good result on show, dimmed, so the page does not jump.
    panes[target].box.closest(".pane").classList.add("stale");
    const errors = report.errors ?? [];
    panes[target].role.textContent = errors.length
      ? `not updated: fix ${errors.length === 1 ? "the problem" : `${errors.length} problems`} on the other side`
      : "not updated: the schema needs fixing";
    showProblems(source, errors);
    gutter(source, errors.map((e) => e.line));
    if (report.schema_error) {
      $("schema-error").textContent = `Schema not usable: ${report.schema_error}`;
      $("schema-box").open = true;
    }
  }
  gutter(target);
  $("schema-state").textContent = $("schema").value.trim() ? "(in use)" : "(none)";
}

function load(example) {
  source = example.side;
  panes[example.side].box.value = example.text;
  if (example.schema !== undefined) $("schema").value = example.schema;
  for (const kind of ["write", "call", "load", "schema"]) {
    if (example.side === "trail") $(`allow-${kind}`).checked = (example.allow ?? []).includes(kind);
  }
  convert();
}

function copy(button) {
  const text = panes[button.dataset.copy].box.value;
  navigator.clipboard.writeText(text).then(() => {
    button.textContent = "Copied";
    setTimeout(() => (button.textContent = "Copy"), 1200);
  });
}

await init();

for (const side of ["trail", "cypher"]) {
  panes[side].box.addEventListener("input", () => {
    source = side;
    convert();
  });
  // Tab indents instead of leaving the editor; Escape then Tab still leaves.
  panes[side].box.addEventListener("keydown", (event) => {
    if (event.key !== "Tab" || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    event.target.setRangeText("  ", event.target.selectionStart, event.target.selectionEnd, "end");
    event.target.dispatchEvent(new Event("input"));
  });
}
for (const id of ["schema", "allow-write", "allow-call", "allow-load", "allow-schema"]) {
  $(id).addEventListener("input", () => {
    if (source === "trail") convert();
  });
}
$("tidy").addEventListener("click", () => {
  const report = JSON.parse(format_trail(panes.trail.box.value));
  if (report.ok) {
    panes.trail.box.value = report.output;
    if (source === "trail") convert();
    else gutter("trail");
  } else {
    showProblems("trail", report.errors);
  }
});
document.querySelectorAll(".copy").forEach((b) => b.addEventListener("click", () => copy(b)));

const picker = $("example");
EXAMPLES.forEach((example, i) => picker.add(new Option(example.name, i)));
picker.addEventListener("change", () => load(EXAMPLES[picker.value]));
$("version").textContent = `Trail ${version()}.`;
load(EXAMPLES[0]);
