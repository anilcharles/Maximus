"""Makes the height maps of target/mountains/mountains.json from laser scans of Glacier Peak and
Image Lake (Washington, USA) by the U.S. Geological Survey, which are in the public domain. Needs
rasterio, scipy, numpy and Pillow.

    GDAL_DISABLE_READDIR_ON_OPEN=EMPTY_DIR CPL_VSIL_CURL_ALLOWED_EXTENSIONS=.tif python3 docs/mountains/heights.py
"""
from pathlib import Path
import rasterio, numpy as np, re, sys, concurrent.futures as cf
from rasterio.windows import from_bounds
from rasterio.warp import reproject, Resampling
from rasterio.transform import from_origin
from PIL import Image
from scipy import ndimage as nd
B="/vsicurl/https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/"
ONE=B+"1m/Projects/WA_GlacierPeak_2014/TIFF/"
TILES='x59y535 x59y536 x60y534 x60y535 x60y536 x60y537 x61y532 x61y533 x61y534 x61y535 x61y536 x61y537 x62y532 x62y534 x62y535 x62y536 x63y532 x63y533 x63y534 x63y535 x64y532 x64y533 x64y534 x64y535 x65y533 x65y534 x65y535'.split()
fs=[f"USGS_one_meter_{name}_WA_GlacierPeak_2014.tif" for name in TILES]
CRS="EPSG:26910"
def grid(cx,cy,size,step):  # pixel centers on multiples: side+1 points
    n=int(size/step)+1; return from_origin(cx-size/2-step/2,cy+size/2+step/2,step,step),n
def ten(cx,cy,size,step):
    T,n=grid(cx,cy,size,step); out=np.full((n,n),np.nan,'f4')
    def one(name):
        a=np.full((n,n),np.nan,'f4')
        with rasterio.open(B+f"13/TIFF/current/{name}/USGS_13_{name}.tif") as d:
            reproject(rasterio.band(d,1),a,dst_transform=T,dst_crs=CRS,dst_nodata=np.nan,resampling=Resampling.average if step>12 else Resampling.cubic_spline)
        return a
    with cf.ThreadPoolExecutor(6) as e:
        for a in e.map(one,["n49w122","n49w121","n48w122","n48w121","n49w123","n48w123"]):
            out=np.where(np.isnan(out),a,out)
    return out
def one(cx,cy,size,step):
    T,n=grid(cx,cy,size,step); out=np.full((n,n),np.nan,'f4')
    x0,x1,y0,y1=cx-size/2,cx+size/2,cy-size/2,cy+size/2
    use=[f for f in fs if (lambda m:int(m[1])*1e4<x1 and int(m[1])*1e4+1e4>x0 and int(m[2])*1e4-1e4<y1 and int(m[2])*1e4>y0)(re.search(r"x(\d+)y(\d+)",f))]
    def go(f):
        a=np.full((n,n),np.nan,'f4')
        with rasterio.open(ONE+f) as d:
            reproject(rasterio.band(d,1),a,dst_transform=T,dst_crs=CRS,dst_nodata=np.nan,resampling=Resampling.average if step>1.5 else Resampling.bilinear)
        a[a<-100]=np.nan; return a
    with cf.ThreadPoolExecutor(8) as e:
        for a in e.map(go,use): out=np.where(np.isnan(out),a,out)
    return out

# The middle of the world. x goes east and z south.
WX,WY=644096,5336064      # between the lake and the peak
def fill(size,step,cx,cy):
    a=one(cx,cy,size,step); b=ten(cx,cy,size,step); m=np.isnan(a); print("missing",m.mean())
    if m.any():
        # blend over 60 px so that there is no step where the scan ends
        d=nd.distance_transform_edt(~m); w=np.clip(d/60,0,1); w=w*w*(3-2*w)
        a=np.where(m,b,a); diff=nd.gaussian_filter(np.where(m,0,a-b),20)
        a=np.where(m,b,b+(a-b)*w)
    return a
def save(a,name):
    v=np.round((a.astype('f8')+32768)*256).astype('u4')
    rgb=np.stack([v>>16,(v>>8)&255,v&255],-1).astype('u1'); Image.fromarray(rgb).save(OUT/name,compress_level=6); print(name,a.shape,a.min(),a.max())
def dig(a,cx,cy,level=1851.5):
    # The laser saw only the surface of the lake, so its ground is made up: deeper away from the shore.
    row,column=(np.array(a.shape)-1)//2+np.array([cy,cx])
    flat,_=nd.label(np.abs(a-level)<0.3); lake=flat==flat[row,column]; assert flat[row,column] and lake.sum()<60000
    lake=nd.binary_fill_holes(nd.binary_opening(lake,iterations=2)); far=nd.distance_transform_edt(lake)
    return np.where(lake,level-0.05-np.minimum(far*0.3,9),a).astype("f4"),lake
OUT=Path(__file__).resolve().parents[2]/"target"/"mountains"/"heights"; OUT.mkdir(parents=True,exist_ok=True)
far=ten(WX,WY,131072,32); save(far,"far.png")
wide=ten(WX,WY,65536,16); save(wide,"wide.png")
mid=fill(24576,4,WX,WY); save(mid,"mid.png")
LX,LY=WX+37*128,WY+42*128; print("lake offset",LX-WX,-(LY-WY),LX,LY)
near=fill(4096,1,LX,LY); near,_=dig(near,3879-(LX-WX),-5229+(LY-WY)); save(near,"near.png")
# The slopes south of the peak, where the laser saw each ledge.
peak=fill(2048,1,WX-6272,WY-7168); save(peak,"peak.png")
# The same around the summit.
summit=fill(2048,1,WX-3644,WY-5832); save(summit,"summit.png")
