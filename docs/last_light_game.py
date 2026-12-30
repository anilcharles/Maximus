"""Makes target/last_light/game.json, what the walkable Last Light is played in: the maze of
assets/last_light/level.json built from modelled stones, the traveller, the embers and the shades.

    python3 docs/last_light_game.py
    cargo run --release -- --last-light

The stones and figures are made here, in the mesh format of the editor. The surfaces of the stones,
the fire pits, rocks, barrels and crates are downloaded from https://polyhaven.com, which are CC0.
Needs Pillow, which docs/forest.py uses.
"""

import json
import math
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import forest  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
random.seed(7)
objs, mats = [], []
OUT = ROOT / "target" / "last_light"
forest.OUT = OUT
MODELS = ["stone_fire_pit", "rock_moss_set_01", "rock_moss_set_02", "wine_barrel_01", "wooden_crate_02"]
WALL, GROUND = "mossy_rock", "cobblestone_floor_04"
images = []

def surface(name):
    """Downloads a surface, and returns the ids of its color, bumps and roughness in the scene."""
    files = json.loads(forest.get(f"https://api.polyhaven.com/files/{name}"))
    ids = []
    for kind in ["Diffuse", "nor_gl", "Rough"]:
        forest.download(files[kind][forest.SIZE]["jpg"], OUT / name / f"{kind}.jpg")
        images.append(dict(id=len(images)+1, name=f"{name} {kind}", file=f"{name}/{kind}.jpg"))
        ids.append(len(images))
    return ids

for name in MODELS:
    forest.model(name, None)
SURFACES = {name: surface(name) for name in [WALL, GROUND]}

def scanned(i, name, of, tint, tiling):
    """A material from a downloaded surface. Modelled meshes have one image for each meter."""
    color, bumps, rough = SURFACES[of]
    nodes = [{"id": 1, "kind": "Material"},
             {"id": 2, "kind": "TextureCoordinate", "settings": {"u_tiling": tiling, "v_tiling": tiling}},
             {"id": 3, "kind": "TextureSample", "settings": {"image": color, "read_as": "Color"}},
             {"id": 4, "kind": "TextureSample", "settings": {"image": bumps, "read_as": "Normal"}},
             {"id": 5, "kind": "TextureSample", "settings": {"image": rough, "read_as": "Linear"}},
             {"id": 6, "kind": "Constant3Vector", "settings": {"value": tint}},
             {"id": 7, "kind": "Multiply"}]
    wire = lambda a, out, b, into: {"from": a, "output": out, "to": b, "input": into}
    wires = [wire(2, "out", 3, "uvs"), wire(2, "out", 4, "uvs"), wire(2, "out", 5, "uvs"),
             wire(3, "rgb", 7, "a"), wire(6, "out", 7, "b"), wire(7, "out", 1, "base_color"),
             wire(4, "rgb", 1, "normal"), wire(5, "r", 1, "roughness")]
    mats.append({"id": i, "name": name, "source": {"nodes": {"graph": {"nodes": nodes, "wires": wires}}}})
    return i

def sub(a, b): return [a[i] - b[i] for i in range(3)]
def add_mesh(name, pts, faces, pos=(0,0,0), rot=(0,0,0), mat=None, smooth=35, **kw):
    o = dict(name=name, shape="cube", position=list(pos), rotation=list(rot), scale=[1,1,1],
             mesh=dict(points=pts, faces=faces, smooth=smooth))
    if mat: o["material"] = mat
    o.update(kw); objs.append(o)

