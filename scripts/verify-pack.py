"""Read-only handoff verifier. Standard library; run with Python >=3.11."""
import argparse, csv, hashlib, json, pathlib, plistlib, re, sqlite3, sys, wave, runpy, tempfile
from pathlib import Path
P=Path(__file__).resolve().parents[1]
def must(test,note):
    if not test: raise ValueError(note)
def rows(f):
    with (P/f).open(encoding="utf-8-sig",newline="") as x:return list(csv.DictReader(x))
def obj(f):return json.loads((P/f).read_text(encoding="utf8"))
def sha(p):
    with p.open("rb")as f:return hashlib.file_digest(f,"sha256").hexdigest()
def reject(db,sql,args=()):
    try:db.execute(sql,args)
    except sqlite3.IntegrityError:return
    raise ValueError('Unexpected write: '+sql)
def dbcheck():
    d=sqlite3.connect(':memory:')
    d.executescript((P/'09-data/001-initial.sql').read_text(encoding='utf8'))
    meet="INSERT INTO meetings(id,title,source,started_at,status) VALUES(?, 'sample','room','2026-01-01','active')"
    d.execute(meet,('m',));reject(d,meet,('m2',))
    d.execute("INSERT INTO docs(id,meeting_id,model,revision,created_at,input_hash,active) VALUES('d','m','senseVoice',1,'2026-01-01','xx',1)")
    reject(d,"INSERT INTO docs(id,meeting_id,model,revision,created_at,input_hash,active) VALUES('x','m','senseVoice',2,'2026-01-01','yy',1)")
    d.execute("INSERT INTO segments(doc_id,id,ordinal,track,start_ms,end_ms,raw,duplicate) VALUES('d','s',1,'meeting',0,3000,'before',1)")
    must(d.execute('select hidden from display_segments').fetchone()==(1,),'hidden')
    for k in ['restored','speaker_override','needs_review']:
        d.execute('update segments set '+k+'=1')
        must(d.execute('select hidden from display_segments').fetchone()==(0,),k)
        d.execute('update segments set '+k+'=0')
    d.execute("update segments set manual_text='edit',glossary_text='auto',amount_text='amount'")
    must(d.execute('select display_text,hidden,raw from display_segments').fetchone()==('edit',0,'before'),'manual')
    reject(d,"INSERT INTO entries(id,meeting_id,time_ms,kind) VALUES('x','m',0,'screenshot')")
    reject(d,"INSERT INTO entries(id,meeting_id,time_ms,kind) VALUES('x','bad',0,'highlight')")
    must(not list(d.execute('pragma foreign_key_check')),'foreign key')
    must(d.execute('pragma integrity_check').fetchone()==('ok',),'integrity')
    d.close()
def inventory():
    files=rows('13-reference/files.csv')
    for f in files:
        name=f['relative_to_Source']
        if f['read_version']=='66' and name.endswith('.swift'):
            must(sha(P/'13-reference/changed-66'/name)==f['sha256_66'],name)
    a=rows('12-coverage/features.csv');b=rows('12-coverage/mcp.csv')
    def unique(r,k,n):must(len(r)==len({z[k] for z in r})==n,k)
    unique(a,'id',146);unique(b,'tool',68)
    ports=rows('06-backend/ports.csv');unique(ports,'command',100)
    names={r['command'] for r in ports}
    s=(P/'06-backend/contracts.ts').read_text(encoding='utf8')
    for name in names:must("'"+name+"': {input:" in s,name)
    for r in a:
        k=r['动作']
        must(k in names or k.startswith(('ui.','os.')) or k=='mcp.serve',k)
        must(r['验收ID']=='AT-'+r['id'],r['id'])
        must(r['Mac定位'] in {f['relative_to_Source'] for f in files},r['Mac定位'])
    m=obj('09-data/meeting.tools.json');ro=obj('09-data/readonly.tools.json');g=obj('09-data/glossary.tools.json')
    unique(m,'name',68);unique(ro,'name',21)
    must([t for t in m if t['annotations']['readOnlyHint']]==ro,'read-only set')
    must({t['name']for t in m}=={r['tool']for r in b},'tool matrix')
    must(len(g)==1 and g[0]['name']=='import_meeting_glossary','glossary')
    for t in m:
        sch=t['inputSchema'];must(set(sch['required'])<=sch['properties'].keys() and not sch['additionalProperties'],t['name'])
    for r in rows('14-ui/frames.csv'):must(sha(P/'14-ui'/r['file'])==r['sha256'],r['file'])
    for i in obj('08-ai/models.json')['download']:
        must(i['size']>0 and re.fullmatch('[0-9a-f]{64}',i['sha256']) and all(u.startswith('https://') for u in i['urls']),i['name'])
    return files
