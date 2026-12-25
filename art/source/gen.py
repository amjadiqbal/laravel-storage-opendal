import random
ALL=["s3","azblob","azdls","sftp","ftp","webdav","dropbox","gdrive","onedrive","b2","oss","cos","obs","swift","hdfs","fs","memory","ipfs","seafile","upyun","koofr","redis","gridfs","ghac"]
def theme(t):
    if t=="light": return dict(bg="#FBFAF6",ink="#00838A",pink="#FF48B0",text="#0E2E30",sub="#00838A")
    return dict(bg="#0F1B1C",ink="#5FC7C9",pink="#FF5CBA",text="#EEF6F5",sub="#8FD6D6")
L={ # W,H, cols,rows,gap, x0,y0, r, patch(col,row), plug(x,y), code, note(x,y,size), title(x,y,size,sub)
 "banner":dict(W=1280,H=400,cols=9,rows=2,gap=62,x0=690,y0=92,r=11,patch=(1,1),plug=(905,342),code='disk("media")',cfs=17,note=(930,292,25),title=(64,150,52,20),tilt=-1.1),
 "social":dict(W=1280,H=640,cols=7,rows=3,gap=74,x0=720,y0=150,r=12,patch=(1,2),plug=(690,540),code='laravel_storage_opendal::disk("media")',cfs=19,note=(860,452,30),title=(72,200,66,24),tilt=-1.1),
 "icon":dict(W=512,H=512,cols=3,rows=2,gap=124,x0=132,y0=150,r=24,patch=(1,1),plug=None,tilt=-2.0),
}
def build(kind,t):
    c=theme(t); p=L[kind]; rnd=random.Random(1504)
    cols,rows,g,x0,y0,r=p["cols"],p["rows"],p["gap"],p["x0"],p["y0"],p["r"]
    names=iter(ALL); s=[]
    w=cols*g; h=rows*g
    fx,fy=x0-g*0.55,y0-g*0.62
    s.append(f'<rect x="{fx}" y="{fy}" width="{w+g*0.1}" height="{h+g*0.12}" fill="none" stroke="{c["ink"]}" stroke-width="{2.4 if kind!="icon" else 5}"/>')
    lab=g*0.15 if kind!="icon" else 24
    for ry in range(rows):
        for cx in range(cols):
            name="gcs" if (cx,ry)==p["patch"] else next(names)
            x=x0+cx*g+rnd.uniform(-1,1); y=y0+ry*g+rnd.uniform(-1,1)
            sw=1.2 if kind!="icon" else 3
            s.append(f'<rect x="{x-g*0.38}" y="{y-g*0.47}" width="{g*0.76}" height="{g*0.22}" fill="none" stroke="{c["ink"]}" stroke-width="{sw}"/>')
            s.append(f'<text x="{x}" y="{y-g*0.31}" font-family="IBM Plex Mono" font-size="{lab}" fill="{c["text"]}" text-anchor="middle">{name}</text>')
            jy=y+g*0.08
            s.append(f'<circle cx="{x}" cy="{jy}" r="{r}" fill="none" stroke="{c["ink"]}" stroke-width="{2 if kind!="icon" else 5}"/>')
            if (cx,ry)==p["patch"]: pj=(x,jy); s.append(f'<circle cx="{x}" cy="{jy}" r="{r*0.55}" fill="{c["pink"]}"/>')
            else: s.append(f'<circle cx="{x}" cy="{jy}" r="{r*0.4}" fill="{c["ink"]}"/>')
    jx,jy=pj
    if kind=="icon":
        s.append(f'<path d="M{jx},{jy} C{jx},{jy+120} {jx+70},{jy+80} {jx+64},{450}" fill="none" stroke="{c["pink"]}" stroke-width="16" stroke-linecap="round"/>')
        s.append(f'<rect x="{jx+64-22}" y="440" width="44" height="60" fill="{c["pink"]}"/>')
    else:
        px,py=p["plug"]
        s.append(f'<path d="M{jx},{jy} C{jx},{py+30} {px-60},{py} {px},{py}" fill="none" stroke="{c["pink"]}" stroke-width="7" stroke-linecap="round"/>')
        s.append(f'<rect x="{px-2}" y="{py-11}" width="30" height="22" fill="{c["pink"]}"/><rect x="{px+28}" y="{py-4}" width="12" height="8" fill="{c["pink"]}"/>')
        s.append(f'<text x="{px+52}" y="{py+6}" font-family="IBM Plex Mono" font-size="{p["cfs"]}" fill="{c["text"]}">{p["code"]}</text>')
        nx,ny,nfs=p["note"]
        s.append(f'<text x="{nx}" y="{ny}" transform="rotate(-3 {nx} {ny})" font-family="Caveat" font-size="{nfs}" fill="{c["pink"]}">gcs today, sftp tomorrow, same cord</text>')
    cxp,cyp=x0+w/2,y0+h/2
    group=f'<g transform="rotate({p["tilt"]} {cxp} {cyp})">{"".join(s)}</g>'
    extra=""
    if kind!="icon":
        tx,ty,fs,sfs=p["title"]
        extra+=f'<text x="{tx}" y="{ty}" font-family="Familjen Grotesk" font-weight="700" font-size="{fs}" fill="{c["text"]}" letter-spacing="-1.2">laravel-storage</text>'
        extra+=f'<text x="{tx}" y="{ty+fs*1.0}" font-family="Familjen Grotesk" font-weight="700" font-size="{fs}" fill="{c["text"]}" letter-spacing="-1.2">-opendal</text>'
        extra+=f'<text x="{tx}" y="{ty+fs*1.0+sfs*2.2}" font-family="Familjen Grotesk" font-size="{sfs}" fill="{c["sub"]}">Any OpenDAL backend as a Laravel Rust disk.</text>'
        extra+=f'<text x="{p["W"]-24}" y="{p["H"]-20}" font-family="IBM Plex Mono" font-size="12" fill="{c["sub"]}" text-anchor="end">amjadiqbal / rust</text>'
    W,H=p["W"],p["H"]
    svg=f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}"><rect width="100%" height="100%" fill="{c["bg"]}"/>{group}{extra}</svg>'
    open(f"{kind}-{t}.html","w").write(f'<!doctype html><html><head><link href="https://fonts.googleapis.com/css2?family=Familjen+Grotesk:wght@400;700&family=IBM+Plex+Mono&family=Caveat&display=block" rel="stylesheet"><style>html,body{{margin:0;overflow:hidden}}</style></head><body>{svg}</body></html>')
for k,t in [("banner","light"),("banner","dark"),("social","light"),("icon","light")]: build(k,t)
