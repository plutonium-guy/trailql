#!/usr/bin/env python3
"""Writes corp.fixture.cypher from the hand-written tables below.

Node rows are `var | value | value ...` in the property order of corp.schema.json.
Edge rows are `from to | prop | prop ...`, several per line separated by `;`.
Every row is checked against the schema while generating.
Run: python3 eval/gen_fixture.py
"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMA = json.load(open(os.path.join(HERE, "corp.schema.json")))

label_of = {}   # var -> label
node_lines = []
edge_lines = []
edge_seen = set()


def lit(value, typ):
    value = value.strip()
    if typ == "int":
        return str(int(value))
    if typ == "float":
        return repr(float(value))
    if typ == "bool":
        assert value in ("true", "false"), value
        return value
    if typ == "list<string>":
        return "[" + ", ".join(json.dumps(v.strip()) for v in value.split(",")) + "]"
    assert typ == "string", typ
    return json.dumps(value, ensure_ascii=False)


def N(label, rows):
    props = SCHEMA["nodes"][label]
    for row in rows.strip().splitlines():
        cells = [c.strip() for c in row.split(" | ")]
        var, values = cells[0], cells[1:]
        assert var not in label_of, var
        assert len(values) == len(props), (label, row)
        if label == "Employee" and values[2] == "~":
            values[2] = values[1].lower().replace(" ", ".") + "@corvid.example"
        body = ", ".join(f"{k}: {lit(v, t)}" for (k, t), v in zip(props.items(), values))
        label_of[var] = label
        node_lines.append(f"  ({var}:{label} {{{body}}})")


def R(rel, rows):
    for row in rows.replace("\n", ";").split(";"):
        row = row.strip()
        if not row:
            continue
        cells = [c.strip() for c in row.split(" | ")]
        a, b = cells[0].split()
        values = cells[1:]
        match = [e for e in SCHEMA["edges"]
                 if e["type"] == rel and e["from"] == label_of[a] and e["to"] == label_of[b]]
        assert len(match) == 1, (rel, label_of[a], label_of[b])
        props = match[0].get("props", {})
        assert len(values) == len(props), (rel, row)
        assert (rel, a, b) not in edge_seen, (rel, a, b)
        edge_seen.add((rel, a, b))
        body = ", ".join(f"{k}: {lit(v, t)}" for (k, t), v in zip(props.items(), values))
        edge_lines.append(f"  ({a})-[:{rel}{' {' + body + '}' if body else ''}]->({b})")


# ---------------------------------------------------------------- people & org
N("Employee", """
e1 | 101 | Maria Santos | ~ | 2012-03-01 | 240000 | Chief Executive Officer | true
e2 | 102 | Daniel Okafor | ~ | 2013-06-10 | 210000 | Chief Technology Officer | true
e3 | 103 | Priya Raman | ~ | 2014-09-15 | 175000 | Director of Platform Engineering | true
e4 | 104 | Tomas Lindqvist | ~ | 2015-02-02 | 172000 | Director of Product Engineering | true
e5 | 105 | Hannah Becker | ~ | 2016-05-23 | 150000 | SRE Manager | true
e6 | 106 | Kenji Watanabe | ~ | 2015-11-09 | 165000 | Staff Engineer | true
e7 | 107 | Lucia Ferrari | ~ | 2018-03-01 | 140000 | Senior Software Engineer | true
e8 | 108 | Omar Haddad | ~ | 2021-07-01 | 118000 | Software Engineer | true
e9 | 109 | Sofia Novak | ~ | 2019-08-19 | 128000 | Site Reliability Engineer | true
e10 | 110 | Ethan Brooks | ~ | 2022-04-11 | 122000 | Site Reliability Engineer | true
e11 | 111 | Aisha Khan | ~ | 2017-10-02 | 142000 | Senior Software Engineer | true
e12 | 112 | Marco Silva | ~ | 2021-09-01 | 115000 | Software Engineer | true
e13 | 113 | Yuki Tanaka | ~ | 2019-01-14 | 112000 | Mobile Engineer | true
e14 | 114 | Grace Liu | ~ | 2020-05-04 | 108000 | Product Designer | true
e15 | 115 | Noah Fischer | ~ | 2023-09-04 | 88000 | Junior Software Engineer | true
e16 | 116 | Victor Dumont | ~ | 2014-01-20 | 200000 | VP of Sales | true
e17 | 117 | Elena Petrova | ~ | 2016-08-08 | 98000 | Account Executive | true
e18 | 118 | James Carter | ~ | 2019-03-25 | 95000 | Account Executive | true
e19 | 119 | Fatima Zahra | ~ | 2018-11-12 | 97000 | Account Executive | true
e20 | 120 | Leo Martins | ~ | 2023-01-16 | 62000 | Sales Development Representative | false
e21 | 121 | Nina Kowalski | ~ | 2017-04-03 | 105000 | Support Manager | true
e22 | 122 | Ravi Menon | ~ | 2020-09-21 | 72000 | Support Engineer | true
e23 | 123 | Chloe Dubois | ~ | 2021-02-15 | 70000 | Support Engineer | true
e24 | 124 | Samuel Adeyemi | ~ | 2023-05-08 | 74000 | Support Engineer | true
e25 | 125 | Ingrid Solberg | ~ | 2013-10-01 | 205000 | Chief Financial Officer | true
e26 | 126 | Paulo Costa | ~ | 2015-07-13 | 130000 | Financial Controller | true
e27 | 127 | Mei Chen | ~ | 2020-01-06 | 78000 | Accountant | true
e28 | 128 | Dmitri Volkov | ~ | 2016-02-29 | 110000 | Procurement Manager | true
e29 | 129 | Amara Nwosu | ~ | 2023-10-02 | 68000 | Buyer | true
e30 | 130 | Julia Hoffmann | ~ | 2014-06-16 | 180000 | VP of People | true
e31 | 131 | Carlos Mendez | ~ | 2019-05-20 | 76000 | Recruiter | true
e32 | 132 | Sarah Goldberg | ~ | 2018-09-10 | 82000 | HR Business Partner | true
e33 | 133 | Henrik Larsen | ~ | 2017-07-01 | 90000 | Facilities Manager | true
e34 | 134 | Bianca Rossi | ~ | 2024-03-18 | 54000 | Office Coordinator | true
e35 | 135 | Tariq Aziz | ~ | 2020-06-15 | 126000 | Data Engineer | true
e36 | 136 | Olivia Grant | ~ | 2018-04-23 | 135000 | Product Manager | true
e37 | 137 | Felix Braun | ~ | 2023-02-13 | 104000 | Mobile Engineer | true
e38 | 138 | Zanele Dlamini | ~ | 2020-10-19 | 96000 | QA Engineer | false
e39 | 139 | Arjun Patel | ~ | 2023-01-09 | 138000 | Security Engineer | true
""")
R("REPORTS_TO", """
e2 e1; e16 e1; e25 e1; e30 e1
e3 e2; e4 e2
e5 e3; e6 e3; e7 e3
e8 e6; e35 e6
e9 e5; e10 e5; e39 e5
e11 e4; e12 e4; e13 e4; e14 e4; e36 e4; e38 e4
e15 e11; e37 e11
e17 e16; e18 e16; e19 e16; e21 e16; e20 e17
e22 e21; e23 e21; e24 e21
e26 e25; e28 e25; e27 e26; e29 e28
e31 e30; e32 e30; e33 e30; e34 e33
""")
R("MENTORS", """
e6 e8 | 2022-04-01; e6 e35 | 2023-01-15; e7 e15 | 2023-09-10; e11 e15 | 2024-01-10
e11 e37 | 2023-05-05; e5 e10 | 2022-11-11; e9 e10 | 2024-03-03; e17 e20 | 2023-02-02; e3 e5 | 2021-06-01
""")

N("Department", """
d_exec | EXEC | Executive Office | 900000
d_eng | ENG | Engineering | 5200000
d_plat | PLAT | Platform Engineering | 1800000
d_prod | PROD | Product Engineering | 2100000
d_sre | SRE | Site Reliability | 700000
d_sal | SAL | Sales | 2400000
d_sup | SUP | Customer Support | 800000
d_fin | FIN | Finance | 950000
d_prc | PRC | Procurement | 400000
d_hr | HR | People | 600000
d_fac | FAC | Facilities | 350000
""")
R("PART_OF", "d_plat d_eng; d_prod d_eng; d_sre d_plat; d_sup d_sal; d_prc d_fin; d_fac d_hr")
R("HEADED_BY", """
d_exec e1; d_eng e2; d_plat e3; d_prod e4; d_sre e5; d_sal e16; d_sup e21; d_fin e25; d_prc e28; d_hr e30; d_fac e33
""")
R("WORKS_IN", """
e1 d_exec; e2 d_eng
e3 d_plat; e6 d_plat; e7 d_plat; e8 d_plat; e35 d_plat
e5 d_sre; e9 d_sre; e10 d_sre; e39 d_sre
e4 d_prod; e11 d_prod; e12 d_prod; e13 d_prod; e14 d_prod; e15 d_prod; e36 d_prod; e37 d_prod; e38 d_prod
e16 d_sal; e17 d_sal; e18 d_sal; e19 d_sal; e20 d_sal
e21 d_sup; e22 d_sup; e23 d_sup; e24 d_sup
e25 d_fin; e26 d_fin; e27 d_fin
e28 d_prc; e29 d_prc
e30 d_hr; e31 d_hr; e32 d_hr
e33 d_fac; e34 d_fac
""")

N("Team", """
t_core | Core Platform | 2016-01-11 | shared infrastructure and identity
t_data | Data Pipeline | 2020-06-01 | event ingestion and search
t_sre | Reliability | 2017-03-06 | uptime and incident response
t_web | Web Experience | 2017-10-02 | customer-facing web apps
t_mob | Mobile | 2021-03-22 | iOS and Android apps
t_pay | Payments | 2019-04-01 | billing and notifications
t_ent | Enterprise Sales | 2016-08-08 | large accounts
t_mid | Mid-Market Sales | 2018-11-12 | regional accounts
t_help | Helpdesk | 2017-04-03 | customer tickets
""")
R("PART_OF", """
t_core d_plat; t_data d_plat; t_sre d_sre; t_web d_prod; t_mob d_prod; t_pay d_prod
t_ent d_sal; t_mid d_sal; t_help d_sup
""")
R("LEADS", "e6 t_core; e7 t_data; e5 t_sre; e11 t_web; e13 t_mob; e36 t_pay; e17 t_ent; e19 t_mid; e21 t_help")
R("MEMBER_OF", """
e6 t_core | 2016-01-11 | 100; e7 t_core | 2018-03-01 | 40; e8 t_core | 2021-07-01 | 80; e35 t_core | 2022-01-10 | 30
e7 t_data | 2020-06-01 | 60; e35 t_data | 2020-06-15 | 70; e8 t_data | 2023-04-01 | 20
e9 t_sre | 2019-08-19 | 100; e10 t_sre | 2022-04-11 | 100; e39 t_sre | 2023-01-09 | 100
e11 t_web | 2017-10-02 | 100; e12 t_web | 2021-09-01 | 60; e15 t_web | 2023-09-04 | 100; e14 t_web | 2020-05-04 | 50
e13 t_mob | 2021-03-22 | 100; e37 t_mob | 2023-02-13 | 70; e14 t_mob | 2021-04-05 | 50; e38 t_mob | 2021-06-01 | 100
e36 t_pay | 2019-04-01 | 100; e12 t_pay | 2023-03-01 | 40; e37 t_pay | 2023-08-01 | 30
e17 t_ent | 2016-08-08 | 100; e18 t_ent | 2019-03-25 | 100; e20 t_ent | 2023-01-16 | 50
e19 t_mid | 2018-11-12 | 100; e20 t_mid | 2023-06-01 | 50
e22 t_help | 2020-09-21 | 100; e23 t_help | 2021-02-15 | 100; e24 t_help | 2023-05-08 | 100
""")

N("Office", """
o_lis | Lisbon | PT | 120 | 2012
o_ber | Berlin | DE | 80 | 2016
o_tor | Toronto | CA | 60 | 2019
o_sin | Singapore | SG | 30 | 2022
""")
R("LOCATED_IN", """
e1 o_lis; e2 o_lis; e3 o_lis; e6 o_lis; e7 o_lis; e16 o_lis; e17 o_lis; e25 o_lis; e26 o_lis; e27 o_lis
e30 o_lis; e31 o_lis; e33 o_lis; e34 o_lis; e36 o_lis
e4 o_ber; e5 o_ber; e11 o_ber; e12 o_ber; e13 o_ber; e14 o_ber; e15 o_ber; e37 o_ber; e38 o_ber; e28 o_ber; e29 o_ber
e8 o_tor; e9 o_tor; e10 o_tor; e39 o_tor; e18 o_tor; e21 o_tor; e22 o_tor; e23 o_tor; e32 o_tor
e19 o_sin; e20 o_sin; e24 o_sin; e35 o_sin
""")

N("JobRole", """
jr_se | Software Engineer | 3
jr_sse | Senior Software Engineer | 4
jr_sre | Site Reliability Engineer | 4
jr_ae | Account Executive | 3
jr_sup | Support Engineer | 2
jr_de | Data Engineer | 3
""")
N("Skill", """
sk_py | Python | programming
sk_go | Go | programming
sk_k8s | Kubernetes | infrastructure
sk_tf | Terraform | infrastructure
sk_sql | SQL | data
sk_react | React | frontend
sk_swift | Swift | mobile
sk_neg | Negotiation | sales
sk_ir | Incident Response | operations
sk_tw | Technical Writing | communication
sk_fc | Forecasting | finance
""")
R("REQUIRES", """
jr_se sk_py | 2; jr_se sk_sql | 2
jr_sse sk_py | 4; jr_sse sk_go | 3; jr_sse sk_sql | 3
jr_sre sk_k8s | 4; jr_sre sk_ir | 3; jr_sre sk_tf | 3
jr_ae sk_neg | 3
jr_sup sk_tw | 2; jr_sup sk_sql | 1
jr_de sk_sql | 4; jr_de sk_py | 3
""")
R("HAS_SKILL", """
e3 sk_py | 4 | 12; e3 sk_k8s | 3 | 5
e5 sk_ir | 5 | 9; e5 sk_k8s | 4 | 7
e6 sk_go | 5 | 9; e6 sk_k8s | 4 | 6; e6 sk_py | 4 | 10; e6 sk_sql | 3 | 8
e7 sk_py | 5 | 8; e7 sk_sql | 4 | 8; e7 sk_go | 3 | 2
e8 sk_py | 3 | 3; e8 sk_go | 3 | 2
e35 sk_sql | 5 | 7; e35 sk_py | 4 | 6
e9 sk_k8s | 5 | 5; e9 sk_ir | 4 | 4; e9 sk_tf | 4 | 4
e10 sk_k8s | 3 | 2; e10 sk_ir | 3 | 2; e10 sk_py | 2 | 3
e39 sk_tf | 5 | 6; e39 sk_k8s | 4 | 5; e39 sk_ir | 2 | 1
e11 sk_react | 5 | 7; e11 sk_py | 3 | 5; e11 sk_sql | 3 | 4
e12 sk_react | 4 | 3; e12 sk_py | 2 | 2
e13 sk_swift | 5 | 6; e13 sk_react | 2 | 1
e15 sk_react | 2 | 1; e15 sk_py | 1 | 1
e37 sk_swift | 3 | 2; e37 sk_go | 2 | 1; e37 sk_py | 3 | 3
e17 sk_neg | 5 | 9; e18 sk_neg | 3 | 4; e19 sk_neg | 4 | 6; e20 sk_neg | 2 | 1
e22 sk_tw | 4 | 3; e22 sk_sql | 2 | 2; e23 sk_tw | 3 | 2; e24 sk_tw | 2 | 1; e24 sk_sql | 3 | 4
e26 sk_fc | 5 | 12; e27 sk_fc | 3 | 3; e27 sk_sql | 3 | 4
""")
N("Certification", """
ce_cka | Certified Kubernetes Administrator | CNCF | 3
ce_aws | AWS Solutions Architect | Amazon Web Services | 3
ce_pmp | Project Management Professional | PMI | 3
ce_cpa | Certified Public Accountant | AICPA | 1
ce_itil | ITIL Foundation | Axelos | 5
""")
R("HOLDS", """
e9 ce_cka | 2022-05-10; e39 ce_cka | 2023-02-01; e5 ce_cka | 2021-03-03
e6 ce_aws | 2021-09-15; e39 ce_aws | 2022-11-20
e36 ce_pmp | 2020-06-30; e33 ce_pmp | 2019-02-12
e26 ce_cpa | 2015-01-20; e27 ce_cpa | 2023-07-07
e21 ce_itil | 2019-04-04; e5 ce_itil | 2018-10-10
""")

N("LeaveRequest", """
lr1 | LR-2401 | 2024-07-01 | 10 | vacation | approved
lr2 | LR-2402 | 2024-08-12 | 5 | vacation | approved
lr3 | LR-2403 | 2024-09-02 | 3 | sick | approved
lr4 | LR-2404 | 2024-12-23 | 8 | vacation | pending
lr5 | LR-2405 | 2024-10-14 | 20 | parental | approved
lr7 | LR-2407 | 2025-01-13 | 5 | vacation | approved
lr8 | LR-2408 | 2025-02-03 | 4 | vacation | approved
""")
R("REQUESTED_BY", "lr1 e12; lr2 e9; lr3 e22; lr4 e15; lr5 e17; lr7 e4; lr8 e11")
R("APPROVED_BY", """
lr1 e4 | 2024-06-10; lr2 e5 | 2024-07-20; lr3 e21 | 2024-09-02; lr5 e16 | 2024-09-01
lr7 e2 | 2024-12-15; lr8 e4 | 2025-01-10
""")

N("PerformanceReview", """
rv1 | REV-01 | 2024-H1 | 5
rv2 | REV-02 | 2024-H1 | 3
rv3 | REV-03 | 2024-H1 | 4
rv4 | REV-04 | 2024-H1 | 4
rv5 | REV-05 | 2024-H1 | 2
rv6 | REV-06 | 2024-H2 | 4
rv7 | REV-07 | 2024-H2 | 5
rv8 | REV-08 | 2024-H2 | 3
""")
R("EVALUATES", "rv1 e11; rv2 e12; rv3 e4; rv4 e9; rv5 e10; rv6 e12; rv7 e5; rv8 e10")
R("WRITTEN_BY", "rv1 e4; rv2 e4; rv3 e2; rv4 e5; rv5 e5; rv6 e4; rv7 e3; rv8 e5")

N("JobOpening", """
jo1 | REQ-301 | Senior Backend Engineer | 2024-05-01 | open
jo2 | REQ-302 | Site Reliability Engineer II | 2024-06-15 | filled
jo3 | REQ-303 | Enterprise Account Executive | 2024-08-01 | open
jo4 | REQ-304 | Support Engineer, APAC | 2024-09-10 | open
""")
R("FOR_ROLE", "jo1 jr_sse; jo2 jr_sre; jo3 jr_ae; jo4 jr_sup")
N("Candidate", """
ca1 | Rahul Verma | referral | 8
ca2 | Anna Schmidt | linkedin | 5
ca3 | Diego Ramirez | careers_page | 3
ca4 | Lina Haddad | agency | 10
ca5 | Peter Novak | linkedin | 6
ca6 | Mona Lindgren | referral | 4
ca7 | Kofi Mensah | careers_page | 2
""")
R("APPLIED_FOR", """
ca1 jo1 | offer | 2024-05-10; ca2 jo1 | interview | 2024-05-20; ca3 jo1 | rejected | 2024-06-01
ca4 jo2 | hired | 2024-06-20; ca5 jo2 | rejected | 2024-06-25; ca5 jo1 | interview | 2024-07-01
ca6 jo3 | screen | 2024-08-05; ca2 jo3 | rejected | 2024-08-09
ca7 jo4 | screen | 2024-09-12; ca3 jo4 | interview | 2024-09-20
""")
R("INTERVIEWED", """
e6 ca1 | 5 | 2024-05-17; e7 ca1 | 4 | 2024-05-18
e6 ca2 | 3 | 2024-05-27; e11 ca2 | 4 | 2024-05-28
e7 ca3 | 2 | 2024-06-05; e22 ca3 | 4 | 2024-09-26
e5 ca4 | 5 | 2024-06-27; e9 ca4 | 4 | 2024-06-28
e5 ca5 | 2 | 2024-07-02; e6 ca5 | 4 | 2024-07-08
e31 ca6 | 3 | 2024-08-12
""")

# ---------------------------------------------------------------- projects
N("Project", """
p1 | PRJ-ATLAS | Atlas Billing Migration | 2024-01-15 | 2024-09-30 | 480000 | active
p2 | PRJ-BEACON | Beacon Mobile App | 2024-03-01 | 2024-12-15 | 620000 | active
p3 | PRJ-COMET | Comet Data Lake | 2023-09-01 | 2024-06-30 | 350000 | completed
p4 | PRJ-DELTA | Delta SSO Integration | 2024-04-10 | 2024-08-31 | 150000 | active
p5 | PRJ-EMBER | Ember Reporting Portal | 2024-06-01 | 2025-02-28 | 270000 | active
p6 | PRJ-FJORD | Fjord Zero-Downtime Deploys | 2024-02-01 | 2024-07-31 | 200000 | completed
p7 | PRJ-GLACIER | Glacier Office Relocation | 2024-09-01 | 2025-03-31 | 180000 | planned
p8 | PRJ-HARBOR | Harbor Onboarding Revamp | 2024-10-01 | 2025-01-31 | 90000 | planned
""")
R("MANAGED_BY", "p1 e36; p2 e4; p3 e7; p4 e11; p5 e36; p6 e5; p7 e33; p8 e32")
R("SPONSORED_BY", "p1 d_fin; p2 d_prod; p3 d_plat; p4 d_sal; p5 d_sal; p6 d_sre; p7 d_fac; p8 d_hr")
R("WORKS_ON", """
e36 p1 | manager | 10; e7 p1 | lead | 20; e8 p1 | developer | 30; e27 p1 | analyst | 8; e35 p1 | developer | 16
e4 p2 | sponsor | 4; e13 p2 | lead | 32; e37 p2 | developer | 30; e14 p2 | designer | 20; e38 p2 | tester | 24; e11 p2 | reviewer | 4
e7 p3 | lead | 12; e35 p3 | developer | 20; e6 p3 | architect | 6
e11 p4 | lead | 16; e12 p4 | developer | 24; e39 p4 | reviewer | 6; e17 p4 | liaison | 4
e36 p5 | manager | 12; e12 p5 | developer | 12; e15 p5 | developer | 36; e14 p5 | designer | 16; e19 p5 | liaison | 3
e5 p6 | manager | 8; e9 p6 | lead | 24; e10 p6 | developer | 28; e6 p6 | architect | 8
e33 p7 | manager | 20; e34 p7 | coordinator | 30
""")
N("Milestone", """
m1 | Ledger cutover | 2024-06-30 | true
m2 | Legacy billing shutdown | 2024-09-30 | false
m3 | Beta in app stores | 2024-08-15 | true
m4 | Public launch | 2024-12-15 | false
m5 | First customer login | 2024-07-15 | true
m6 | Portal MVP | 2024-11-01 | false
m7 | Canary rollout | 2024-05-01 | true
m8 | Lease signed | 2024-10-15 | false
""")
R("HAS_MILESTONE", "p1 m1; p1 m2; p2 m3; p2 m4; p4 m5; p5 m6; p6 m7; p7 m8")
N("Task", """
k1 | ATL-1 | Map legacy invoice schema | 16 | done | 1
k2 | ATL-2 | Build ledger export job | 40 | done | 1
k3 | ATL-3 | Reconcile migrated balances | 24 | in_progress | 2
k4 | ATL-4 | Decommission old billing cron | 8 | todo | 3
k5 | BEA-1 | Design onboarding screens | 30 | done | 2
k6 | BEA-2 | Implement push notifications | 36 | in_progress | 1
k7 | BEA-3 | Offline sync engine | 60 | in_progress | 1
k8 | BEA-4 | Regression test suite | 20 | todo | 2
k9 | DEL-1 | SAML metadata exchange | 12 | done | 1
k10 | DEL-2 | Role mapping rules | 18 | in_progress | 2
k11 | DEL-3 | Security review of token flow | 10 | todo | 1
k12 | EMB-1 | Report builder UI | 45 | in_progress | 2
k13 | EMB-2 | Scheduled email exports | 22 | todo | 3
k14 | FJO-1 | Blue-green traffic switch | 32 | done | 1
k15 | FJO-2 | Automated rollback checks | 28 | done | 2
k16 | COM-1 | Partitioned ingestion tables | 26 | done | 2
k17 | COM-2 | Backfill 2022 events | 14 | done | 3
""")
R("PART_OF", """
k1 p1; k2 p1; k3 p1; k4 p1; k5 p2; k6 p2; k7 p2; k8 p2; k9 p4; k10 p4; k11 p4
k12 p5; k13 p5; k14 p6; k15 p6; k16 p3; k17 p3
""")
R("ASSIGNED_TO", """
k1 e35 | 2024-01-20; k2 e8 | 2024-02-05; k3 e27 | 2024-06-01
k5 e14 | 2024-03-05; k6 e37 | 2024-05-10; k7 e13 | 2024-04-01; k8 e38 | 2024-07-01
k9 e12 | 2024-04-15; k10 e12 | 2024-05-20; k11 e39 | 2024-06-10
k12 e15 | 2024-06-10; k14 e9 | 2024-02-10; k15 e10 | 2024-03-15
k16 e35 | 2023-09-10; k17 e7 | 2023-11-01
""")
R("FOLLOWS", "k2 k1; k3 k2; k4 k3; k6 k5; k7 k5; k8 k6; k8 k7; k10 k9; k11 k10; k13 k12; k15 k14; k17 k16")
N("Sprint", """
s1 | 31 | 2024-05-06 | 2024-05-17 | Push notification groundwork
s2 | 32 | 2024-05-20 | 2024-05-31 | Offline sync alpha
s3 | 14 | 2024-05-06 | 2024-05-17 | SSO handshake
s4 | 15 | 2024-06-10 | 2024-06-21 | Report builder skeleton
s5 | 8 | 2024-03-11 | 2024-03-22 | Rollback automation
""")
R("RUN_BY", "s1 t_mob; s2 t_mob; s3 t_web; s4 t_web; s5 t_sre")
R("SCHEDULED_IN", """
k6 s1 | 8; k7 s1 | 5; k7 s2 | 13; k6 s2 | 3; k8 s2 | 2
k9 s3 | 3; k10 s3 | 5; k10 s4 | 3; k12 s4 | 8; k14 s5 | 5; k15 s5 | 8
""")
N("Document", """
dc1 | DOC-11 | Atlas Migration Plan | 2024-01-10 | pdf
dc2 | DOC-12 | Atlas Rollback Procedure | 2024-03-02 | wiki
dc3 | DOC-13 | Beacon UX Research | 2024-02-20 | slides
dc4 | DOC-14 | Beacon Sync Protocol | 2024-04-05 | wiki
dc5 | DOC-15 | Delta SSO Threat Model | 2024-05-01 | pdf
dc6 | DOC-16 | Comet Retention Policy | 2023-10-15 | pdf
dc7 | DOC-17 | Fjord Canary Playbook | 2024-02-12 | wiki
dc8 | DOC-18 | Ember Portal Requirements | 2024-06-05 | wiki
""")
R("DESCRIBES", "dc1 p1; dc2 p1; dc3 p2; dc4 p2; dc5 p4; dc6 p3; dc7 p6; dc8 p5")
R("AUTHORED", "e36 dc1; e7 dc2; e14 dc3; e13 dc4; e39 dc5; e7 dc6; e9 dc7; e36 dc8")
R("REVIEWED_BY", """
dc1 e25 | approved | 2024-01-14; dc1 e7 | approved | 2024-01-12
dc2 e5 | changes_requested | 2024-03-06; dc2 e6 | approved | 2024-03-09
dc3 e36 | approved | 2024-02-25
dc4 e6 | changes_requested | 2024-04-11; dc4 e11 | approved | 2024-04-12
dc5 e11 | approved | 2024-05-03; dc7 e5 | approved | 2024-02-15
""")

# ---------------------------------------------------------------- engineering
N("Service", """
sv1 | billing-api | 1 | Go | 2019-04-01
sv2 | auth-gateway | 1 | Go | 2018-06-12
sv3 | ledger-core | 1 | Java | 2017-02-20
sv4 | notify-hub | 2 | Python | 2020-09-05
sv5 | web-frontend | 1 | TypeScript | 2018-01-15
sv6 | mobile-bff | 2 | Kotlin | 2021-03-22
sv7 | report-engine | 3 | Python | 2022-05-30
sv8 | event-ingest | 2 | Rust | 2021-11-11
sv9 | search-index | 3 | Java | 2020-02-02
sv10 | feature-flags | 2 | Go | 2019-10-10
""")
R("DEPENDS_ON", """
sv5 sv2 | true; sv5 sv1 | true; sv5 sv10 | false; sv5 sv9 | false
sv6 sv2 | true; sv6 sv4 | false; sv6 sv1 | true
sv1 sv3 | true; sv1 sv2 | true; sv1 sv4 | false
sv7 sv3 | true; sv7 sv8 | false; sv7 sv9 | false
sv4 sv10 | false; sv9 sv8 | true; sv10 sv2 | true; sv8 sv2 | false
""")
R("OWNS", "t_core sv2; t_core sv10; t_core sv3; t_data sv8; t_data sv9; t_web sv5; t_web sv7; t_mob sv6; t_pay sv4; t_pay sv1")
N("Repository", """
r1 | git.corvid.example/payments/billing-api | main | private | go, payments
r2 | git.corvid.example/platform/auth-gateway | main | private | go, security
r3 | git.corvid.example/platform/ledger-core | master | private | java, payments
r4 | git.corvid.example/product/web-frontend | main | private | typescript, react
r5 | git.corvid.example/product/mobile-bff | main | private | kotlin
r6 | git.corvid.example/data/event-ingest | main | private | rust, streaming
r7 | git.corvid.example/oss/flagkit | main | public | go, sdk
r8 | git.corvid.example/oss/design-tokens | trunk | public | css
r9 | git.corvid.example/data/report-engine | main | private | python, reporting
""")
R("BUILT_FROM", "sv1 r1; sv2 r2; sv3 r3; sv5 r4; sv5 r8; sv6 r5; sv8 r6; sv10 r7; sv7 r9")
R("OWNED_BY", "r1 t_pay; r2 t_core; r3 t_core; r4 t_web; r5 t_mob; r6 t_data; r7 t_core; r8 t_web; r9 t_data")
N("Environment", """
env_prod | production | eu-west-1
env_stg | staging | eu-west-1
env_sbx | sandbox | us-east-1
""")
N("Deployment", """
dp1 | DEP-5001 | 2024-05-02T09:15 | 4.2.0 | true
dp2 | DEP-5002 | 2024-05-14T16:40 | 4.3.0 | true
dp3 | DEP-5003 | 2024-05-15T08:05 | 4.3.1 | true
dp4 | DEP-5004 | 2024-06-03T11:00 | 2.9.0 | false
dp5 | DEP-5005 | 2024-06-03T13:30 | 2.9.1 | true
dp6 | DEP-5006 | 2024-06-20T10:10 | 12.0.0 | true
dp7 | DEP-5007 | 2024-06-21T10:10 | 12.0.0 | true
dp8 | DEP-5008 | 2024-07-08T15:20 | 3.1.0 | true
dp9 | DEP-5009 | 2024-07-09T09:00 | 1.8.2 | false
dp10 | DEP-5010 | 2024-07-10T09:00 | 1.8.3 | true
dp11 | DEP-5011 | 2024-08-01T12:00 | 0.9.0 | true
dp12 | DEP-5012 | 2024-08-05T12:00 | 0.9.0 | true
dp13 | DEP-5013 | 2024-08-19T14:45 | 7.4.0 | true
dp14 | DEP-5014 | 2024-09-02T10:30 | 2.0.0 | false
""")
R("OF_SERVICE", """
dp1 sv1; dp2 sv1; dp3 sv1; dp4 sv2; dp5 sv2; dp6 sv5; dp7 sv5; dp8 sv6; dp9 sv4; dp10 sv4
dp11 sv8; dp12 sv8; dp13 sv3; dp14 sv7
""")
R("DEPLOYED_TO", """
dp1 env_prod; dp2 env_prod; dp3 env_prod; dp4 env_prod; dp5 env_prod; dp6 env_stg; dp7 env_prod
dp8 env_prod; dp9 env_stg; dp10 env_prod; dp11 env_sbx; dp12 env_prod; dp13 env_prod; dp14 env_stg
""")
N("Incident", """
i1 | INC-101 | Duplicate invoices generated | 1 | 2024-05-14T17:05 | 95
i2 | INC-102 | Login failures for SSO tenants | 1 | 2024-06-03T13:50 | 40
i3 | INC-103 | Push notifications delayed | 3 | 2024-07-08T16:00 | 180
i4 | INC-104 | Ledger write latency spike | 2 | 2024-08-19T15:10 | 65
i5 | INC-105 | Search results stale | 4 | 2024-08-27T08:30 | 300
i6 | INC-106 | Certificate expiry on gateway | 2 | 2024-09-12T02:20 | 25
i7 | INC-107 | Report exports timing out | 3 | 2024-09-20T11:00 | 240
i8 | INC-108 | Feature flag cache stampede | 2 | 2024-10-02T19:45 | 55
""")
R("AFFECTS", """
i1 sv1 | outage; i1 sv3 | degraded
i2 sv2 | outage; i2 sv5 | degraded; i2 sv6 | degraded
i3 sv6 | degraded; i3 sv4 | degraded
i4 sv3 | degraded; i4 sv1 | degraded
i5 sv9 | degraded; i6 sv2 | outage; i7 sv7 | outage
i8 sv10 | degraded; i8 sv5 | degraded; i8 sv4 | degraded
""")
R("CAUSED_BY", "i1 dp2; i2 dp5; i3 dp8; i4 dp13")
R("RESOLVED_BY", "i1 e8; i2 e6; i3 e37; i4 e9; i5 e35; i6 e9; i7 e11; i8 e6")
R("RESPONDED_TO", """
e8 i1 | 95; e9 i1 | 60; e5 i1 | 30
e6 i2 | 40; e9 i2 | 40; e39 i2 | 20
e37 i3 | 120; e10 i3 | 45
e9 i4 | 65; e7 i4 | 30
e35 i5 | 200
e9 i6 | 25; e10 i6 | 25
e11 i7 | 150; e10 i7 | 90
e6 i8 | 55; e10 i8 | 50; e5 i8 | 15
""")
N("Alert", """
al1 | ALR-01 | 2024-05-14T17:02 | invoice_dup_rate | true
al2 | ALR-02 | 2024-06-03T13:48 | auth_5xx_ratio | true
al3 | ALR-03 | 2024-07-08T15:58 | push_queue_depth | false
al4 | ALR-04 | 2024-08-19T15:08 | ledger_p99_latency | true
al5 | ALR-05 | 2024-09-12T02:18 | tls_cert_days_left | true
al6 | ALR-06 | 2024-10-02T19:44 | flag_cache_miss_rate | false
""")
R("MONITORS", "al1 sv1; al2 sv2; al3 sv4; al4 sv3; al5 sv2; al6 sv10")
N("Runbook", """
rb1 | rb-billing-duplicates | 2024-05-20
rb2 | rb-auth-failover | 2024-06-10
rb3 | rb-ledger-latency | 2023-12-01
rb4 | rb-cert-rotation | 2024-09-15
rb5 | rb-frontend-rollback | 2024-01-08
""")
R("DOCUMENTS", "rb1 sv1; rb2 sv2; rb3 sv3; rb4 sv2; rb5 sv5")
N("Datastore", """
ds1 | pg-ledger-primary | postgres | 820
ds2 | pg-ledger-replica | postgres | 820
ds3 | pg-auth | postgres | 60
ds4 | redis-sessions | redis | 12
ds5 | ch-events | clickhouse | 2400
ds6 | es-search | elasticsearch | 310
ds7 | pg-ledger-analytics | postgres | 800
""")
R("REPLICA_OF", "ds2 ds1; ds7 ds2")
R("USES", """
sv3 ds1 | read_write; sv1 ds1 | read_write; sv1 ds2 | read_only; sv7 ds7 | read_only; sv7 ds5 | read_only
sv2 ds3 | read_write; sv2 ds4 | read_write; sv5 ds4 | read_only; sv6 ds4 | read_only; sv10 ds4 | read_write
sv8 ds5 | read_write; sv9 ds6 | read_write
""")
R("OWNED_BY", "ds1 t_core; ds2 t_core; ds3 t_core; ds4 t_core; ds5 t_data; ds6 t_data; ds7 t_data")
N("Laptop", """
l1 | LT-0101 | ThinkPad X1 Carbon | 2022-03-10 | 1900
l2 | LT-0102 | MacBook Pro 14 | 2023-01-20 | 2400
l3 | LT-0103 | MacBook Pro 14 | 2023-01-20 | 2400
l4 | LT-0104 | MacBook Air 13 | 2021-06-05 | 1300
l5 | LT-0105 | Dell XPS 13 | 2022-09-12 | 1500
l6 | LT-0106 | MacBook Pro 16 | 2024-02-14 | 3100
l7 | LT-0107 | ThinkPad T14 | 2020-11-30 | 1200
l8 | LT-0108 | Dell XPS 13 | 2022-09-12 | 1500
l9 | LT-0109 | MacBook Pro 14 | 2023-08-08 | 2400
""")
R("ISSUED_TO", """
l1 e6 | 2022-03-15; l2 e11 | 2023-02-01; l3 e13 | 2023-02-01; l4 e17 | 2021-06-10
l5 e22 | 2022-09-20; l6 e7 | 2024-02-20; l9 e6 | 2023-08-10
""")

# ---------------------------------------------------------------- sales / CRM
N("Customer", """
cu1 | Northwind Logistics | logistics | US | 2019-05-14
cu2 | Northwind Freight Canada | logistics | CA | 2021-02-01
cu3 | Helios Energy | energy | DE | 2020-08-20
cu4 | Helios Solar Iberia | energy | ES | 2022-03-03
cu5 | Brightleaf Foods | retail | GB | 2021-11-11
cu6 | Quanta Health | healthcare | US | 2023-01-09
cu7 | Meridian Bank | finance | SG | 2022-07-18
cu8 | Pinecrest Schools | education | CA | 2024-02-27
cu9 | Helios Wind Nordic | energy | SE | 2023-06-06
""")
R("SUBSIDIARY_OF", "cu2 cu1; cu4 cu3; cu9 cu3")
R("MANAGED_BY", "cu1 e17; cu2 e17; cu6 e17; cu3 e18; cu4 e18; cu9 e18; cu5 e19; cu7 e19; cu8 e19")
N("Territory", """
tr_na | North America | 3000000
tr_emea | EMEA | 2500000
tr_apac | APAC | 1200000
tr_latam | LATAM | 400000
""")
R("IN_TERRITORY", "cu1 tr_na; cu2 tr_na; cu6 tr_na; cu8 tr_na; cu3 tr_emea; cu4 tr_emea; cu5 tr_emea; cu9 tr_emea; cu7 tr_apac")
R("SELLS_IN", "e17 tr_na | 60; e18 tr_na | 40; e18 tr_emea | 50; e19 tr_emea | 50; e19 tr_apac | 100; e20 tr_latam | 100")
N("Contact", """
ct1 | Alice Morgan | alice.morgan@northwind.example | IT Director
ct2 | Bob Tran | bob.tran@northwind.example | Operations Lead
ct3 | Claire Dupont | claire.dupont@northwindfreight.example | Dispatcher
ct4 | Dieter Kraus | d.kraus@helios.example | Chief Information Officer
ct5 | Eva Lorenz | e.lorenz@helios.example | Plant Analyst
ct6 | Fernando Ruiz | f.ruiz@helios-solar.example | Site Manager
ct7 | Gemma Wright | gemma@brightleaf.example | Head of Digital
ct8 | Hiro Sato | hsato@quantahealth.example | Clinical Systems Lead
ct9 | Irene Tan | irene.tan@meridianbank.example | VP Technology
ct10 | Jack Whitehorse | jwhitehorse@pinecrest.example | IT Coordinator
""")
R("WORKS_FOR", "ct1 cu1; ct2 cu1; ct3 cu2; ct4 cu3; ct5 cu3; ct6 cu4; ct7 cu5; ct8 cu6; ct9 cu7; ct10 cu8")
N("Product", """
pr1 | SKU-BILL | Billing Suite | 1200 | 2018
pr2 | SKU-SSO | Identity Hub | 800 | 2019
pr3 | SKU-MOB | Mobile Companion | 300 | 2021
pr4 | SKU-REP | Insight Reports | 500 | 2022
pr5 | SKU-PORT | Customer Portal | 950 | 2018
pr6 | SKU-EDGE | Edge Terminal | 2500 | 2020
pr7 | SKU-SCAN | Dock Scanner | 650 | 2023
""")
R("POWERED_BY", "pr1 sv1; pr1 sv3; pr2 sv2; pr3 sv6; pr3 sv4; pr4 sv7; pr4 sv9; pr5 sv5; pr5 sv2")
N("SalesOrder", """
so1 | SO-7001 | 2024-01-18 | 15500 | fulfilled
so2 | SO-7002 | 2024-02-09 | 9600 | fulfilled
so3 | SO-7003 | 2024-02-22 | 25000 | fulfilled
so4 | SO-7004 | 2024-03-15 | 16000 | fulfilled
so5 | SO-7005 | 2024-04-02 | 35000 | fulfilled
so6 | SO-7006 | 2024-04-27 | 4500 | fulfilled
so7 | SO-7007 | 2024-05-30 | 12300 | fulfilled
so8 | SO-7008 | 2024-06-18 | 5000 | cancelled
so9 | SO-7009 | 2024-07-05 | 2000 | fulfilled
so10 | SO-7010 | 2024-08-12 | 18750 | open
so11 | SO-7011 | 2024-09-03 | 12900 | open
so12 | SO-7012 | 2024-09-25 | 3000 | open
""")
R("PLACED", "cu1 so1; cu1 so2; cu3 so3; cu5 so4; cu7 so5; cu2 so6; cu6 so7; cu3 so8; cu4 so9; cu1 so10; cu7 so11; cu5 so12")
R("CONTAINS", """
so1 pr1 | 10 | 1100; so1 pr5 | 5 | 900
so2 pr6 | 4 | 2400
so3 pr1 | 20 | 1000; so3 pr4 | 10 | 500
so4 pr5 | 8 | 950; so4 pr3 | 30 | 280
so5 pr2 | 50 | 700
so6 pr3 | 15 | 300
so7 pr2 | 12 | 800; so7 pr4 | 6 | 450
so8 pr6 | 2 | 2500
so9 pr4 | 4 | 500
so10 pr2 | 25 | 750
so11 pr1 | 6 | 1200; so11 pr5 | 6 | 950
so12 pr3 | 10 | 300
""")
N("Contract", """
cn1 | CT-2019-014 | 2019-05-14 | 60000 | 36
cn2 | CT-2022-031 | 2022-05-10 | 85000 | 24
cn3 | CT-2024-009 | 2024-05-02 | 110000 | 36
cn4 | CT-2020-022 | 2020-08-20 | 70000 | 48
cn5 | CT-2022-047 | 2022-07-18 | 95000 | 24
cn6 | CT-2024-018 | 2024-07-15 | 120000 | 36
cn7 | CT-2021-040 | 2021-11-11 | 40000 | 36
""")
R("SIGNED", "cu1 cn1; cu1 cn2; cu1 cn3; cu3 cn4; cu7 cn5; cu7 cn6; cu5 cn7")
R("RENEWS", "cn2 cn1; cn3 cn2; cn6 cn5")
R("COVERS", "cn1 pr1; cn2 pr1; cn2 pr5; cn3 pr1; cn3 pr5; cn3 pr2; cn4 pr1; cn4 pr4; cn5 pr2; cn6 pr2; cn6 pr1; cn7 pr5; cn7 pr3")
N("Campaign", """
cp1 | Spring Ledger | email | 18000 | 2024-03-01
cp2 | Summit Booth | events | 45000 | 2024-05-20
cp3 | Identity Week | webinar | 9000 | 2024-06-10
cp4 | Dock Days | social | 6000 | 2024-09-01
""")
N("Lead", """
ld1 | LD-801 | Quanta Health | webinar | 82 | 2024-06-12
ld2 | LD-802 | Brightleaf Foods | email | 64 | 2024-03-10
ld3 | LD-803 | Ostrava Steel | events | 45 | 2024-05-22
ld4 | LD-804 | Meridian Bank | events | 90 | 2024-05-21
ld5 | LD-805 | Kestrel Airways | email | 30 | 2024-03-15
ld6 | LD-806 | Pinecrest Schools | webinar | 71 | 2024-06-14
ld7 | LD-807 | Lumen Optics | inbound | 55 | 2024-07-01
""")
R("GENERATED_BY", "ld1 cp3; ld2 cp1; ld3 cp2; ld4 cp2; ld5 cp1; ld6 cp3")
N("Opportunity", """
op1 | OPP-501 | Northwind contract renewal 2024 | 110000 | won | 2024-05-02
op2 | OPP-502 | Helios reporting expansion | 60000 | negotiation | 2024-11-30
op3 | OPP-503 | Quanta identity rollout | 48000 | won | 2024-06-28
op4 | OPP-504 | Brightleaf mobile add-on | 22000 | lost | 2024-08-15
op5 | OPP-505 | Meridian renewal and billing | 120000 | won | 2024-07-15
op6 | OPP-506 | Pinecrest portal pilot | 15000 | proposal | 2024-12-10
op7 | OPP-507 | Helios Solar edge terminals | 75000 | lost | 2024-06-30
op8 | OPP-508 | Northwind Freight scanners | 32000 | proposal | 2025-01-20
""")
R("CONVERTED_TO", "ld1 op3; ld2 op4; ld4 op5; ld6 op6")
R("FOR_CUSTOMER", "op1 cu1; op2 cu3; op3 cu6; op4 cu5; op5 cu7; op6 cu8; op7 cu4; op8 cu2")
R("OWNED_BY", "op1 e17; op2 e18; op3 e17; op4 e19; op5 e19; op6 e19; op7 e18; op8 e20")
R("FOR_CUSTOMER", "p4 cu1; p5 cu3")

# ---------------------------------------------------------------- procurement
N("Vendor", """
v1 | V-100 | Shenzhen Brightway Electronics Co. | CN | 4.5
v2 | V-101 | Kraftwerk Metallbau GmbH | DE | 4.0
v3 | V-102 | Pacific Circuit Supply Ltd | TW | 3.5
v4 | V-103 | Aurora Learning Partners LLC | US | 4.5
v5 | V-104 | Castell Office Interiors SA | PT | 3.0
v6 | V-105 | Skillforge Academy BV | NL | 4.0
""")
N("Component", """
cm1 | P-1001 | ARM compute module | 180
cm2 | P-1002 | 7-inch touch panel | 95
cm3 | P-1003 | Aluminium enclosure | 40
cm4 | P-1004 | Laser scan engine | 120
cm5 | P-1005 | Li-ion battery pack | 35
cm6 | P-1006 | Thermal printer head | 60
cm7 | P-1007 | Mounting bracket | 8
cm8 | P-1008 | USB-C dock connector | 6
""")
R("SUPPLIED_BY", """
cm1 v1 | 30; cm1 v3 | 21; cm2 v1 | 25; cm3 v2 | 14; cm4 v3 | 35
cm5 v1 | 20; cm5 v3 | 28; cm6 v3 | 40; cm7 v2 | 10; cm8 v1 | 15
""")
R("USED_IN", """
cm1 pr6 | 1; cm2 pr6 | 1; cm3 pr6 | 1; cm5 pr6 | 1; cm6 pr6 | 1; cm7 pr6 | 2
cm3 pr7 | 1; cm4 pr7 | 1; cm5 pr7 | 2; cm7 pr7 | 1; cm8 pr7 | 1
""")
N("Warehouse", """
w1 | WH-LIS | Lisbon | 4200
w2 | WH-ROT | Rotterdam | 9800
w3 | WH-TOR | Toronto | 3600
""")
R("STOCKS", """
w1 cm1 | 120; w1 cm2 | 80; w1 cm3 | 300; w1 cm7 | 900
w2 cm1 | 400; w2 cm2 | 350; w2 cm3 | 150; w2 cm4 | 60; w2 cm5 | 1000; w2 cm6 | 45; w2 cm7 | 2000
w3 cm3 | 50; w3 cm4 | 20; w3 cm5 | 200; w3 cm8 | 500
""")
N("PurchaseOrder", """
po1 | PO-3001 | 2024-01-12 | 44500 | received
po2 | PO-3002 | 2024-02-03 | 27000 | received
po3 | PO-3003 | 2024-03-21 | 14800 | received
po4 | PO-3004 | 2024-05-09 | 26400 | received
po5 | PO-3005 | 2024-07-17 | 51000 | in_transit
po6 | PO-3006 | 2024-09-04 | 12000 | draft
po7 | PO-3007 | 2024-09-19 | 22000 | submitted
""")
R("ISSUED_TO", "po1 v1; po2 v2; po3 v3; po4 v1; po5 v3; po6 v5; po7 v1")
R("APPROVED_BY", "po1 e28; po2 e28; po3 e25; po4 e28; po5 e25")
R("CONTAINS", """
po1 cm1 | 200 | 175; po1 cm2 | 100 | 95
po2 cm3 | 500 | 38; po2 cm7 | 1000 | 8
po3 cm4 | 100 | 118; po3 cm6 | 50 | 60
po4 cm5 | 800 | 33
po5 cm1 | 300 | 170
po7 cm8 | 600 | 6; po7 cm2 | 200 | 92
""")

# ---------------------------------------------------------------- finance
N("Invoice", """
in1 | INV-9001 | 2024-01-25 | 15500 | true
in2 | INV-9002 | 2024-02-15 | 9600 | true
in3 | INV-9003 | 2024-03-01 | 12500 | true
in4 | INV-9004 | 2024-04-01 | 12500 | false
in5 | INV-9005 | 2024-03-20 | 16000 | true
in6 | INV-9006 | 2024-04-10 | 35000 | false
in7 | INV-9007 | 2024-05-02 | 4500 | true
in8 | INV-9008 | 2024-06-05 | 12300 | false
in9 | INV-9009 | 2024-07-10 | 2000 | true
""")
R("BILLS", "in1 so1; in2 so2; in3 so3; in4 so3; in5 so4; in6 so5; in7 so6; in8 so7; in9 so9")
N("Payment", """
pm1 | PAY-4001 | 2024-02-10 | 15500 | wire
pm2 | PAY-4002 | 2024-03-01 | 9600 | card
pm3 | PAY-4003 | 2024-03-18 | 12500 | wire
pm4 | PAY-4004 | 2024-04-05 | 16000 | direct_debit
pm5 | PAY-4005 | 2024-04-30 | 20000 | wire
pm6 | PAY-4006 | 2024-05-20 | 10000 | wire
pm7 | PAY-4007 | 2024-05-15 | 4500 | card
pm8 | PAY-4008 | 2024-07-30 | 6500 | wire
""")
R("SETTLES", """
pm1 in1 | 15500; pm2 in2 | 9600; pm3 in3 | 12500; pm4 in5 | 16000
pm5 in6 | 20000; pm6 in6 | 10000; pm7 in7 | 4500; pm8 in9 | 2000; pm8 in4 | 4500
""")
N("CostCenter", """
cc1 | CC-100 | Platform infrastructure | 1500000
cc2 | CC-110 | Product development | 1900000
cc3 | CC-120 | Reliability tooling | 500000
cc4 | CC-200 | Sales operations | 800000
cc5 | CC-300 | Finance systems | 600000
cc6 | CC-400 | Workplace | 300000
cc7 | CC-410 | Learning and development | 150000
""")
R("OWNS", "d_plat cc1; d_prod cc2; d_sre cc3; d_sal cc4; d_fin cc5; d_fac cc6; d_hr cc7")
R("FUNDS", """
cc5 p1 | 300000; cc1 p1 | 180000; cc2 p2 | 620000; cc1 p3 | 350000
cc4 p4 | 100000; cc2 p4 | 50000; cc4 p5 | 150000; cc2 p5 | 120000
cc3 p6 | 200000; cc6 p7 | 180000; cc7 p8 | 90000
""")
N("Budget", """
b1 | 2023 | 1300000 | 1280000
b2 | 2024 | 1500000 | 910000
b3 | 2024 | 1900000 | 1200000
b4 | 2024 | 500000 | 330000
b5 | 2024 | 800000 | 450000
b6 | 2023 | 700000 | 720000
b7 | 2024 | 600000 | 380000
""")
R("ALLOCATED_TO", "b1 cc1; b2 cc1; b3 cc2; b4 cc3; b5 cc4; b6 cc4; b7 cc5")
N("Account", """
ac1 | 6000 | Operating expenses | expense
ac2 | 6100 | Travel | expense
ac3 | 6110 | Airfare | expense
ac4 | 6120 | Lodging | expense
ac5 | 6200 | Software subscriptions | expense
ac6 | 6300 | Training | expense
ac7 | 4000 | Revenue | income
ac8 | 4100 | Subscription revenue | income
""")
R("PARENT_OF", "ac1 ac2; ac1 ac5; ac1 ac6; ac2 ac3; ac2 ac4; ac7 ac8")
N("Expense", """
x1 | EXP-601 | 2024-03-04 | 640 | travel | Flight to Berlin offsite
x2 | EXP-602 | 2024-03-05 | 420 | travel | Hotel for Berlin offsite
x3 | EXP-603 | 2024-04-18 | 1250 | travel | Flight to Singapore client visit
x4 | EXP-604 | 2024-04-19 | 780 | travel | Hotel for Singapore client visit
x5 | EXP-605 | 2024-05-02 | 300 | software | Design tool annual licence
x6 | EXP-606 | 2024-05-27 | 2200 | training | Kubernetes conference pass
x7 | EXP-607 | 2024-06-11 | 150 | software | Diagramming plugin
x8 | EXP-608 | 2024-07-22 | 510 | travel | Flight to Toronto onsite
x9 | EXP-609 | 2024-08-30 | 95 | travel | Airport transfer
x10 | EXP-610 | 2024-09-09 | 900 | training | Negotiation workshop fee
x11 | EXP-611 | 2024-09-28 | 330 | travel | Hotel for Lisbon summit
""")
R("SUBMITTED_BY", "x1 e7; x2 e7; x3 e17; x4 e17; x5 e14; x6 e9; x7 e11; x8 e5; x9 e19; x10 e18; x11 e4")
R("APPROVED_BY", "x1 e3; x2 e3; x3 e16; x4 e16; x5 e4; x6 e5; x7 e4; x8 e3; x10 e16")
R("CHARGED_TO", "x1 cc1; x2 cc1; x3 cc4; x4 cc4; x5 cc2; x6 cc3; x7 cc2; x8 cc3; x9 cc4; x10 cc4; x11 cc2")
R("BOOKED_TO", "x1 ac3; x2 ac4; x3 ac3; x4 ac4; x5 ac5; x6 ac6; x7 ac5; x8 ac3; x9 ac2; x10 ac6; x11 ac4")

# ---------------------------------------------------------------- support
N("SlaPolicy", """
sla_plat | Platinum | 1 | 8
sla_gold | Gold | 4 | 24
sla_std | Standard | 24 | 72
""")
N("Ticket", """
tk1 | 4001 | Invoices duplicated after upgrade | 2024-05-14T17:20 | urgent | closed
tk2 | 4002 | Cannot log in with company SSO | 2024-06-03T14:00 | urgent | closed
tk3 | 4003 | SSO login loop on portal | 2024-06-03T14:10 | high | closed
tk4 | 4004 | Push alerts arrive hours late | 2024-07-08T18:00 | normal | closed
tk5 | 4005 | Export to CSV missing columns | 2024-07-19T10:30 | low | open
tk6 | 4006 | Request for bulk user import | 2024-08-02T09:00 | low | open
tk7 | 4007 | Report scheduler stuck | 2024-09-20T11:30 | high | open
tk8 | 4008 | Scheduled reports not emailed | 2024-09-21T08:15 | normal | open
tk9 | 4009 | Portal shows stale feature flags | 2024-10-02T20:10 | normal | open
tk10 | 4010 | Billing address change not saved | 2024-10-08T13:00 | low | open
tk11 | 4011 | Monthly statement totals wrong | 2024-10-09T09:40 | high | open
tk12 | 4012 | Edge terminal will not boot | 2024-10-15T07:50 | urgent | open
""")
R("RAISED_BY", "tk1 ct1; tk2 ct9; tk3 ct2; tk4 ct7; tk5 ct5; tk6 ct8; tk7 ct4; tk8 ct5; tk9 ct1; tk10 ct3; tk11 ct9; tk12 ct6")
R("CONCERNS", "tk1 pr1; tk2 pr2; tk3 pr5; tk4 pr3; tk5 pr4; tk6 pr2; tk7 pr4; tk8 pr4; tk9 pr5; tk10 pr1; tk11 pr1; tk12 pr6")
R("ASSIGNED_TO", """
tk1 e22 | 2024-05-14; tk2 e24 | 2024-06-03; tk3 e22 | 2024-06-03; tk4 e23 | 2024-07-09; tk5 e23 | 2024-07-19
tk7 e24 | 2024-09-20; tk8 e23 | 2024-09-21; tk9 e22 | 2024-10-03; tk11 e24 | 2024-10-09; tk12 e22 | 2024-10-15
""")
R("BLOCKS", "tk7 tk8; tk7 tk5; tk11 tk10; tk2 tk3")
R("GOVERNED_BY", """
tk1 sla_plat; tk2 sla_plat; tk3 sla_plat; tk4 sla_gold; tk5 sla_gold; tk6 sla_std; tk7 sla_gold; tk8 sla_gold
tk9 sla_plat; tk10 sla_std; tk11 sla_plat; tk12 sla_std
""")
R("ESCALATED_TO", "tk1 i1; tk2 i2; tk3 i2; tk4 i3; tk7 i7; tk9 i8")
N("TicketNote", """
tn1 | N-1 | Confirmed duplicate rows in the invoice table. | 2024-05-14T17:40 | true
tn2 | N-2 | Fix deployed, please verify your invoices. | 2024-05-15T08:30 | false
tn3 | N-3 | Identity provider certificate mismatch found. | 2024-06-03T14:20 | true
tn4 | N-4 | Login restored for all tenants. | 2024-06-03T14:45 | false
tn5 | N-5 | Linked to the same outage as ticket 4002. | 2024-06-03T14:25 | true
tn6 | N-6 | Queue backlog cleared. | 2024-07-09T09:10 | false
tn7 | N-7 | Waiting on engineering for a scheduler fix. | 2024-09-20T12:00 | false
tn8 | N-8 | Customer asked for an update. | 2024-09-23T10:00 | true
""")
R("ON_TICKET", "tn1 tk1; tn2 tk1; tn3 tk2; tn4 tk2; tn5 tk3; tn6 tk4; tn7 tk7; tn8 tk7")
N("KnowledgeArticle", """
ka1 | KB-21 | Setting up single sign-on | 2023-04-01 | 5400
ka2 | KB-22 | Reading your monthly invoice | 2022-10-12 | 8100
ka3 | KB-23 | Troubleshooting push notifications | 2024-07-20 | 950
ka4 | KB-24 | Scheduling report exports | 2023-09-09 | 2300
ka5 | KB-25 | Resetting an Edge Terminal | 2024-01-30 | 410
""")
R("COVERS", "ka1 pr2; ka1 pr5; ka2 pr1; ka3 pr3; ka4 pr4; ka5 pr6")
N("SurveyResponse", """
sr1 | SR-1 | 2 | 2024-05-16
sr2 | SR-2 | 5 | 2024-06-04
sr3 | SR-3 | 4 | 2024-06-05
sr4 | SR-4 | 3 | 2024-07-10
sr5 | SR-5 | 3 | 2024-05-17
sr6 | SR-6 | 4 | 2024-07-11
""")
R("RATES", "sr1 tk1; sr2 tk2; sr3 tk3; sr4 tk4; sr5 tk1; sr6 tk4")

# ---------------------------------------------------------------- facilities
N("Room", """
rm1 | LIS-A1 | 1 | 12 | true
rm2 | LIS-A2 | 1 | 6 | false
rm3 | LIS-B1 | 2 | 30 | true
rm4 | BER-1 | 3 | 10 | true
rm5 | BER-2 | 3 | 4 | false
rm6 | TOR-1 | 5 | 8 | true
rm7 | SIN-1 | 9 | 6 | true
""")
R("LOCATED_IN", "rm1 o_lis; rm2 o_lis; rm3 o_lis; rm4 o_ber; rm5 o_ber; rm6 o_tor; rm7 o_sin")
N("Desk", """
dk1 | L-101 | true
dk2 | L-102 | false
dk3 | L-103 | false
dk4 | B-201 | true
dk5 | B-202 | false
dk6 | T-301 | true
dk7 | T-302 | false
dk8 | L-104 | false
""")
R("LOCATED_IN", "dk1 o_lis; dk2 o_lis; dk3 o_lis; dk8 o_lis; dk4 o_ber; dk5 o_ber; dk6 o_tor; dk7 o_tor")
R("SITS_AT", """
e6 dk1 | 2022-01-10; e7 dk2 | 2021-05-03; e27 dk3 | 2023-03-01; e11 dk4 | 2020-09-01
e12 dk5 | 2022-02-14; e9 dk6 | 2021-08-16; e22 dk7 | 2022-09-19
""")
N("Reservation", """
rs1 | RSV-01 | 2024-10-01 | 9 | 60
rs2 | RSV-02 | 2024-10-01 | 14 | 90
rs3 | RSV-03 | 2024-10-02 | 10 | 30
rs4 | RSV-04 | 2024-10-02 | 11 | 120
rs5 | RSV-05 | 2024-10-03 | 15 | 60
rs6 | RSV-06 | 2024-10-03 | 9 | 45
rs7 | RSV-07 | 2024-10-04 | 13 | 60
rs8 | RSV-08 | 2024-10-07 | 10 | 240
""")
R("RESERVES", "rs1 rm1; rs2 rm3; rs3 rm1; rs4 rm4; rs5 rm4; rs6 rm6; rs7 rm1; rs8 rm3")
R("BOOKED_BY", "rs1 e36; rs2 e30; rs3 e6; rs4 e4; rs5 e11; rs6 e21; rs7 e36; rs8 e32")
N("Badge", """
bd1 | B-9001 | 2012-03-01 | 5
bd2 | B-9002 | 2013-06-10 | 4
bd3 | B-9003 | 2018-02-01 | 3
bd4 | B-9004 | 2021-08-16 | 3
bd5 | B-9005 | 2019-07-01 | 4
bd6 | B-9006 | 2022-09-19 | 2
""")
R("ISSUED_TO", "bd1 e1; bd2 e2; bd3 e6; bd4 e9; bd5 e33; bd6 e22")

# ---------------------------------------------------------------- training
N("Course", """
co1 | SEC-101 | Security Awareness | 2 | true
co2 | K8S-201 | Kubernetes Fundamentals | 16 | false
co3 | K8S-301 | Kubernetes Operations | 24 | false
co4 | SRE-401 | Incident Command | 8 | false
co5 | NEG-201 | Value-based Negotiation | 12 | false
co6 | SQL-101 | SQL for Analysts | 10 | false
co7 | WRT-150 | Writing for Support | 6 | false
""")
R("REQUIRES", "co3 co2; co4 co3; co4 co1")
R("PROVIDED_BY", "co1 v4; co2 v6; co3 v6; co4 v6; co5 v4; co6 v4; co7 v4")
R("TEACHES", "co2 sk_k8s; co3 sk_k8s; co4 sk_ir; co5 sk_neg; co6 sk_sql; co7 sk_tw")
N("TrainingSession", """
ts1 | TS-01 | 2024-02-05 | 50 | online
ts2 | TS-02 | 2024-03-11 | 12 | classroom
ts3 | TS-03 | 2024-04-22 | 12 | classroom
ts4 | TS-04 | 2024-06-17 | 10 | classroom
ts5 | TS-05 | 2024-05-13 | 20 | online
ts6 | TS-06 | 2024-09-16 | 15 | online
ts7 | TS-07 | 2024-08-05 | 50 | online
""")
R("OF_COURSE", "ts1 co1; ts2 co2; ts3 co3; ts4 co4; ts5 co5; ts6 co6; ts7 co1")
R("TAUGHT_BY", "ts1 e39; ts2 e9; ts3 e9; ts4 e5; ts5 e16; ts6 e35; ts7 e39")
R("ATTENDED", """
e15 ts1 | 90 | true; e12 ts1 | 85 | true; e22 ts1 | 70 | true; e20 ts1 | 55 | false; e34 ts1 | 80 | true
e10 ts2 | 88 | true; e8 ts2 | 76 | true; e37 ts2 | 64 | true; e15 ts2 | 40 | false
e10 ts3 | 92 | true; e8 ts3 | 58 | false
e10 ts4 | 81 | true; e9 ts4 | 95 | true; e39 ts4 | 76 | true
e18 ts5 | 72 | true; e20 ts5 | 60 | true; e19 ts5 | 90 | true
e27 ts6 | 84 | true; e22 ts6 | 66 | true; e24 ts6 | 90 | true
e20 ts7 | 75 | true; e37 ts7 | 82 | true
""")

# ---------------------------------------------------------------- output
assert set(label_of.values()) == set(SCHEMA["nodes"]), set(SCHEMA["nodes"]) - set(label_of.values())
out = "MATCH (n) DETACH DELETE n;\nCREATE\n" + ",\n".join(node_lines + edge_lines) + ";\n"
with open(os.path.join(HERE, "corp.fixture.cypher"), "w") as f:
    f.write(out)
print(f"{len(node_lines)} nodes, {len(edge_lines)} relationships")
