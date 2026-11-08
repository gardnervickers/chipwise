"""Author dimensionally consistent STEP cubes; no relabelled existing geometry.
The topology follows step-io 0.3.0 tests/builder_brep.rs box_faces. Each source
cube is exactly 25.4 mm across when its explicit length-unit graph is resolved.
"""
from pathlib import Path
import json,hashlib
out=Path(__file__).resolve().parents[1] / 'tests/fixtures/step-units'
out.mkdir(parents=True, exist_ok=True)
def cube(unit,size,offset=(0.,0.,0.)):
 rows=[]
 def add(body):
  rows.append(f'#{len(rows)+1}={body};');return f'#{len(rows)}'
 def point(p):return add("CARTESIAN_POINT('',("+','.join(str(float(v)) for v in p)+'))')
 def direction(p):return add("DIRECTION('',("+','.join(str(float(v)) for v in p)+'))')
 if unit=='inch':
  metre=add('(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.))')
  factor=add(f'LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),{metre})')
  dimensions=add('DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.)')
  length=add(f"(CONVERSION_BASED_UNIT('INCH',{factor}) LENGTH_UNIT() NAMED_UNIT({dimensions}))")
 elif unit=='derived-cm':
  cm=add('(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.))')
  element=add(f'DERIVED_UNIT_ELEMENT({cm},1.)');length=add(f'DERIVED_UNIT(({element}))')
 elif unit=='missing':length=None
 else:
  prefix={'mm':'.MILLI.','cm':'.CENTI.','metre':'$'}[unit]
  length=add(f'(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT({prefix},.METRE.))')
 angle=add('(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))')
 unitlist=','.join(([length] if length else [])+[angle])
 context=add(f"(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(({unitlist})) REPRESENTATION_CONTEXT('',''))")
 vertices=[];points=[];coords=[]
 for z in [0,1]:
  for y in [0,1]:
   for x in [0,1]:
    p=tuple(v*size+o for v,o in zip((x,y,z),offset));coords.append(p);cp=point(p);points.append(cp);vertices.append(add(f"VERTEX_POINT('',{cp})"))
 pairs=[(0,1),(2,3),(4,5),(6,7),(0,2),(1,3),(4,6),(5,7),(0,4),(1,5),(2,6),(3,7)]
 edges={}
 for a,b in pairs:
  axis=direction(tuple((coords[b][i]-coords[a][i])/size for i in range(3)))
  vector=add(f"VECTOR('',{axis},{float(size)})");line=add(f"LINE('',{points[a]},{vector})")
  edges[(a,b)]=add(f"EDGE_CURVE('',{vertices[a]},{vertices[b]},{line},.T.)")
 faces=[]
 specifications=[([0,2,3,1],(0,0,-1),(1,0,0)),([4,5,7,6],(0,0,1),(1,0,0)),([0,1,5,4],(0,-1,0),(1,0,0)),([2,6,7,3],(0,1,0),(1,0,0)),([0,4,6,2],(-1,0,0),(0,1,0)),([1,3,7,5],(1,0,0),(0,1,0))]
 for order,normal,x in specifications:
  oriented=[]
  for a,b in zip(order,order[1:]+order[:1]):
   edge=edges.get((a,b),edges.get((b,a)));sense='.T.' if (a,b) in edges else '.F.'
   oriented.append(add(f"ORIENTED_EDGE('',*,*,{edge},{sense})"))
  loop=add("EDGE_LOOP('',("+','.join(oriented)+'))');bound=add(f"FACE_OUTER_BOUND('',{loop},.T.)")
  axis=direction(normal);ref=direction(x);frame=add(f"AXIS2_PLACEMENT_3D('',{points[order[0]]},{axis},{ref})")
  plane=add(f"PLANE('',{frame})");faces.append(add(f"ADVANCED_FACE('',({bound}),{plane},.T.)"))
 shell=add("CLOSED_SHELL('',("+','.join(faces)+'))');solid=add(f"MANIFOLD_SOLID_BREP('',{shell})")
 axis=direction((0,0,1));ref=direction((1,0,0));origin=add(f"AXIS2_PLACEMENT_3D('',{points[0]},{axis},{ref})")
 representation=add(f"ADVANCED_BREP_SHAPE_REPRESENTATION('',({origin},{solid}),{context})")
 app=add("APPLICATION_CONTEXT('mechanical design')");pcontext=add(f"PRODUCT_CONTEXT('',{app},'mechanical')")
 product=add(f"PRODUCT('25.4mm cube {unit}','25.4mm cube {unit}','',({pcontext}))")
 formation=add(f"PRODUCT_DEFINITION_FORMATION('','',{product})");dcontext=add(f"PRODUCT_DEFINITION_CONTEXT('part definition',{app},'design')")
 definition=add(f"PRODUCT_DEFINITION('design','',{formation},{dcontext})");shape=add(f"PRODUCT_DEFINITION_SHAPE('','',{definition})")
 add(f'SHAPE_DEFINITION_REPRESENTATION({shape},{representation})')
 return "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('unit normalization fixture'),'2;1');\nFILE_NAME('cube','2026-11-06',('test'),('test'),'fixture author','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n"+'\n'.join(rows)+'\nENDSEC;\nEND-ISO-10303-21;\n'