# --- materials: mottled from two layers of the engine's Noise node
def material(i,name,c1,c2,rough,scale,glow=None):
    n=[{"id":1,"kind":"Material","settings":{"roughness":rough}},
       {"id":2,"kind":"Constant3Vector","settings":{"value":c1}},
       {"id":3,"kind":"Constant3Vector","settings":{"value":c2}},
       {"id":4,"kind":"Noise","settings":{"scale":scale,"levels":6,"output_min":-0.6,"output_max":1.6}},
       {"id":5,"kind":"Clamp"},{"id":6,"kind":"Lerp"},
       {"id":7,"kind":"Noise","settings":{"scale":scale*9,"levels":4,"output_min":0.55,"output_max":1.45}},
       {"id":8,"kind":"Multiply"}]
    w=lambda a,b,c,o="out":{"from":a,"output":o,"to":b,"input":c}
    wires=[w(4,5,"input"),w(2,6,"a"),w(3,6,"b"),w(5,6,"alpha"),w(6,8,"a"),w(7,8,"b"),w(8,1,"base_color")]
    if glow:
        n.append({"id":9,"kind":"Constant3Vector","settings":{"value":glow}}); wires.append(w(9,1,"emissive_color"))
    mats.append({"id":i,"name":name,"source":{"nodes":{"graph":{"nodes":n,"wires":wires}}}})
    return i
STONE=scanned(1,"Stone",WALL,[.9,.86,.86],.6)
MOSS=scanned(2,"Mossy stone",WALL,[.78,.84,.7],.6)
FLOOR=scanned(3,"Flagstone",WALL,[.6,.56,.5],.45)
DIRT=scanned(4,"Ground",GROUND,[.45,.4,.34],.5)
CLOTH=material(5,"Cloak",[.10,.025,.02],[.20,.05,.03],.9,6)
LEATHER=material(6,"Leather",[.05,.03,.018],[.13,.08,.045],.7,9)
IRON=material(7,"Iron",[.03,.028,.026],[.09,.07,.05],.45,12)
SKIN=material(8,"Skin",[.35,.2,.13],[.48,.3,.2],.7,10)
SHADE=material(9,"Shade",[.004,.003,.008],[.03,.015,.06],.85,4)

# --- modeled stone block: a subdivided, rounded, roughened box
def block(sx,sy,sz,rough=.025,bevel=.06,n=5):
    pts=[];index={};faces=[]
    off=[random.uniform(0,50) for _ in range(3)]
    def noise(p):
        x,y,z=(p[i]*7+off[i] for i in range(3))
        return math.sin(x*1.3+y*.7)*math.sin(y*1.9-z*1.1)+.6*math.sin(z*3.1+x*2.3)*math.sin(x*2.9-y*3.3)
    half=[sx/2,sy/2,sz/2]
    def vert(k):
        if k not in index:
            p=[(k[i]/n*2-1) for i in range(3)]
            def warp(t,h):   # put the second grid line near the edge
                a=abs(t); b=min(bevel/h,.45)
                m=(n-2)/n
                a = a/m*(1-b) if a<=m+1e-6 else 1
                return math.copysign(a,t)*h
            q=[warp(p[i],half[i]) for i in range(3)]
            inner=[max(-half[i]+bevel,min(half[i]-bevel,q[i])) for i in range(3)]
            d=sub(q,inner); l=math.sqrt(sum(v*v for v in d)) or 1
            q=[inner[i]+d[i]/l*bevel for i in range(3)]
            e=noise(q)*rough
            q=[q[i]+d[i]/l*e+random.uniform(-rough,rough)*.3 for i in range(3)]
            index[k]=len(pts);pts.append(q)
        return index[k]
    for axis in range(3):
        u,v=(axis+1)%3,(axis+2)%3
        for side in (0,n):
            for a in range(n):
                for b in range(n):
                    f=[]
                    for da,db in ((0,0),(1,0),(1,1),(0,1)):
                        k=[0,0,0];k[axis]=side;k[u]=a+da;k[v]=b+db
                        f.append(vert(tuple(k)))
                    faces.append(f if side==n else f[::-1])
    return pts,faces

