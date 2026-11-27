from PIL import Image, ImageDraw, ImageFilter, ImageChops
import numpy as np
SRC='/home/claude/aeropulse-ng/src/assets/aeropulse-logo-white.png'
im=Image.open(SRC).convert('RGBA')
mark=im.crop((0,0,190,214))
import numpy as _np
_arr=_np.array(mark); _arr[62:,164:,3]=0; mark=Image.fromarray(_arr)
a=mark.split()[3]
bb=a.point(lambda v:255 if v>20 else 0).getbbox()
mark=mark.crop(bb); a=mark.split()[3]
print('mark bbox',bb,mark.size)
def crisp_alpha(alpha,size):
    big=alpha.resize(size,Image.LANCZOS).filter(ImageFilter.GaussianBlur(size[0]/260))
    arr=np.asarray(big).astype(float)/255
    arr=np.clip((arr-0.5)*5+0.5,0,1)   # steepen edge -> smooth crisp outline
    return Image.fromarray((arr*255).astype('uint8'))
def tile(S=1024, glyph_frac=0.62, rounded=True, bg=(5,6,7,255), ring=True):
    img=Image.new('RGBA',(S,S),(0,0,0,0))
    d=ImageDraw.Draw(img)
    r=int(S*0.22) if rounded else 0
    d.rounded_rectangle((0,0,S-1,S-1),r,fill=bg)
    if ring:
        m=int(S*0.035)
        d.rounded_rectangle((m,m,S-1-m,S-1-m),max(r-m,0),outline=(111,211,255,150),width=max(2,S//170))
    gh=int(S*glyph_frac); gw=int(gh*mark.size[0]/mark.size[1])
    al=crisp_alpha(a,(gw,gh))
    g=Image.new('RGBA',(gw,gh),(236,242,247,255)); g.putalpha(al)
    img.alpha_composite(g,((S-gw)//2,(S-gh)//2+int(S*0.01)))
    return img
base=tile(1024)
base.save('/home/claude/brand/icon-1024.png')
tile(512).save('/home/claude/brand/icon-512.png')
# og/social thumbnail 1200x630
W,H=1200,630
og=Image.new('RGBA',(W,H),(5,6,7,255))
t=tile(360); og.alpha_composite(t,(90,135))
od=ImageDraw.Draw(og)
full=im.copy(); fw=620; fh=int(fw*full.size[1]/full.size[0])
og.alpha_composite(full.resize((fw,fh),Image.LANCZOS),(510,210))
from PIL import ImageFont
import glob
fp=[f for f in glob.glob('/usr/share/fonts/**/*.ttf',recursive=True) if 'DejaVuSans.ttf' in f or 'Inter' in f]
font=ImageFont.truetype(fp[0],30) if fp else ImageFont.load_default()
od.text((512,210+fh+36),"NG · Air Surveillance System",fill=(142,153,164,255),font=font)
od.rectangle((0,H-6,W,H),fill=(111,211,255,255))
og.convert('RGB').save('/home/claude/brand/og-thumbnail-1200x630.png')
