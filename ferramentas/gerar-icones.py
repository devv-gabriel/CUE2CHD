#!/usr/bin/env python3
# CUE2CHD - Copyright (C) 2026 Gabriel Santos <dev.os@outlook.com>
# SPDX-License-Identifier: GPL-3.0-only
# Gera os icones oficiais (ICO/ICNS/PNG/RGBA) a partir da arte original
# icones/cue2chd-original.jpeg. Ferramenta de manutencao: usa Pillow so
# aqui; o programa em Rust continua com zero dependencias externas e os
# icones gerados ja vao no repositorio (build nao precisa disto).
from PIL import Image, ImageDraw
import struct, os
origem="icones/cue2chd-original.jpeg"
dest="icones"
im=Image.open(origem).convert("RGB")
# quadrado arredondado detectado: 201,200 .. 1847,1847
im=im.crop((201,201,1847,1847))
lado=im.width
mascara=Image.new("L",(lado,lado),0)
d=ImageDraw.Draw(mascara)
d.rounded_rectangle([0,0,lado-1,lado-1],radius=int(lado*0.225),fill=255)
base=im.convert("RGBA"); base.putalpha(mascara)
base.save(f"{dest}/cue2chd-1024.png")
base.save(f"{dest}/cue2chd.png")
tamanhos=[16,24,32,48,64,128,256,512,1024]
pngs={}
for t in tamanhos:
    r=base.resize((t,t),Image.LANCZOS)
    r.save(f"{dest}/cue2chd-{t}.png")
    import io; b=io.BytesIO(); r.save(b,"PNG"); pngs[t]=b.getvalue()
    if t in (32,64):
        open(f"{dest}/cue2chd-{t}.rgba","wb").write(r.tobytes())
# ICO com entradas PNG
tam_ico=[16,24,32,48,64,128,256]
cab=struct.pack("<HHH",0,1,len(tam_ico)); entradas=b""; dados=b""; desloc=6+16*len(tam_ico)
for t in tam_ico:
    dados_png=pngs[t]
    entradas+=struct.pack("<BBBBHHII",0 if t==256 else t,0 if t==256 else t,0,0,1,32,len(dados_png),desloc)
    dados+=dados_png; desloc+=len(dados_png)
open(f"{dest}/cue2chd.ico","wb").write(cab+entradas+dados)
# ICNS
tipos=[(b"icp4",16),(b"icp5",32),(b"ic11",32),(b"ic12",64),(b"ic07",128),(b"ic13",256),(b"ic08",256),(b"ic14",512),(b"ic09",512),(b"ic10",1024)]
corpo=b""
for tipo,t in tipos:
    corpo+=tipo+struct.pack(">I",len(pngs[t])+8)+pngs[t]
open(f"{dest}/cue2chd.icns","wb").write(b"icns"+struct.pack(">I",len(corpo)+8)+corpo)
# iconset
os.makedirs(f"{dest}/CUE2CHD.iconset",exist_ok=True)
for nome,t in [("icon_16x16.png",16),("icon_16x16@2x.png",32),("icon_32x32.png",32),("icon_32x32@2x.png",64),("icon_128x128.png",128),("icon_128x128@2x.png",256),("icon_256x256.png",256),("icon_256x256@2x.png",512),("icon_512x512.png",512),("icon_512x512@2x.png",1024)]:
    open(f"{dest}/CUE2CHD.iconset/{nome}","wb").write(pngs[t])
print(os.listdir(dest))