def lathe(profile,seg=28,ripple=0,folds=9,squash=1,tatter=0):
    pts=[];faces=[];rows=len(profile)
    for j,(r,y) in enumerate(profile):
        for i in range(seg):
            a=i/seg*math.tau
            f=1+ripple*math.sin(a*folds+j*.35)*(1-j/rows)
            yy=y+(random.uniform(-tatter,tatter) if j==0 else 0)
            pts.append([math.cos(a)*r*f,yy,math.sin(a)*r*f*squash])
    for j in range(rows-1):
        for i in range(seg):
            a=j*seg+i;b=j*seg+(i+1)%seg
            faces.append([a,a+seg,b+seg,b])
    faces.append(list(range(seg)))
    faces.append([(rows-1)*seg+i for i in range(seg)][::-1])
    return pts,faces

def rock(r,squash=.7,seg=14,rows=9):
    off=random.uniform(0,9)
    pts=[];faces=[]
    for j in range(rows+1):
        t=math.pi*(j/rows*.98+.01)
        for i in range(seg):
            a=i/seg*math.tau
            d=r*(1+.28*math.sin(3*a+off)*math.sin(2*t+off)+random.uniform(-.14,.14))
            pts.append([d*math.sin(t)*math.cos(a),-d*math.cos(t)*squash,d*math.sin(t)*math.sin(a)])
    for j in range(rows):
        for i in range(seg):
            a=j*seg+i;b=j*seg+(i+1)%seg
            faces.append([a,a+seg,b+seg,b])
    faces.append(list(range(seg)));faces.append([rows*seg+i for i in range(seg)][::-1])
    return pts,faces

count=0
def stone(x,y,z,sx,sy,sz,mat=None,yaw=0,**kw):
    global count;count+=1
    add_mesh(f"Block {count}",*block(sx,sy,sz,**kw),pos=(x,y,z),rot=(random.uniform(-.8,.8),yaw+random.uniform(-1.5,1.5),random.uniform(-.8,.8)),
      mat=mat or (MOSS if random.random()<(.55 if y<.6 else .12) else STONE),smooth=40)

def part(name,mesh,pos,mat,rot=(0,0,0),smooth=50,**kw): add_mesh(name,*mesh,pos=pos,rot=rot,mat=mat,smooth=smooth,**kw)
hx,hz=0,0
for s in (-1,1):
    part(f"Boot {s}",lathe([(.09,0),(.11,.05),(.085,.14),(.075,.34)],squash=1.5),(hx+s*.13,0,hz+(.06 if s<0 else -.08)),LEATHER)
part("Cloak",lathe([(.44,.16),(.40,.3),(.32,.6),(.25,.9),(.23,1.1),(.28,1.3),(.25,1.42),(.11,1.5)],seg=72,ripple=.13,folds=11,squash=.72,tatter=.05),(hx,0,hz),CLOTH)
part("Belt",lathe([(.245,0),(.262,.02),(.245,.07)],squash=.76),(hx,.9,hz),LEATHER)
part("Hood",lathe([(.12,0),(.19,.06),(.21,.17),(.17,.28),(.09,.35),(.01,.40)],seg=40,ripple=.05,squash=1.08),(hx,1.45,hz+.01),CLOTH)
part("Satchel",block(.26,.24,.13,.01,.05),(hx-.2,.84,hz+.19),LEATHER,rot=(0,-14,8))
def limb(name,a,b,r0,r1,mat):
    d=sub(b,a);l=math.sqrt(sum(v*v for v in d));d=[v/l for v in d]
    u=[d[2],0,-d[0]];n=math.hypot(u[0],u[2]) or 1;u=[v/n for v in u]
    v=[d[1]*u[2]-d[2]*u[1],d[2]*u[0]-d[0]*u[2],d[0]*u[1]-d[1]*u[0]]
    pts=[];faces=[];seg=14
    for j,(t,r) in enumerate(((0,r0*.8),(.08,r0),(.92,r1),(1,r1*.8))):
        for i in range(seg):
            an=i/seg*math.tau
            pts.append([a[k]+d[k]*l*t+(u[k]*math.cos(an)-v[k]*math.sin(an))*r for k in range(3)])
    for j in range(3):
        for i in range(seg):
            p=j*seg+i;q=j*seg+(i+1)%seg;faces.append([p,q,q+seg,p+seg])
    faces.append(list(range(seg))[::-1]);faces.append([3*seg+i for i in range(seg)])
    part(name,(pts,faces),(0,0,0),mat)
