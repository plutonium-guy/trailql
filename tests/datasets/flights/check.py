"""OpenFlights: every query is answered twice, by Trail through Neo4j and by
plain Python over the downloaded files. Run by scripts/dataset-test.sh.

    check.py DATA_DIR SCHEMA_FILE
"""
import csv, subprocess, sys, io, collections
D=sys.argv[1]; SCHEMA=sys.argv[2]; C=collections.Counter
A={}
for r in csv.reader(open(f'{D}/airports.dat',encoding='utf-8')):
    A[int(r[0])]=dict(id=int(r[0]),name=r[1],city=r[2],country=r[3],iata=None if r[4]=='\\N' else r[4],alt=int(r[8]))
RT=[]
for r in csv.reader(open(f'{D}/routes.dat',encoding='utf-8')):
    if r[3]!='\\N' and r[5]!='\\N' and int(r[3]) in A and int(r[5]) in A: RT.append((int(r[3]),int(r[5]),r[0],int(r[7])))
by_iata={a['iata']:k for k,a in A.items() if a['iata']}
out=collections.defaultdict(list)
for a,b,al,st in RT: out[a].append((b,al,st))
outc=C(a for a,b,_,_ in RT)
hubs={a for a,n in outc.items() if n>=200}
pairs={(a,b) for a,b,_,_ in RT}
def top(c,n): return [[k,v] for k,v in sorted(c.items(), key=lambda kv:(-kv[1],kv[0]))[:n]]
def bfs(src,dst):
    dist={src:0}; ways={src:1}; fr=[src]
    while fr:
        if dst in dist: return dist[dst], ways[dst]
        nx=[]
        for u in fr:
            for v,_,_ in out[u]:
                if v not in dist: dist[v]=dist[u]+1; ways[v]=0; nx.append(v)
                if dist[v]==dist[u]+1: ways[v]+=ways[u]
        fr=list(dict.fromkeys(nx))
    return None,0
LHR,GKA,KEF=by_iata['LHR'],by_iata['GKA'],by_iata['KEF']
cases=[]
def case(n,t,truth,flags=()): cases.append((n,t,truth,flags))
case("airports per country",'from a: Airport join a IN_COUNTRY c select c.name, count(a) as n order by n desc, c.name limit 5', top(C(a['country'] for a in A.values()),5))
case("busiest origins (named ends)",'from a: Airport join ROUTE(origin=a, destination=_) select a.iata, count(*) as n order by n desc, a.iata limit 5', top(C(A[a]['iata'] for a,_,_,_ in RT),5))
case("busiest destinations (named ends, other order)",'from a: Airport join ROUTE(destination=a, origin=_) select a.iata, count(*) as n order by n desc, a.iata limit 5', top(C(A[b]['iata'] for _,b,_,_ in RT),5))
case("nonstop from LHR",'from a: Airport {iata: "LHR"} join ROUTE(origin=a, destination=b) select count(distinct b) as n', [[len({b for b,_,_ in out[LHR]})]])
case("one-way pairs from LHR (exists with named ends)",'from a: Airport {iata: "LHR"} join ROUTE(origin=a, destination=b) where not exists(join ROUTE(origin=b, destination=a)) select count(distinct b) as n', [[len({b for b,_,_ in out[LHR] if (b,LHR) not in pairs})]])
d,w=bfs(GKA,KEF)
case("shortest path GKA to KEF",'from a: Airport {iata: "GKA"}, b: Airport {iata: "KEF"} shortest join a out ROUTE b path p select length(p) as hops', [[d]])
case("all shortest paths GKA to KEF",'from a: Airport {iata: "GKA"}, b: Airport {iata: "KEF"} all shortest join a out ROUTE b path p select count(p) as ways, min(length(p)) as hops', [[w,d]])
r2=set()
for b,_,_ in out[GKA]:
    r2.add(b)
    for c,_,_ in out[b]: r2.add(c)
