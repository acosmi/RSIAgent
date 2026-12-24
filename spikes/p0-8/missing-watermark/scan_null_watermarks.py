"""usage: scan_null_watermarks.py <dir>...  — every JSON cell of every SQLite file, looking for
a key containing "watermark" whose value is null."""
import json,os,sqlite3,sys,collections
def walk(v,path=''):
    if isinstance(v,dict):
        for k,x in v.items():
            if 'watermark' in k and x is None: yield path+'/'+k
            yield from walk(x,path+'/'+k)
    elif isinstance(v,list):
        for x in v: yield from walk(x,path+'/*')
    elif isinstance(v,str) and v[:1] in '{[' and 'watermark' in v:
        try: inner=json.loads(v)
        except Exception: return
        yield from walk(inner,path+'(str)')
def scan(db):
    con=sqlite3.connect(f'file:{db}?mode=ro',uri=True,timeout=1)
    tables=[r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")]
    rowns={r[0] for r in con.execute('SELECT namespace FROM revoke_watermark')} if 'revoke_watermark' in tables else set()
    state={r[0] for r in con.execute('SELECT namespace FROM objects')} if 'objects' in tables else set()
    hits=[]
    for t in tables:
        if 'fts' in t: continue
        cols=[r[1] for r in con.execute(f'PRAGMA table_info("{t}")')]
        for row in con.execute(f'SELECT * FROM "{t}"'):
            rec=dict(zip(cols,row))
            for c,v in rec.items():
                if isinstance(v,bytes):
                    try: v=v.decode()
                    except Exception: continue
                if not (isinstance(v,str) and 'watermark' in v): continue
                try: doc=json.loads(v)
                except Exception: continue
                paths=sorted(set(walk(doc)))
                if paths:
                    hits.append((t,c,rec.get('namespace'),rec.get('kind'),rec.get('id'),
                                 doc.get('schema_version') if isinstance(doc,dict) else None,rec.get('owner'),paths,rec.get('namespace') in rowns))
    con.close()
    return rowns,state,hits
for root in sys.argv[1:]:
    total=rowless=0; allhits=[]; bad=0
    for base,_,files in os.walk(root):
        for f in files:
            p=os.path.join(base,f)
            try:
                if open(p,'rb').read(16)!=b'SQLite format 3\x00': continue
                rows,state,hits=scan(p)
            except Exception: bad+=1; continue
            total+=1; rowless+=bool(state-rows); allhits+=[(p,)+h for h in hits]
    print(f'{os.path.basename(root.rstrip("/"))}: databases={total} with_rowless_state={rowless} unreadable={bad} null_watermark_cells={len(allhits)}')
    agg=collections.Counter((h[1],h[2],h[4],h[6],h[7],tuple(h[8]),h[9]) for h in allhits)
    for k,n in agg.most_common():
        print('   ',n,'table=%s col=%s kind=%s schema=%s writer=%s paths=%s namespace_has_row=%s'%k)