limb("Upper arm",(hx+.23,1.33,hz),(hx+.45,1.12,hz-.08),.09,.07,CLOTH)
limb("Forearm",(hx+.45,1.12,hz-.08),(hx+.62,1.2,hz-.32),.07,.05,CLOTH)
part("Hand",rock(.055,.9,10,6),(hx+.63,1.2,hz-.34),SKIN)
limb("Other arm",(hx-.23,1.33,hz),(hx-.33,.86,hz+.02),.085,.055,CLOTH)
lx,ly,lz=hx+.64,.9,hz-.35
limb("Handle",(lx,ly+.2,lz),(lx,1.17,lz),.018,.018,IRON)
part("Lantern base",lathe([(.09,0),(.11,.02),(.08,.05)],seg=6),(lx,ly-.16,lz),IRON,smooth=10)
part("Lantern roof",lathe([(.13,0),(.07,.05),(.02,.09)],seg=6),(lx,ly+.12,lz),IRON,smooth=10)
for i in range(6):
    a=i/6*math.tau
    limb(f"Bar {i}",(lx+math.cos(a)*.085,ly-.12,lz+math.sin(a)*.085),(lx+math.cos(a)*.085,ly+.13,lz+math.sin(a)*.085),.012,.012,IRON)

def glowing(name,mesh,pos,color,glow,smooth=60): add_mesh(name,*mesh,pos=pos,color=color,glow=glow,smooth=smooth,roughness=1)
def lamp(name,pos,color,power,reach): objs.append(dict(name=name,shape="lamp",position=list(pos),color=color,power=power,reach=reach,scale=[.05,.05,.05]))
glowing("Lantern flame",lathe([(.012,0),(.045,.04),(.028,.1),(.004,.16)],seg=10),(lx,ly-.09,lz),[1,.55,.15],4)

# Everything so far is the traveller, around the middle of the floor under them.
for o in objs: o["group"] = "hero"
lamp("Lantern", (lx, ly, lz), [1,.66,.34], 9, 12)
objs[-1]["group"] = "hero"

level = json.loads((ROOT / "assets/last_light/level.json").read_text())
named = lambda kind: [o for o in level["objects"] if o["name"].split()[0] == kind]

def masonry(x0, z0, x1, z1, courses=3, height=.46, thick=.34):
    """A wall face of single stones from one point to another."""
    dx, dz = x1-x0, z1-z0; length = math.hypot(dx, dz)
    yaw = -math.degrees(math.atan2(dz, dx)); ux, uz = dx/length, dz/length
    for c in range(courses):
        s = -.4 if c % 2 else 0
        while s < length - .05:
            w = random.uniform(.65, 1.25); a = max(s, 0); b = min(s+w, length); s += w
            if b - a < .2: continue
            m = (a+b)/2
            stone(x0+ux*m, c*height+height/2, z0+uz*m, b-a-.02, height-.02,
                  thick+random.uniform(-.05,.05), yaw=yaw, rough=.02, n=4)

for wall in named("Wall"):
    x, _, z = wall["position"]; w, _, d = wall["scale"]
    l, r, f, b = x-w/2+.17, x+w/2-.17, z-d/2+.17, z+d/2-.17
    masonry(l, b, r, b); masonry(l, f, r, f); masonry(l, f+.17, l, b-.17); masonry(r, f+.17, r, b-.17)
    add_mesh("Core", *block(w-.55, 1.25, d-.55, .02, .05, 3), pos=(x, .62, z), mat=DIRT)