receipt=[]
for unit,size in [('mm',25.4),('cm',2.54),('inch',1.),('metre',0.0254),('missing',25.4),('derived-cm',2.54)]:
 text=cube(unit,size);p=out/f'cube-{unit}.step';p.write_text(text)
 receipt.append({'unit':unit,'rawEdge':size,'expectedMmEdge':None if unit=='missing' else 25.4,'file':p.name,'sha256':hashlib.sha256(text.encode()).hexdigest()})
# Translate the actual authored geometry, including its frame origins, in source units.
for unit,size,offset in [('mm',25.4,(12.7,-7.62,5.08)),('cm',2.54,(1.27,-.762,.508))]:
 text=cube(unit,size,offset); name=f'cube-{unit}-translated.step'; (out/name).write_text(text)
 receipt.append({'unit':unit,'file':name,'rawEdge':size,'expectedMmEdge':25.4,
                 'expectedMmMin':[12.7,-7.62,5.08],'sha256':hashlib.sha256(text.encode()).hexdigest()})
# Two products retain distinct topology/source IDs but use the one qualified physical context.
a=cube('mm',25.4); b=cube('mm',12.7,(50.,0.,0.))
data=lambda t:t.split('DATA;')[1].split('ENDSEC;')[0]
import re
one=data(a); maximum=max(map(int,re.findall(r'#(\d+)',one)))
two=data(b); shift=maximum+1
context=int(re.search(r'#(\d+)=\(GEOMETRIC_REPRESENTATION_CONTEXT',two)[1])
two=re.sub(r'#(\d+)',lambda m:f'#{int(m[1])+shift}',two)
two=re.sub(rf'^#{context+shift}=.*;\n','',two,flags=re.M)
two=two.replace(f',#{context+shift});',f',#{context});')
text=a.split('DATA;')[0]+'DATA;'+one+two+'ENDSEC;\nEND-ISO-10303-21;\n'
name='cubes-mm-shared-context.step'; (out/name).write_text(text)
receipt.append({'unit':'mm','file':name,'parts':2,'expectedMmEdges':[25.4,12.7],
                'sha256':hashlib.sha256(text.encode()).hexdigest()})
(out/'fixture-receipt.json').write_text(json.dumps(receipt,indent=2)+'\n')
print(json.dumps(receipt,indent=2))

# An independently authored quarter-frustum cone face. Its angle is a geometric
# parameter (pi/4), and its circular edges also exercise curve conversion.
import math