def fixture():
    base=P/'15-fixtures';gold=obj('15-fixtures/expected.json')
    rec=base/'Mac-Example'/gold['id']
    doc=json.loads((rec/'transcript-senseVoice.json').read_text(encoding='utf8'))
    must(doc['segments']==gold['segments'] and len(doc['segments'])==8,'transcript')
    must(doc['segments'][4]['start']==12 and doc['segments'][4]['speakerID']=='a','T5')
    must(all(w in doc['segments'][4]['text'] for w in ['许宁','周五','寄出']),'evidence')
    for f in ['review','echo-remote','echo-mic']:
        with wave.open(str(base/(f+'.wav')),'rb')as w:
            must((w.getframerate(),w.getnchannels(),w.getsampwidth(),w.getnframes())==(48000,1,2,28*48000),f)
            must(any(w.readframes(w.getnframes())),f+' silent')
    for f in ['microphone','meeting']:
        v=(rec/(f+'.pcm')).read_bytes();must(len(v)==28*96000 and any(v),f)
    note=base/'archive'/(gold['title']+'.md')
    content=note.read_text(encoding='utf8')
    must(gold['id'] in content and '## 原声逐字稿' in content,'archive')
    sub=content.split('## 原声逐字稿')[-1]
    for e in gold['entries']:
        loc=rec/'Timeline'/e['id']
        must(json.loads((loc/'entry.json').read_text(encoding='utf8'))==e,e['id'])
        stamp='00:%02d'%e['seconds']
        must(0<=sub.find('- `'+stamp+'`')<sub.find('> `'+stamp+'`'),stamp)
        if e['kind']=='screenshot':
            must(sha(loc/'screenshot.png')==sha(next((base/'archive').rglob(e['id']+'.png'))),'image')
    make=runpy.run_path(str(base/'long_case.py'))['make']
    for n in [30,75,120]:
        a=make(n);must(len(a['segments'])==n*12 and len(a['expected']['active'])==29 and '3' not in a['expected']['active'],'long')
        must(a['expected']['active']['1']['owner']=='周蕾','revision')
def checkmac(root,files):
    if (root/'Source').is_dir():root=root/'Source'
    version=plistlib.loads((root/'Info.plist').read_bytes())['CFBundleVersion']
    diff=[r['relative_to_Source'] for r in files if not (root/r['relative_to_Source']).is_file() or sha(root/r['relative_to_Source'])!=r['sha256_59']]
    must(str(version)=='59' and not diff,'Expected build 59. Observed '+str(version)+'; missing or changed: '+str(diff))
    print('PASS Mac 59 reference hashes',len(files))
def release(root):
    for name,key,state,impl,proof in [('features.csv','id','状态','实现路径','证据'),('mcp.csv','id','status','implementation','proof'),('controls.csv','anchor','status','win_component','test')]:
        src=rows(('02-ui/' if name=='controls.csv' else '12-coverage/')+name)
        records=rows(root.resolve()/name)
        must(len(records)==len(src) and {r[key]for r in records}=={r[key] for r in src},name+' missing IDs')
        for r in records:
            ok=r[state]=='PASS' or (name=='controls.csv' and r[state]=='MAPPED')
            must(ok and all(r[k].strip() for k in [impl,proof]),r[key]+' unfinished')
            if name=='features.csv':must(r['测试路径'].strip(),r[key]+' missing test')
    print('PASS registration only. Inspect actual test artifacts separately.')
if __name__=='__main__':
    if sys.version_info<(3,11):raise SystemExit('Python 3.11+')
    ap=__import__('argparse').ArgumentParser()
    ap.add_argument('--mac59',type=Path);ap.add_argument('--release',type=Path)
    a=ap.parse_args();files=inventory();dbcheck();fixture()
    print('PASS package, contracts, SQL and fixtures. No Windows app was tested.')
    if a.mac59:checkmac(a.mac59,files)
    if a.release:release(a.release)