add_mesh("Ground", [[-24,0,-20],[-24,0,20],[24,0,20],[24,0,-20]], [[0,1,2,3]], pos=(0,-.03,0), mat=DIRT)
z = 9.6
while z > -9.6:
    d = random.uniform(.7, 1.05); x = -13.6
    while x < 13.6:
        w = min(random.uniform(.7, 1.3), 13.6-x)
        stone(x+w/2, random.uniform(-.075,-.04), z-d/2, w-.045, .14, d-.045,
              mat=MOSS if random.random() < .1 else FLOOR, rough=.012, bevel=.035, n=3)
        x += w
    z -= d
def put(label, name, x, z, turn=0.0, scale=1.0, y=0.0, piece=0):
    objs.append(dict(name=label, shape="model", model=f"{name}/{name}.gltf", piece=piece,
                     position=[x, y, z], rotation=[0, turn, 0], scale=[scale]*3, group=""))

for i in range(220):
    wall = random.choice(named("Wall")); x, _, z = wall["position"]; w, _, d = wall["scale"]
    px, pz = x+random.uniform(-w/2,w/2), z+random.choice((-1,1))*(d/2+.08)
    if d > w: px, pz = x+random.choice((-1,1))*(w/2+.08), z+random.uniform(-d/2,d/2)
    put("Rubble", f"rock_moss_set_0{random.choice((1,2))}", px, pz, random.uniform(0,360),
        random.uniform(.1,.3), -.03, random.randrange(6))
for x, z, name, turn in [(-3,-8.7,"wine_barrel_01",30), (-3.9,-8.65,"wooden_crate_02",12),
                         (8.7,-8.7,"wine_barrel_01",0), (-12.8,8.7,"wooden_crate_02",40)]:
    put("Store", name, x, z, turn, .9)
for o in objs:
    o.setdefault("group", "")

def group(name, make):
    first = len(objs); make()
    for o in objs[first:]: o["group"] = name

def fire(n, x, z, power):
    for i in range(9):
        a, r = random.uniform(0,6.3), random.uniform(0,.2)
        glowing(f"Flame {n} {i}", lathe([(.005,0),(.06,.08),(.035,.2),(.014,.33),(.001,.46)], seg=8, ripple=.3, folds=3),
                (x+math.cos(a)*r, .12, z+math.sin(a)*r), [1,random.uniform(.2,.42),.02], random.uniform(1.0,2.2))
        glowing(f"Coal {n} {i}", rock(.07), (x+math.cos(a)*r*1.3, .12, z+math.sin(a)*r*1.3), [1,.12,.01], 1.6)
    lamp(f"Fire {n}", (x,.75,z), [1,.45,.14], power, 11)

for n, (x, z) in enumerate([(-12.4, -8.4), (12.4, -8.4), (-1.2, -8.55), (-12.4, 8.4), (4.6, -.6)]):
    put("Fire pit", "stone_fire_pit", x, z, random.uniform(0,360), .9)
    fire(n, x, z, 7)

def make_ember(i, x, z):
    glowing(f"Ember {i}", rock(.13,1.3,7,5), (x,.6,z), [1,.42,.05], 3.5, smooth=0)
    for k in range(12):
        glowing(f"Spark {i} {k}", rock(random.uniform(.008,.018),1,5,3),
                (x+random.uniform(-.2,.2), random.uniform(.4,1.2), z+random.uniform(-.2,.2)), [1,.4,.05], 4)
    lamp(f"Ember light {i}", (x,.75,z), [1,.42,.1], 3, 6)
for i, e in enumerate(named("Ember")):
    group(f"ember {i}", lambda: make_ember(i, e["position"][0], e["position"][2]))

