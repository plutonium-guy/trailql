"""Northwind: every query is answered twice, by Trail through Neo4j and by
plain Python over the downloaded files. Run by scripts/dataset-test.sh.

    check.py DATA_DIR SCHEMA_FILE
"""
import csv, subprocess, sys, io, collections
D=sys.argv[1]; SCHEMA=sys.argv[2]; C=collections.Counter
L=lambda f: list(csv.DictReader(open(f'{D}/{f}.csv',encoding='utf-8')))
cat,sup,prod,cust,emp,orders,det=map(L,['categories','suppliers','products','customers','employees','orders','order-details'])
P={p['productID']:p for p in prod}; CAT={c['categoryID']:c['categoryName'] for c in cat}; O={o['orderID']:o for o in orders}
E={e['employeeID']:e for e in emp}; S={s['supplierID']:s for s in sup}; CU={c['customerID']:c for c in cust}
def top(c,n): return [[k,v] for k,v in sorted(c.items(), key=lambda kv:(-kv[1],kv[0]))[:n]]
cases=[]
def case(n,t,truth): cases.append((n,t,truth))
rev=collections.defaultdict(float)
for d in det: rev[CAT[P[d['productID']]['categoryID']]]+=float(d['unitPrice'])*int(d['quantity'])*(1-float(d['discount']))
case("revenue per category (relationship properties)",'from o: Order join o CONTAINS p as line join p IN_CATEGORY c select c.name, round(sum(line.price * line.quantity * (1 - line.discount))) as revenue order by revenue desc',
     [[k,float(round(v))] for k,v in sorted(rev.items(), key=lambda kv:-kv[1])])
case("top customers by orders",'from c: Customer join c PLACED o select c.id, count(o) as n order by n desc, c.id limit 5', top(C(o['customerID'] for o in orders),5))
case("customers with no orders",'from c: Customer left join c PLACED o where o is None select c.id order by c.id', [[c] for c in sorted(set(CU)-{o['customerID'] for o in orders})])
case("orders per year (date property)",'from o: Order select o.date.year as year, count(*) as n order by year', [[k,v] for k,v in sorted(C(int(o['orderDate'][:4]) for o in orders).items())])
case("direct reports (named ends)",'from m: Employee join REPORTS_TO(manager=m, report=e) select m.last, count(e) as n order by n desc, m.last', top(C(E[e['reportsTo']]['lastName'] for e in emp if e['reportsTo']!='NULL'),9))
def under(m):
    out=set(); fr=[m]
    while fr:
        nx=[e['employeeID'] for e in emp if e['reportsTo'] in fr]; out|=set(nx); fr=nx
    return out
boss=[e['employeeID'] for e in emp if e['reportsTo']=='NULL'][0]
case("everyone under the top manager (named ends, any length)",'from m: Employee where not exists(join REPORTS_TO(report=m, manager=_)) join REPORTS_TO*(manager=m, report=e) select m.last, count(distinct e) as n', [[E[boss]['lastName'],len(under(boss))]])
# chain truth
def chain(last):
    cur=[e for e in emp if e['lastName']==last][0]; out=[]; i=0
    while cur['reportsTo']!='NULL':
        cur=E[cur['reportsTo']]; i+=1; out.append([cur['lastName'],i])
    return out
case("chain of command above one employee",'from e: Employee {last: "Suyama"} join REPORTS_TO*(report=e, manager=m) path p select m.last, length(p) as up order by up', chain("Suyama"))
chai=[p['productID'] for p in prod if p['productName']=='Chai'][0]
with_chai={d['orderID'] for d in det if d['productID']==chai}
case("bought together with Chai (one chain)",'from p: Product {name: "Chai"} join p in CONTAINS o out CONTAINS q select q.name, count(o) as n order by n desc, q.name limit 5',
     top(C(P[d['productID']]['productName'] for d in det if d['orderID'] in with_chai and d['productID']!=chai),5))
case("supplier countries for Beverages",'from c: Category {name: "Beverages"} join p IN_CATEGORY c join p SUPPLIED_BY s select s.country, count(distinct s) as n order by n desc, s.country',
     top(C(S[x]['country'] for x in {p['supplierID'] for p in prod if CAT[p['categoryID']]=='Beverages'}),99))
disc={p['productID'] for p in prod if p['discontinued']=='1'}
od=collections.defaultdict(set)
for d in det:
    if d['productID'] in disc: od[O[d['orderID']]['customerID']].add(d['orderID'])