case("within two flights of GKA (named ends, length)",'from a: Airport {iata: "GKA"} join ROUTE*1..2(origin=a, destination=b) select count(distinct b) as n', [[len(r2)]])
case("airlines by routes (relationship property)",'from a: Airport join a out ROUTE _ as r select r.airline, count(*) as n order by n desc, r.airline limit 5', top(C(al for _,_,al,_ in RT),5))
case("hubs (two labels)",'from h: Airport & Hub join h IN_COUNTRY c select c.name, count(h) as n order by n desc, c.name limit 3', top(C(A[h]['country'] for h in hubs),3))
case("domestic routes",'from c: Country {name: "Iceland"} join a IN_COUNTRY c join ROUTE(origin=a, destination=b) join b IN_COUNTRY c select count(*) as n', [[sum(1 for a,b,_,_ in RT if A[a]['country']=='Iceland'==A[b]['country'])]])
case("like + between",'from a: Airport where a.name like "%International%" and a.altitude between 5000 and 9000 select count(*) as n', [[sum(1 for a in A.values() if 'International' in a['name'] and 5000<=a['alt']<=9000)]])
used={a for a,_,_,_ in RT}|{b for _,b,_,_ in RT}
case("airports with no routes (left join, where null)",'from a: Airport left join a any ROUTE b where b is None select count(a) as n', [[len(A)-len(used)]])
s2=set()
for b,_,st in out[LHR]:
    if st==0: continue
    s2.add(b)
case("routes with a stop from LHR",'from a: Airport {iata: "LHR"} join ROUTE(origin=a, destination=b) as r where r.stops > 0 select count(distinct b) as n', [[len(s2)]])
n0=set()
for b,_,s1 in out[GKA]:
    for c,_,s2_ in out[b]:
        if s1==0 and s2_==0: n0.add(c)
case("two nonstop legs from GKA (list of relationships)",'from a: Airport {iata: "GKA"} join ROUTE*2(origin=a, destination=b) as rs where all(r.stops == 0 for r in rs) select count(distinct b) as n', [[len(n0)]])
cc=C()
for a,b,_,_ in RT:
    if A[a]['country']=='Iceland' and A[b]['country']!='Iceland': cc[A[b]['country']]+=1
case("countries served from Iceland (chain)",'from c: Country {name: "Iceland"} join a IN_COUNTRY c join a out ROUTE b out IN_COUNTRY d where d <> c select d.name, count(*) as n order by n desc, d.name limit 5', top(cc,5))
case("comprehension over a path",'from a: Airport {iata: "GKA"}, b: Airport {iata: "KEF"} shortest join a out ROUTE b path p select len([n for n in nodes(p) if n is Hub]) >= 0 as ok, nodes(p)[0].iata as first, nodes(p)[-1].iata as last', [[True,'GKA','KEF']])
def run(cy):
    o=subprocess.run(['docker','exec','-i','trail-data-test','cypher-shell','-u','neo4j','-p','trail-test-pw','--format','plain'],input=cy+';',capture_output=True,text=True)
    if o.returncode: return None,o.stderr.strip()[:300]
    return list(csv.reader(io.StringIO(o.stdout),skipinitialspace=True))[1:],None
def norm(v): return ('TRUE' if v else 'FALSE') if isinstance(v,bool) else ('NULL' if v is None else str(v))
T='./target/debug/trail'; bad=0; rt_bad=0
for n,t,truth,flags in cases:
    c=subprocess.run([T,'compile','-s',SCHEMA,'-e',t,*flags],capture_output=True,text=True)
    if c.returncode: print('COMPILE FAIL',n,'\n',c.stderr); bad+=1; continue
    rows,err=run(c.stdout)
    if err: print('DB REJECTED',n,err,'\n',c.stdout); bad+=1; continue
    want=[[norm(v) for v in r] for r in truth]
    if rows!=want: print('DIFF',n,'\n  got ',rows,'\n  want',want,'\n',c.stdout); bad+=1; continue
    # Cypher -> Trail -> Cypher must give the same rows
    back=subprocess.run([T,'from-cypher','-e',c.stdout],capture_output=True,text=True)
    if back.returncode: print('ok, but no way back:',n,back.stderr.splitlines()[0]); rt_bad+=1; continue
    again=subprocess.run([T,'compile','-e',back.stdout,*flags],capture_output=True,text=True)
    rows2,err2=run(again.stdout) if not again.returncode else (None,again.stderr[:300])
    if rows2!=want: print('ok, but ROUND TRIP DIFFERS',n,err2 or rows2,'\n',back.stdout); rt_bad+=1; continue
    print('ok  ',n, rows if len(rows)<=2 else f'{len(rows)} rows, first {rows[0]}')
print(f'{len(cases)} queries, {bad} wrong, {rt_bad} round-trip problems')
sys.exit(1 if bad or rt_bad else 0)