def make_shade():
    sx,sz=0,0
    part("Shade body",lathe([(.5,.25),(.36,.55),(.24,1.0),(.3,1.4),(.34,1.6),(.14,1.75)],seg=60,ripple=.3,folds=13,squash=.7,tatter=.22),(sx,0,sz),SHADE)
    part("Shade hood",lathe([(.16,0),(.25,.1),(.26,.24),(.17,.38),(.02,.46)],seg=36,ripple=.08),(sx,1.68,sz),SHADE)
    for s in (-1,1):
        limb(f"Shade arm {s}",(sx+s*.28,1.55,sz),(sx+s*.62,1.0,sz+.42),.09,.025,SHADE)
        glowing(f"Shade eye {s}",rock(.028,.6,8,5),(sx+s*.075,1.88,sz+.27),[.55,.3,1],30)
    lamp("Shade glow",(sx,1.88,sz-.4),[.4,.25,1],1.6,3.5)
    
for i, s in enumerate(named("Shade")):
    group(f"shade {i}", make_shade)

def make_gate():
    for k in range(7):
        add_mesh(f"Bar {k}", *block(.09, 1.35, .09, .004, .02, 3), pos=(0,.68,-.9+k*.3), mat=IRON)
    for y in (.35, 1.1):
        add_mesh("Rail", *block(.07, .08, 2.0, .004, .02, 3), pos=(0,y,0), mat=IRON)
group("gate", make_gate)
gx, _, gz = named("Gate")[0]["position"]
for k in range(9):
    a = math.pi*(k+.5)/9
    add_mesh(f"Arch {k}", *block(.45,.36,.4), pos=(gx, 1.35+math.sin(a)*.6, gz+math.cos(a)*1.05),
             rot=(math.degrees(math.atan2(math.cos(a)*.6, math.sin(a)*1.05)),90,0), mat=STONE, smooth=40, group="")
objs.append(dict(name="Moon", shape="sun", rotation=[-55,35,0], color=[.45,.58,1], power=.3, group=""))

# Join everything that looks the same and moves the same, as Join does in a modeling tool. Walls
# and floor stay in tiles, so that what is out of sight can be left out.
def turn(p, r):
    x, y, z = p
    for axis, degrees in zip("xyz", r):
        c, s = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
        if axis == "x": y, z = y*c-z*s, y*s+z*c
        elif axis == "y": x, z = x*c+z*s, -x*s+z*c
        else: x, y = x*c-y*s, x*s+y*c
    return [x, y, z]
for o in objs: o.setdefault("group", "")
joined, rest = {}, []
for o in objs:
    if "mesh" not in o:
        o["name"] = f'{o.pop("group")}|{o["name"]}'; rest.append(o); continue
    tile = (int(o["position"][0]//6), int(o["position"][2]//6)) if o["group"] == "" else ()
    key = (o["group"], tile, o.get("material"), tuple(o.get("color",())), o.get("glow",0), o["mesh"]["smooth"])
    points, faces, _ = joined.setdefault(key, ([], [], o))
    base = len(points)
    for p in o["mesh"]["points"]:
        q = turn(p, o.get("rotation",(0,0,0)))
        points.append(" ".join(f"{q[i]+o['position'][i]:.3f}" for i in range(3)))
    faces.extend(" ".join(str(v+base) for v in f) for f in o["mesh"]["faces"])
for n, (key, (points, faces, o)) in enumerate(joined.items()):
    j = dict(o, position=[0,0,0], rotation=[0,0,0])
    j.pop("group", None)
    j["name"] = f"{key[0]}|{n}"
    j["mesh"] = dict(points=", ".join(points), faces=", ".join(faces), smooth=key[-1])
    rest.append(j)

out = ROOT / "target" / "last_light"
out.mkdir(parents=True, exist_ok=True)
(out / "game.json").write_text(json.dumps(
    dict(version=5, world={"fog": .018, "exposure": 1.5}, objects=rest, materials=mats, images=images)))
print(out / "game.json", len(rest), "objects")
