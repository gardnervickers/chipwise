import sys,re,collections
def load(p):
    d=collections.defaultdict(lambda:{'scale':[], 'node':[]})
    for l in open(p):
        m=re.match(r'xplat face (\d+) (scale|node) (.*)',l)
        if m: d[int(m[1])][m[2]].append(m[3].strip())
    return d
def dig(p):
    return {int(m[1]):l.strip() for l in open(p) if (m:=re.match(r'face (\d+) ',l))}
for s in sys.argv[2:]:
    a=load(f"{sys.argv[1]}/diag/diag-{s}.stderr"); x=load(f"{sys.argv[1]}/base/xplat/x86/diag/diag-{s}.stderr")
    da=dig(f"{sys.argv[1]}/diag/diag-{s}.stdout"); dx=dig(f"{sys.argv[1]}/base/xplat/x86/diag/diag-{s}.stdout")
    faces=sorted(set(a)|set(x)); sc=[f for f in faces if a[f]['scale']!=x[f]['scale']]
    nd=[f for f in faces if a[f]['scale']==x[f]['scale'] and a[f]['node']!=x[f]['node']]
    same_in=[f for f in faces if f not in sc and f not in nd]
    dg=[f for f in sorted(set(da)|set(dx)) if da.get(f)!=dx.get(f)]
    print(f"{s}: curved faces {len(faces)}; scale differs {sc}; scale same but nodes differ {nd}; inputs identical {len(same_in)}; digest/total lines differing {dg}")
    tot=[l for l in open(f"{sys.argv[1]}/diag/diag-{s}.stdout") if not l.startswith('face ')]; totx=[l for l in open(f"{sys.argv[1]}/base/xplat/x86/diag/diag-{s}.stdout") if not l.startswith('face ')]
    if tot!=totx: print("  totals arm", tot, "x86", totx)
    for f in dg[:3]: print("  arm", da.get(f)); print("  x86", dx.get(f))
    if sc: f=sc[0]; print("  e.g. face",f,"arm scale",a[f]['scale'][0][:80],"\n            x86 scale",x[f]['scale'][0][:80])