case("orders with a discontinued product, per customer (group)",'from c: Customer left join ( join c PLACED o CONTAINS p where p.discontinued ) select c.id, count(distinct o) as n order by n desc, c.id limit 5',
     top({c:len(od.get(c,())) for c in CU},5))
case("customers with none of those (group, then where)",'from c: Customer left join ( join c PLACED o CONTAINS p where p.discontinued ) where o is None select count(c) as n', [[sum(1 for c in CU if not od.get(c))]])
late=sum(1 for o in orders if o['shippedDate']!='NULL' and o['shippedDate']>o['requiredDate'])
case("late, on time, not shipped (conditional)",'from o: Order select "open" if o.shipped is None else ("late" if o.shipped > o.required else "on time") as state, count(*) as n order by state',
     [["late",late],["on time",sum(1 for o in orders if o['shippedDate']!='NULL')-late],["open",sum(1 for o in orders if o['shippedDate']=='NULL')]])
qty=collections.defaultdict(C)
for d in det: qty[CAT[P[d['productID']]['categoryID']]][P[d['productID']]['productName']]+=int(d['quantity'])
case("best seller in each category (sub with limit)",'from c: Category sub ( join p IN_CATEGORY c join _ CONTAINS p as line select p.name as product, sum(line.quantity) as units order by units desc, product limit 1 ) select c.name, product, units order by c.name',
     [[k]+top(v,1)[0] for k,v in sorted(qty.items())])
same=C()
for o in orders:
    if E[o['employeeID']]['country']==CU[o['customerID']]['country']: same[E[o['employeeID']]['lastName']]+=1
case("sales to the employee's own country",'from e: Employee join e SOLD o join c PLACED o where c.country = e.country select e.last, count(o) as n order by n desc, e.last limit 3', top(same,3))
big=collections.defaultdict(list)
for d in det: big[d['orderID']].append(int(d['quantity']))
case("orders of 5+ lines, all over 20 units (collect, quantifier)",'from o: Order join o CONTAINS _ as line select o.id as id, collect(line.quantity) as qs where len(qs) >= 5 and all(q > 20 for q in qs) select count(*) as n',
     [[sum(1 for v in big.values() if len(v)>=5 and all(q>20 for q in v))]])
frt=collections.defaultdict(list)
for o in orders: frt[o['shipCountry']].append(float(o['freight']))
case("countries with average freight over 100 (having)",'from o: Order select o.ship_country, count(*) as n having avg(o.freight) > 100 order by o.ship_country', [[k,len(v)] for k,v in sorted(frt.items()) if sum(v)/len(v)>100])
def run(cy):
    o=subprocess.run(['docker','exec','-i','trail-data-test','cypher-shell','-u','neo4j','-p','trail-test-pw','--format','plain'],input=cy+';',capture_output=True,text=True)
    if o.returncode: return None,o.stderr.strip()[:300]
    return list(csv.reader(io.StringIO(o.stdout),skipinitialspace=True))[1:],None
def norm(v): return ('TRUE' if v else 'FALSE') if isinstance(v,bool) else ('NULL' if v is None else str(v))
T='./target/debug/trail'; bad=0; rt_bad=0
for n,t,truth in cases:
    c=subprocess.run([T,'compile','-s',SCHEMA,'-e',t],capture_output=True,text=True)
    if c.returncode: print('COMPILE FAIL',n,'\n',c.stderr); bad+=1; continue
    rows,err=run(c.stdout)
    if err: print('DB REJECTED',n,err,'\n',c.stdout); bad+=1; continue
    want=[[norm(v) for v in r] for r in truth]
    if rows!=want: print('DIFF',n,'\n  got ',rows,'\n  want',want,'\n',c.stdout); bad+=1; continue
    back=subprocess.run([T,'from-cypher','-e',c.stdout],capture_output=True,text=True)
    if back.returncode: print('ok, but no way back:',n,back.stderr.splitlines()[0]); rt_bad+=1; continue
    again=subprocess.run([T,'compile','-e',back.stdout],capture_output=True,text=True)
    rows2,err2=run(again.stdout) if not again.returncode else (None,again.stderr[:400])
    if rows2!=want: print('ok, but ROUND TRIP DIFFERS',n,err2 or rows2,'\n',back.stdout); rt_bad+=1; continue
    print('ok  ',n, rows if len(rows)<=2 else f'{len(rows)} rows, first {rows[0]}')
print(f'{len(cases)} queries, {bad} wrong, {rt_bad} round-trip problems')
sys.exit(1 if bad or rt_bad else 0)