def cone(unit):
 scale={'mm':1.,'cm':.1}[unit]
 rows=[]
 def add(body): rows.append(f'#{len(rows)+1}={body};'); return f'#{len(rows)}'
 def cp(p): return add("CARTESIAN_POINT('',("+','.join(str(float(x)) for x in p)+'))')
 def direction(p): return add("DIRECTION('',("+','.join(str(float(x)) for x in p)+'))')
 length=add(f"(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT({'.MILLI.' if unit=='mm' else '.CENTI.'},.METRE.))")
 angle=add('(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))')
 ctx=add(f"(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},{angle})) REPRESENTATION_CONTEXT('',''))")
 z=direction((0,0,1));x=direction((1,0,0))
 origin=cp((0,0,0)); frame=add(f"AXIS2_PLACEMENT_3D('',{origin},{z},{x})")
 toporigin=cp((0,0,5*scale));topframe=add(f"AXIS2_PLACEMENT_3D('',{toporigin},{z},{x})")
 r1,r2=10*scale,15*scale
 pts=[(r1,0,0),(0,r1,0),(0,r2,5*scale),(r2,0,5*scale)]
 cps=[cp(p) for p in pts];vs=[add(f"VERTEX_POINT('',{p})") for p in cps]
 c1=add(f"CIRCLE('',{frame},{r1})");c2=add(f"CIRCLE('',{topframe},{r2})")
 e1=add(f"EDGE_CURVE('',{vs[0]},{vs[1]},{c1},.T.)")
 def line(a,b):
  vec=tuple(pts[b][i]-pts[a][i] for i in range(3)); norm=math.sqrt(sum(v*v for v in vec))
  d=direction(tuple(v/norm for v in vec));v=add(f"VECTOR('',{d},{norm})");return add(f"LINE('',{cps[a]},{v})")
 line1=line(1,2);e2=add(f"EDGE_CURVE('',{vs[1]},{vs[2]},{line1},.T.)")
 e3=add(f"EDGE_CURVE('',{vs[3]},{vs[2]},{c2},.T.)")
 line2=line(3,0);e4=add(f"EDGE_CURVE('',{vs[3]},{vs[0]},{line2},.T.)")
 edges=[add(f"ORIENTED_EDGE('',*,*,{e},{sense})") for e,sense in [(e1,'.T.'),(e2,'.T.'),(e3,'.F.'),(e4,'.T.')]]
 loop=add("EDGE_LOOP('',("+','.join(edges)+'))');bound=add(f"FACE_OUTER_BOUND('',{loop},.T.)")
 surf=add(f"CONICAL_SURFACE('',{frame},{r1},{math.pi/4})");face=add(f"ADVANCED_FACE('',({bound}),{surf},.T.)")
 shell=add(f"OPEN_SHELL('',({face}))");model=add(f"SHELL_BASED_SURFACE_MODEL('',({shell}))")
 rep=add(f"MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',({frame},{model}),{ctx})")
 app=add("APPLICATION_CONTEXT('mechanical design')");pc=add(f"PRODUCT_CONTEXT('',{app},'mechanical')")
 prod=add(f"PRODUCT('quarter cone {unit}','quarter cone {unit}','',({pc}))");form=add(f"PRODUCT_DEFINITION_FORMATION('','',{prod})")
 dc=add(f"PRODUCT_DEFINITION_CONTEXT('part definition',{app},'design')");pd=add(f"PRODUCT_DEFINITION('design','',{form},{dc})")
 ps=add(f"PRODUCT_DEFINITION_SHAPE('','',{pd})");add(f"SHAPE_DEFINITION_REPRESENTATION({ps},{rep})")
 return cube('mm',25.4).split('DATA;')[0]+'DATA;\n'+'\n'.join(rows)+'\nENDSEC;\nEND-ISO-10303-21;\n'
for unit in ['mm','cm']:
 text=cone(unit);name=f'cone-radian-{unit}.step';(out/name).write_text(text)
 receipt.append({'unit':unit,'file':name,'expectedMmBounds':[[0.,0.,0.],[15.,15.,5.]],
                 'semiAngleRadians':math.pi/4,'expectedAreaMm2':(10+15)/2*(math.pi/2)*math.sqrt(50),
                 'sha256':hashlib.sha256(text.encode()).hexdigest()})
(out/'fixture-receipt.json').write_text(json.dumps(receipt,indent=2)+'\n')
# Typed angular trims force Reader's separate step-io NURBS curve fallback:
# analytic Reader::curve/conic do not handle TRIMMED_CURVE.
for unit in ['mm','cm']:
 text=cone(unit)
 circles=re.findall(r'#(\d+)=CIRCLE\(',text)
 rows=[]
 for i, cid in enumerate(circles):
  tid=9000+i
  text=re.sub(r'(EDGE_CURVE\([^\n]*,)#'+cid+r'(,\.T\.\))',rf'\g<1>#{tid}\2',text)
  rows.append(f"#{tid}=TRIMMED_CURVE('',#{cid},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE({math.pi/2})),.T.,.PARAMETER.);")
 text=text.replace('ENDSEC;\nEND-ISO','\n'.join(rows)+'\nENDSEC;\nEND-ISO')
 name=f'cone-trimmed-radian-{unit}.step';(out/name).write_text(text)
 receipt.append({'unit':unit,'file':name,'semiAngleRadians':math.pi/4,'trimAngleRadians':math.pi/2,
                 'expectedMmBounds':[[0.,0.,0.],[15.,15.,5.]],'expectedAreaMm2':(10+15)/2*(math.pi/2)*math.sqrt(50),
                 'nativePath':'TRIMMED_CURVE -> step-io arc_from_trims/to_nurbs -> Reader Curve::Nurbs',
                 'sha256':hashlib.sha256(text.encode()).hexdigest()})
(out/'fixture-receipt.json').write_text(json.dumps(receipt,indent=2)+'\n')
